use std::borrow::Cow;
use std::cell::RefCell;
use std::fmt;
use std::io;
use std::sync::{Arc, OnceLock};

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use super::{payload, MAX_ARGS_DEPTH, MAX_CONTINUATION_BYTES};

const COMPRESS_THRESHOLD: usize = 1024;
const ZSTD_LEVEL: i32 = 1;

thread_local! {
    static COMPRESSOR: RefCell<Option<zstd::bulk::Compressor<'static>>> = const { RefCell::new(None) };
    static DECOMPRESSOR: RefCell<Option<zstd::bulk::Decompressor<'static>>> = const { RefCell::new(None) };
}

fn compress_bytes(bytes: &[u8]) -> io::Result<Vec<u8>> {
    COMPRESSOR.with(|cell| {
        let mut slot = cell.borrow_mut();
        let compressor = match slot.as_mut() {
            Some(c) => c,
            None => slot.insert(zstd::bulk::Compressor::new(ZSTD_LEVEL)?),
        };
        compressor.compress(bytes)
    })
}

fn decompress_bytes(bytes: &[u8], capacity: usize) -> io::Result<Vec<u8>> {
    DECOMPRESSOR.with(|cell| {
        let mut slot = cell.borrow_mut();
        let decompressor = match slot.as_mut() {
            Some(d) => d,
            None => slot.insert(zstd::bulk::Decompressor::new()?),
        };
        decompressor.decompress(bytes, capacity)
    })
}

#[derive(PartialEq, Eq)]
enum Storage {
    Raw(Box<[u8]>),
    Compressed(Box<[u8]>),
}

struct Inner {
    storage: Storage,
    uncompressed_len: usize,
    budget_bytes: Option<usize>,
}

/// Compact, lazily decoded JSON arguments carried by a [`super::DeferredGraph`].
///
/// Unexpanded deferred targets keep their arguments as canonical (and, when
/// large, zstd-compressed) JSON bytes instead of a live `serde_json::Value`
/// tree, avoiding a ~10x heap multiplier for deferred targets that a build
/// never expands.
#[derive(Clone)]
pub struct DeferredArgs {
    inner: Arc<Inner>,
}

impl Default for DeferredArgs {
    fn default() -> Self {
        static NULL: OnceLock<DeferredArgs> = OnceLock::new();
        NULL.get_or_init(|| Self {
            inner: Arc::new(Inner {
                storage: Storage::Raw(b"null".to_vec().into_boxed_slice()),
                uncompressed_len: 4,
                budget_bytes: Some(512),
            }),
        })
        .clone()
    }
}

impl DeferredArgs {
    #[must_use]
    pub fn from_value(value: &Value) -> Self {
        if value.is_null() {
            return Self::default();
        }
        let budget_bytes = payload::argument_bytes(value, MAX_CONTINUATION_BYTES).ok();
        let bytes = serialize_canonical_json(value);
        Self::from_canonical_json(bytes, budget_bytes)
    }

    pub fn try_from_value(value: &Value) -> anyhow::Result<Self> {
        anyhow::ensure!(
            !value_depth_exceeds(value, MAX_ARGS_DEPTH),
            "deferred graph arguments exceed maximum nesting depth of {MAX_ARGS_DEPTH}"
        );
        Ok(Self::from_value(value))
    }

    #[must_use]
    pub fn from_canonical_json(bytes: Vec<u8>, budget_bytes: Option<usize>) -> Self {
        if bytes.as_slice() == b"null" && budget_bytes == Some(512) {
            return Self::default();
        }
        let uncompressed_len = bytes.len();
        let storage = if uncompressed_len >= COMPRESS_THRESHOLD {
            match compress_bytes(&bytes) {
                Ok(compressed) if compressed.len() < uncompressed_len => {
                    Storage::Compressed(compressed.into_boxed_slice())
                }
                _ => Storage::Raw(bytes.into_boxed_slice()),
            }
        } else {
            Storage::Raw(bytes.into_boxed_slice())
        };
        Self {
            inner: Arc::new(Inner {
                storage,
                uncompressed_len,
                budget_bytes,
            }),
        }
    }

