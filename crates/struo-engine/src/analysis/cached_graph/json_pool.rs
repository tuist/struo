use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Number, Value};
use struo_frontend::deferred_graph::{
    parse_canonical_json, CanonicalJsonVisitor, DeferredArgs, MAX_ARGS_DEPTH,
    MAX_CONTINUATION_BYTES,
};

const MAX_DEPTH: usize = MAX_ARGS_DEPTH;

#[derive(Debug, Default, Deserialize, Serialize)]
pub(super) struct JsonPool {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) strings: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) nodes: Vec<PoolNode>,
}

#[derive(Default)]
pub(super) struct PoolEncoder {
    pool: JsonPool,
    string_index: HashMap<String, usize>,
    node_index: HashMap<PoolNode, usize>,
}

impl PoolEncoder {
    pub(super) fn intern_str(&mut self, value: &str) -> usize {
        if let Some(&index) = self.string_index.get(value) {
            return index;
        }
        let index = self.pool.strings.len();
        self.pool.strings.push(value.to_owned());
        self.string_index.insert(value.to_owned(), index);
        index
    }

    pub(super) fn intern_deferred_args(&mut self, args: &DeferredArgs) -> Option<PoolVal> {
        if args.is_null() {
            return Some(PoolVal::Null);
        }
        let raw = args.canonical_json();
        parse_canonical_json(&raw, &mut InternVisitor(self)).ok()
    }

    fn intern_node(&mut self, node: PoolNode) -> usize {
        if let Some(&index) = self.node_index.get(&node) {
            return index;
        }
        let index = self.pool.nodes.len();
        self.pool.nodes.push(node.clone());
        self.node_index.insert(node, index);
        index
    }

    pub(super) fn finish(self) -> JsonPool {
        self.pool
    }
}

struct InternVisitor<'a>(&'a mut PoolEncoder);

impl<'de> CanonicalJsonVisitor<'de> for InternVisitor<'_> {
    type Output = PoolVal;

    fn visit_null(&mut self) -> anyhow::Result<PoolVal> {
        Ok(PoolVal::Null)
    }

    fn visit_bool(&mut self, value: bool) -> anyhow::Result<PoolVal> {
        Ok(PoolVal::Bool(value))
    }

    fn visit_number(&mut self, raw: &'de str) -> anyhow::Result<PoolVal> {
        if !raw.contains(['.', 'e', 'E']) {
            if let Ok(value) = raw.parse::<i64>() {
                return Ok(PoolVal::Num(PoolNum::Int(value)));
            }
            if let Ok(value) = raw.parse::<u64>() {
                return Ok(PoolVal::Num(PoolNum::Uint(value)));
            }
        }
        let value = raw.parse::<f64>()?;
        let normalized = if value == 0.0 { 0.0 } else { value };
        Ok(PoolVal::Num(PoolNum::Float(normalized.to_bits())))
    }

    fn visit_str(&mut self, value: Cow<'de, str>) -> anyhow::Result<PoolVal> {
        Ok(PoolVal::Str(self.0.intern_str(&value)))
    }

    fn visit_array(&mut self, items: Vec<PoolVal>) -> anyhow::Result<PoolVal> {
        Ok(PoolVal::Node(self.0.intern_node(PoolNode::Array(items))))
    }

    fn visit_object(&mut self, entries: Vec<(Cow<'de, str>, PoolVal)>) -> anyhow::Result<PoolVal> {
        let interned = entries
            .into_iter()
            .map(|(key, value)| (self.0.intern_str(&key), value))
            .collect();
        Ok(PoolVal::Node(
            self.0.intern_node(PoolNode::Object(interned)),
        ))
    }
}

pub(super) struct ValidatedPool<'a> {
    pool: &'a JsonPool,
    node_bytes: Vec<u64>,
    node_budget: Vec<Option<usize>>,
}

impl JsonPool {
    /// Validate topological acyclicity, string bounds, nesting depth, and
    /// per-node materialized memory size before decoding any deferred arguments.
    pub(super) fn validate(&self, max_bytes: u64) -> Option<ValidatedPool<'_>> {
        let mut node_bytes = Vec::with_capacity(self.nodes.len());
        let mut node_budget = Vec::with_capacity(self.nodes.len());
        let mut node_depth = Vec::with_capacity(self.nodes.len());
        for (idx, node) in self.nodes.iter().enumerate() {
            let (bytes, budget, depth) = match node {
                PoolNode::Array(items) => {
                    let mut bytes = size_of::<Vec<Value>>() as u64;
                    let mut budget = items
                        .len()
                        .checked_mul(512)
                        .filter(|&b| b <= MAX_CONTINUATION_BYTES);
                    let mut depth = 1_usize;
                    for item in items {
                        let (item_bytes, item_budget, item_depth) =
                            self.measure_val(item, idx, &node_bytes, &node_budget, &node_depth)?;
                        bytes = bytes
                            .checked_add(size_of::<Value>() as u64)?
                            .checked_add(item_bytes)?;
                        budget = budget
                            .zip(item_budget)
                            .and_then(|(a, b)| a.checked_add(b))
                            .filter(|&b| b <= MAX_CONTINUATION_BYTES);
                        depth = depth.max(item_depth.checked_add(1)?);
                        if bytes > max_bytes || depth > MAX_DEPTH {
                            return None;
                        }
                    }
                    (bytes, budget, depth)
                }
                PoolNode::Object(entries) => {
                    let mut bytes = size_of::<Map<String, Value>>() as u64;
                    let mut budget = Some(0_usize);
                    let mut depth = 1_usize;
                    for (key, val) in entries {
                        let key_str = self.strings.get(*key)?;
                        let (val_bytes, val_budget, val_depth) =
                            self.measure_val(val, idx, &node_bytes, &node_budget, &node_depth)?;
                        bytes = bytes
                            .checked_add(
                                (size_of::<String>() + key_str.len() + size_of::<Value>()) as u64,
                            )?
                            .checked_add(val_bytes)?;
                        let entry_budget = 512_usize.checked_add(key_str.len());
                        budget = budget
                            .zip(entry_budget)
                            .and_then(|(a, b)| a.checked_add(b))
                            .zip(val_budget)
                            .and_then(|(a, b)| a.checked_add(b))
                            .filter(|&b| b <= MAX_CONTINUATION_BYTES);
                        depth = depth.max(val_depth.checked_add(1)?);
                        if bytes > max_bytes || depth > MAX_DEPTH {
                            return None;
                        }
                    }
                    (bytes, budget, depth)
                }
            };
            node_bytes.push(bytes);
            node_budget.push(budget);
            node_depth.push(depth);
        }
        Some(ValidatedPool {
            pool: self,
            node_bytes,
            node_budget,
        })
    }

    fn measure_val(
        &self,
        val: &PoolVal,
        current_idx: usize,
        node_bytes: &[u64],
        node_budget: &[Option<usize>],
        node_depth: &[usize],
    ) -> Option<(u64, Option<usize>, usize)> {
        match val {
            PoolVal::Null | PoolVal::Bool(_) | PoolVal::Num(_) => Some((0, Some(0), 0)),
            PoolVal::Str(index) => {
                let text = self.strings.get(*index)?;
                let budget = (text.len() <= MAX_CONTINUATION_BYTES).then_some(text.len());
                Some((text.len() as u64, budget, 0))
            }
            PoolVal::Node(index) => {
                if *index >= current_idx {
                    return None;
                }
                Some((node_bytes[*index], node_budget[*index], node_depth[*index]))
            }
        }
    }
}