    #[must_use]
    pub fn from_canonical_json_slice(bytes: &[u8], budget_bytes: Option<usize>) -> Self {
        if bytes == b"null" && budget_bytes == Some(512) {
            return Self::default();
        }
        let uncompressed_len = bytes.len();
        let storage = if uncompressed_len >= COMPRESS_THRESHOLD {
            match compress_bytes(bytes) {
                Ok(compressed) if compressed.len() < uncompressed_len => {
                    Storage::Compressed(compressed.into_boxed_slice())
                }
                _ => Storage::Raw(bytes.to_vec().into_boxed_slice()),
            }
        } else {
            Storage::Raw(bytes.to_vec().into_boxed_slice())
        };
        Self {
            inner: Arc::new(Inner {
                storage,
                uncompressed_len,
                budget_bytes,
            }),
        }
    }

    #[must_use]
    pub fn is_null(&self) -> bool {
        matches!(&self.inner.storage, Storage::Raw(bytes) if bytes.as_ref() == b"null")
    }

    pub fn argument_bytes(&self) -> anyhow::Result<usize> {
        self.inner
            .budget_bytes
            .ok_or_else(|| anyhow::anyhow!("deferred graph continuation argument budget exceeded"))
    }

    #[must_use]
    pub fn canonical_json(&self) -> Cow<'_, [u8]> {
        match &self.inner.storage {
            Storage::Raw(bytes) => Cow::Borrowed(bytes),
            Storage::Compressed(bytes) => Cow::Owned(
                decompress_bytes(bytes, self.inner.uncompressed_len)
                    .expect("decompressing in-memory deferred arguments"),
            ),
        }
    }

    #[must_use]
    pub fn to_value(&self) -> Value {
        if self.is_null() {
            return Value::Null;
        }
        let raw = self.canonical_json();
        super::parse_canonical_json(&raw, &mut ValueVisitor)
            .expect("parsing canonical deferred arguments")
    }
}

struct ValueVisitor;

impl<'a> super::CanonicalJsonVisitor<'a> for ValueVisitor {
    type Output = Value;

    fn visit_null(&mut self) -> anyhow::Result<Value> {
        Ok(Value::Null)
    }

    fn visit_bool(&mut self, value: bool) -> anyhow::Result<Value> {
        Ok(Value::Bool(value))
    }

    fn visit_number(&mut self, raw: &'a str) -> anyhow::Result<Value> {
        let number: serde_json::Number = serde_json::from_str(raw)?;
        Ok(Value::Number(number))
    }

    fn visit_str(&mut self, value: Cow<'a, str>) -> anyhow::Result<Value> {
        Ok(Value::String(value.into_owned()))
    }

    fn visit_array(&mut self, items: Vec<Value>) -> anyhow::Result<Value> {
        Ok(Value::Array(items))
    }

    fn visit_object(&mut self, entries: Vec<(Cow<'a, str>, Value)>) -> anyhow::Result<Value> {
        let mut map = serde_json::Map::with_capacity(entries.len());
        for (key, value) in entries {
            map.insert(key.into_owned(), value);
        }
        Ok(Value::Object(map))
    }
}

impl PartialEq for DeferredArgs {
    fn eq(&self, other: &Self) -> bool {
        if Arc::ptr_eq(&self.inner, &other.inner) {
            return true;
        }
        if self.inner.uncompressed_len != other.inner.uncompressed_len {
            return false;
        }
        match (&self.inner.storage, &other.inner.storage) {
            (Storage::Raw(left), Storage::Raw(right)) => left == right,
            (Storage::Compressed(left), Storage::Compressed(right)) if left == right => true,
            _ => self.canonical_json() == other.canonical_json(),
        }
    }
}

impl Eq for DeferredArgs {}

impl fmt::Debug for DeferredArgs {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DeferredArgs")
            .field("bytes", &self.inner.uncompressed_len)
            .finish()
    }
}