impl ValidatedPool<'_> {
    pub(super) fn value_bytes(&self, val: &PoolVal) -> Option<u64> {
        let payload = match val {
            PoolVal::Null | PoolVal::Bool(_) | PoolVal::Num(_) => 0,
            PoolVal::Str(index) => self.pool.strings.get(*index)?.len() as u64,
            PoolVal::Node(index) => *self.node_bytes.get(*index)?,
        };
        (size_of::<Value>() as u64).checked_add(payload)
    }

    pub(super) fn decode_deferred_args(
        &self,
        val: &PoolVal,
        scratch: &mut Vec<u8>,
    ) -> Option<DeferredArgs> {
        if matches!(val, PoolVal::Null) {
            return Some(DeferredArgs::default());
        }
        scratch.clear();
        self.write_canonical_json(val, scratch)?;
        let inner_budget = match val {
            PoolVal::Null | PoolVal::Bool(_) | PoolVal::Num(_) => Some(0),
            PoolVal::Str(index) => {
                let len = self.pool.strings.get(*index)?.len();
                (len <= MAX_CONTINUATION_BYTES).then_some(len)
            }
            PoolVal::Node(index) => *self.node_budget.get(*index)?,
        };
        let budget = inner_budget
            .and_then(|b| b.checked_add(512))
            .filter(|&b| b <= MAX_CONTINUATION_BYTES);
        Some(DeferredArgs::from_canonical_json_slice(scratch, budget))
    }

    fn write_canonical_json(&self, val: &PoolVal, out: &mut Vec<u8>) -> Option<()> {
        match val {
            PoolVal::Null => out.extend_from_slice(b"null"),
            PoolVal::Bool(true) => out.extend_from_slice(b"true"),
            PoolVal::Bool(false) => out.extend_from_slice(b"false"),
            PoolVal::Num(number) => match *number {
                PoolNum::Int(value) => serde_json::to_writer(&mut *out, &value).ok()?,
                PoolNum::Uint(value) => serde_json::to_writer(&mut *out, &value).ok()?,
                PoolNum::Float(bits) => {
                    let value = f64::from_bits(bits);
                    let normalized = if value == 0.0 { 0.0 } else { value };
                    serde_json::to_writer(&mut *out, &normalized).ok()?;
                }
            },
            PoolVal::Str(index) => {
                let text = self.pool.strings.get(*index)?;
                serde_json::to_writer(&mut *out, text).ok()?;
            }
            PoolVal::Node(index) => match self.pool.nodes.get(*index)? {
                PoolNode::Array(items) => {
                    out.push(b'[');
                    for (idx, item) in items.iter().enumerate() {
                        if idx > 0 {
                            out.push(b',');
                        }
                        self.write_canonical_json(item, out)?;
                    }
                    out.push(b']');
                }
                PoolNode::Object(entries) => {
                    out.push(b'{');
                    let mut strictly_sorted = true;
                    let mut prev: Option<&str> = None;
                    for (key_idx, _) in entries {
                        let key = self.pool.strings.get(*key_idx)?.as_str();
                        if prev.is_some_and(|p| p >= key) {
                            strictly_sorted = false;
                            break;
                        }
                        prev = Some(key);
                    }
                    if strictly_sorted {
                        for (idx, (key_idx, val)) in entries.iter().enumerate() {
                            if idx > 0 {
                                out.push(b',');
                            }
                            let key = self.pool.strings.get(*key_idx)?;
                            serde_json::to_writer(&mut *out, key).ok()?;
                            out.push(b':');
                            self.write_canonical_json(val, out)?;
                        }
                    } else {
                        let mut sorted = BTreeMap::new();
                        for (key_idx, val) in entries {
                            let key = self.pool.strings.get(*key_idx)?.as_str();
                            sorted.insert(key, val);
                        }
                        for (idx, (key, val)) in sorted.into_iter().enumerate() {
                            if idx > 0 {
                                out.push(b',');
                            }
                            serde_json::to_writer(&mut *out, key).ok()?;
                            out.push(b':');
                            self.write_canonical_json(val, out)?;
                        }
                    }
                    out.push(b'}');
                }
            },
        }
        Some(())
    }
}