impl From<Value> for DeferredArgs {
    fn from(value: Value) -> Self {
        Self::from_value(&value)
    }
}

impl Serialize for DeferredArgs {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if self.is_null() {
            return serializer.serialize_unit();
        }
        // Emit the already-canonical JSON bytes verbatim without building an
        // intermediate tree or re-escaping every string.
        let raw = self.canonical_json();
        let json = std::str::from_utf8(&raw).expect("canonical deferred arguments are UTF-8");
        serde_json::from_str::<&serde_json::value::RawValue>(json)
            .expect("canonical deferred arguments are valid JSON")
            .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for DeferredArgs {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Self::try_from_value(&value).map_err(serde::de::Error::custom)
    }
}

fn value_depth_exceeds(root: &Value, max_depth: usize) -> bool {
    let mut stack = vec![(root, 0_usize)];
    while let Some((value, depth)) = stack.pop() {
        match value {
            Value::Array(items) => {
                if depth >= max_depth {
                    return true;
                }
                for item in items {
                    stack.push((item, depth + 1));
                }
            }
            Value::Object(entries) => {
                if depth >= max_depth {
                    return true;
                }
                for child in entries.values() {
                    stack.push((child, depth + 1));
                }
            }
            _ => {}
        }
    }
    false
}

/// Formatter matching `serde_json::Value` equality on signed zero (`-0.0 == 0.0`).
struct EqualFloats;

impl serde_json::ser::Formatter for EqualFloats {
    fn write_f64<W: io::Write + ?Sized>(&mut self, writer: &mut W, value: f64) -> io::Result<()> {
        serde_json::ser::CompactFormatter.write_f64(writer, if value == 0.0 { 0.0 } else { value })
    }
}

fn serialize_canonical_json(value: &Value) -> Vec<u8> {
    struct CanonicalValue<'a>(&'a Value);

    impl Serialize for CanonicalValue<'_> {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            use serde::ser::{SerializeMap, SerializeSeq};
            match self.0 {
                Value::Object(entries) => {
                    let mut sorted = entries.iter().collect::<Vec<_>>();
                    sorted.sort_unstable_by_key(|(key, _)| *key);
                    let mut map = serializer.serialize_map(Some(sorted.len()))?;
                    for (key, value) in sorted {
                        map.serialize_entry(key, &Self(value))?;
                    }
                    map.end()
                }
                Value::Array(items) => {
                    let mut seq = serializer.serialize_seq(Some(items.len()))?;
                    for item in items {
                        seq.serialize_element(&Self(item))?;
                    }
                    seq.end()
                }
                Value::Number(number) => {
                    if let Some(value) = number.as_i64() {
                        serializer.serialize_i64(value)
                    } else if let Some(value) = number.as_u64() {
                        serializer.serialize_u64(value)
                    } else if let Some(value) = number.as_f64() {
                        serializer.serialize_f64(if value == 0.0 { 0.0 } else { value })
                    } else {
                        number.serialize(serializer)
                    }
                }
                other => other.serialize(serializer),
            }
        }
    }

    let mut out = Vec::new();
    let mut serializer = serde_json::Serializer::with_formatter(&mut out, EqualFloats);
    CanonicalValue(value)
        .serialize(&mut serializer)
        .expect("serializing canonical deferred arguments");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_equality_normalizes_key_order_and_signed_zero_across_compression_boundary() {
        let padding = "x".repeat(COMPRESS_THRESHOLD + 256);
        let a = DeferredArgs::from_value(&serde_json::json!({
            "b": padding,
            "a": {"right": 0.0, "left": 7},
        }));
        let b = DeferredArgs::from_value(&serde_json::json!({
            "a": {"left": 7, "right": -0.0},
            "b": padding,
        }));
        let int_zero = DeferredArgs::from_value(&serde_json::json!({
            "a": {"left": 7, "right": 0},
            "b": padding,
        }));
        assert_eq!(a, b);
        assert_ne!(a, int_zero);
        assert_eq!(a.argument_bytes().unwrap(), b.argument_bytes().unwrap());
        let round_tripped: DeferredArgs =
            serde_json::from_slice(&serde_json::to_vec(&a).unwrap()).unwrap();
        assert_eq!(round_tripped, a);
        assert_eq!(
            round_tripped.argument_bytes().unwrap(),
            a.argument_bytes().unwrap()
        );
    }

    #[test]
    fn budget_overflow_is_preserved_across_from_value() {
        let oversized = serde_json::Value::String("x".repeat(MAX_CONTINUATION_BYTES));
        let args = DeferredArgs::from_value(&oversized);
        assert!(args.argument_bytes().is_err());
    }

    #[test]
    fn deserialize_and_try_from_value_reject_nesting_past_max_args_depth() {
        let mut at_limit = serde_json::json!(1);
        for _ in 0..MAX_ARGS_DEPTH {
            at_limit = serde_json::Value::Array(vec![at_limit]);
        }
        let ok = DeferredArgs::try_from_value(&at_limit).unwrap();
        assert_eq!(ok.to_value(), at_limit);
        let wire = serde_json::to_vec(&at_limit).unwrap();
        let deserialized: DeferredArgs = serde_json::from_slice(&wire).unwrap();
        assert_eq!(deserialized, ok);

        let too_deep = serde_json::Value::Array(vec![at_limit]);
        assert!(DeferredArgs::try_from_value(&too_deep).is_err());
        let wire_too_deep = serde_json::to_vec(&too_deep).unwrap();
        assert!(serde_json::from_slice::<DeferredArgs>(&wire_too_deep).is_err());
    }

    #[test]
    fn partial_eq_compares_canonical_json_across_raw_and_compressed_storage() {
        let bytes = format!(r#"{{"pad":"{}"}}"#, "a".repeat(COMPRESS_THRESHOLD + 128)).into_bytes();
        let compressed = DeferredArgs::from_canonical_json(bytes.clone(), Some(2048));
        assert!(matches!(compressed.inner.storage, Storage::Compressed(_)));
        let raw = DeferredArgs {
            inner: Arc::new(Inner {
                storage: Storage::Raw(bytes.clone().into_boxed_slice()),
                uncompressed_len: bytes.len(),
                budget_bytes: Some(2048),
            }),
        };
        assert_eq!(compressed, raw);
        assert_eq!(raw, compressed);
    }

    #[test]
    fn serializes_exactly_like_the_parsed_value_in_both_storages() {
        let nested = serde_json::json!({
            "zeta": [1, -2, 3.5, 1e300, 18_446_744_073_709_551_615_u64, -9_223_372_036_854_775_808_i64, [], {}],
            "alpha": {"quote\"slash\\": "line\nbreak\ttab \u{1}", "emoji": "\u{1F980} caf\u{e9}"},
            "Mixed": [null, true, false, "", {"b": [{"a": null}]}],
            "number_string": "0.10",
        });
        let padding = "y".repeat(COMPRESS_THRESHOLD + 64);
        for value in [
            nested.clone(),
            serde_json::json!({"padding": padding, "nested": nested}),
            serde_json::json!(["top", 0.0, -0.0, 12]),
            serde_json::json!("just a string"),
            serde_json::json!(42),
        ] {
            let args = DeferredArgs::from_value(&value);
            let expected = args.to_value();
            assert_eq!(
                serde_json::to_vec(&args).unwrap(),
                serde_json::to_vec(&expected).unwrap()
            );
            assert_eq!(serde_json::to_value(&args).unwrap(), expected);
        }
    }
}