#[derive(Debug, Clone, Hash, PartialEq, Eq, Deserialize, Serialize)]
pub(super) enum PoolNode {
    #[serde(rename = "a")]
    Array(Vec<PoolVal>),
    #[serde(rename = "o")]
    Object(Vec<(usize, PoolVal)>),
}

#[derive(Debug, Clone, Copy, Hash, PartialEq, Eq)]
pub(super) enum PoolNum {
    Int(i64),
    Uint(u64),
    Float(u64),
}

impl PoolNum {
    fn from_number(number: &Number) -> Self {
        if let Some(value) = number.as_i64() {
            Self::Int(value)
        } else if let Some(value) = number.as_u64() {
            Self::Uint(value)
        } else {
            let value = number.as_f64().unwrap_or(0.0);
            let normalized = if value == 0.0 { 0.0 } else { value };
            Self::Float(normalized.to_bits())
        }
    }

    fn to_canonical_number(self) -> Option<Number> {
        match self {
            Self::Int(value) => Some(Number::from(value)),
            Self::Uint(value) => Some(Number::from(value)),
            Self::Float(bits) => {
                let value = f64::from_bits(bits);
                let normalized = if value == 0.0 { 0.0 } else { value };
                Number::from_f64(normalized)
            }
        }
    }
}

#[derive(Debug, Clone, Copy, Hash, PartialEq, Eq)]
pub(super) enum PoolVal {
    Null,
    Bool(bool),
    Num(PoolNum),
    Str(usize),
    Node(usize),
}

impl Serialize for PoolVal {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeSeq;
        match *self {
            Self::Null => serializer.serialize_unit(),
            Self::Bool(flag) => serializer.serialize_bool(flag),
            Self::Str(index) => serializer.serialize_u64(index as u64),
            Self::Node(index) => {
                let encoded = i64::try_from(index)
                    .ok()
                    .and_then(|v| v.checked_add(1))
                    .and_then(i64::checked_neg)
                    .ok_or_else(|| serde::ser::Error::custom("pool node index overflow"))?;
                serializer.serialize_i64(encoded)
            }
            Self::Num(number) => {
                let value = number
                    .to_canonical_number()
                    .ok_or_else(|| serde::ser::Error::custom("non-finite JSON number"))?;
                let mut seq = serializer.serialize_seq(Some(1))?;
                seq.serialize_element(&value)?;
                seq.end()
            }
        }
    }
}

impl<'de> Deserialize<'de> for PoolVal {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = PoolVal;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a pooled JSON atom")
            }

            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(PoolVal::Null)
            }

            fn visit_bool<E: serde::de::Error>(self, value: bool) -> Result<Self::Value, E> {
                Ok(PoolVal::Bool(value))
            }

            fn visit_u64<E: serde::de::Error>(self, value: u64) -> Result<Self::Value, E> {
                let index = usize::try_from(value)
                    .map_err(|_| E::custom("string pool index out of range"))?;
                Ok(PoolVal::Str(index))
            }

            fn visit_i64<E: serde::de::Error>(self, value: i64) -> Result<Self::Value, E> {
                if value >= 0 {
                    let index = usize::try_from(value)
                        .map_err(|_| E::custom("string pool index out of range"))?;
                    Ok(PoolVal::Str(index))
                } else {
                    let index = value
                        .checked_add(1)
                        .and_then(i64::checked_neg)
                        .and_then(|v| usize::try_from(v).ok())
                        .ok_or_else(|| E::custom("node pool index out of range"))?;
                    Ok(PoolVal::Node(index))
                }
            }

            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> Result<Self::Value, A::Error> {
                let number: Number = seq
                    .next_element()?
                    .ok_or_else(|| serde::de::Error::invalid_length(0, &self))?;
                if seq.next_element::<serde::de::IgnoredAny>()?.is_some() {
                    return Err(serde::de::Error::invalid_length(2, &self));
                }
                Ok(PoolVal::Num(PoolNum::from_number(&number)))
            }
        }
        deserializer.deserialize_any(Visitor)
    }
}
