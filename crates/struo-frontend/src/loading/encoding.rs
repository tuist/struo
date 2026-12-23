use std::collections::BTreeMap;
use std::fmt;
use std::marker::PhantomData;
use std::sync::Arc;

use serde::de::{Error as _, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::{
    LoadingData, LoadingInputs, LoadingMembership, SizeLimit, MAX_ENTRIES, MAX_MEMBERSHIPS,
    MAX_RECORD_BYTES,
};

impl Serialize for LoadingInputs {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.as_ref().serialize(serializer)
    }
}

#[derive(Serialize)]
#[serde(transparent)]
struct Text(String);

impl<'de> Deserialize<'de> for Text {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct TextVisitor;
        impl Visitor<'_> for TextVisitor {
            type Value = Text;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("bounded loading-input text")
            }

            fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<Text, E> {
                if value.len() > MAX_RECORD_BYTES {
                    return Err(E::custom("loading text exceeds its byte budget"));
                }
                Ok(Text(value.to_owned()))
            }

            fn visit_string<E: serde::de::Error>(self, value: String) -> Result<Text, E> {
                if value.len() > MAX_RECORD_BYTES {
                    return Err(E::custom("loading text exceeds its byte budget"));
                }
                Ok(Text(value))
            }
        }
        deserializer.deserialize_str(TextVisitor)
    }
}

impl<'de> Deserialize<'de> for LoadingMembership {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Wire {
            kind: Text,
            root: Text,
            package: Option<Text>,
            paths: Option<BoundedSequence<Text, MAX_ENTRIES>>,
            include: Option<BoundedSequence<Text, MAX_ENTRIES>>,
            projects: Option<BoundedSequence<Text, MAX_ENTRIES>>,
            exclude: Option<BoundedSequence<Text, MAX_ENTRIES>>,
            schemas: Option<Text>,
            matches: Option<Text>,
        }
        let wire = Wire::deserialize(deserializer)?;
        let strings = |values: Option<BoundedSequence<Text, MAX_ENTRIES>>| {
            values
                .ok_or_else(|| D::Error::custom("missing loading membership paths or patterns"))
                .map(|values| values.0.into_iter().map(|text| text.0).collect())
        };
        let value = match wire.kind.0.as_str() {
            "modules" => Self::Modules {
                root: wire.root.0,
                paths: strings(wire.paths)?,
            },
            "resolver_files" => Self::ResolverFiles {
                root: wire.root.0,
                package: wire
                    .package
                    .ok_or_else(|| D::Error::custom("missing resolver package"))?
                    .0,
                include: strings(wire.include)?,
                exclude: strings(wire.exclude)?,
                paths: strings(wire.paths)?,
            },
            "native_projects" => Self::NativeProjects {
                root: wire.root.0,
                projects: strings(wire.projects)?,
                exclude: strings(wire.exclude)?,
                schemas: wire
                    .schemas
                    .ok_or_else(|| D::Error::custom("missing native schemas"))?
                    .0,
                matches: wire
                    .matches
                    .ok_or_else(|| D::Error::custom("missing native matches"))?
                    .0,
            },
            _ => return Err(D::Error::custom("unknown loading membership kind")),
        };
        value.check_bounds().map_err(D::Error::custom)?;
        Ok(value)
    }
}

impl<'de> Deserialize<'de> for LoadingInputs {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Wire {
            files: BoundedMap<Option<Text>>,
            paths: BoundedMap<bool>,
            membership: BoundedSequence<LoadingMembership, MAX_MEMBERSHIPS>,
        }
        let admission = super::memory::Memory::reserve().map_err(D::Error::custom)?;
        let wire = Wire::deserialize(deserializer)?;
        let mut result = LoadingInputs(Arc::new(LoadingData {
            files: wire
                .files
                .0
                .into_iter()
                .map(|(path, digest)| (path, digest.map(|text| text.0)))
                .collect(),
            paths: wire.paths.0,
            membership: wire.membership.0,
            admission: Some(std::sync::Mutex::new(admission)),
            bytes: 0,
        }));
        result.check_entry_limit().map_err(D::Error::custom)?;
        for membership in &result.0.membership {
            membership.check_bounds().map_err(D::Error::custom)?;
        }
        let mut limit = SizeLimit(0);
        serde_json::to_writer(&mut limit, &result).map_err(D::Error::custom)?;
        result.admitted().map_err(D::Error::custom)?.bytes = limit.0;
        Ok(result)
    }
}

struct BoundedMap<T>(BTreeMap<String, T>);

impl<'de, T: Deserialize<'de> + Serialize> Deserialize<'de> for BoundedMap<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct MapVisitor<T>(PhantomData<T>);
        impl<'de, T: Deserialize<'de> + Serialize> Visitor<'de> for MapVisitor<T> {
            type Value = BoundedMap<T>;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a bounded loading-input map")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut values = BTreeMap::new();
                let mut bytes = SizeLimit(0);
                let mut count = 0;
                while let Some(Text(key)) = map.next_key::<Text>()? {
                    count += 1;
                    if count > MAX_ENTRIES {
                        return Err(A::Error::custom("loading map exceeds its entry budget"));
                    }
                    let value: T = map.next_value()?;
                    serde_json::to_writer(&mut bytes, &(&key, &value)).map_err(A::Error::custom)?;
                    if values.insert(key, value).is_some() {
                        return Err(A::Error::custom("duplicate loading input"));
                    }
                }
                Ok(BoundedMap(values))
            }
        }
        deserializer.deserialize_map(MapVisitor(PhantomData))
    }
}

struct BoundedSequence<T, const LIMIT: usize>(Vec<T>);

impl<'de, T: Deserialize<'de> + Serialize, const LIMIT: usize> Deserialize<'de>
    for BoundedSequence<T, LIMIT>
{
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct SequenceVisitor<T, const LIMIT: usize>(PhantomData<T>);
        impl<'de, T: Deserialize<'de> + Serialize, const LIMIT: usize> Visitor<'de>
            for SequenceVisitor<T, LIMIT>
        {
            type Value = BoundedSequence<T, LIMIT>;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a bounded loading-input sequence")
            }

            fn visit_seq<A: SeqAccess<'de>>(
                self,
                mut sequence: A,
            ) -> Result<Self::Value, A::Error> {
                let mut values = Vec::new();
                let mut bytes = SizeLimit(0);
                while let Some(value) = sequence.next_element::<T>()? {
                    if values.len() >= LIMIT {
                        return Err(A::Error::custom(
                            "loading sequence exceeds its entry budget",
                        ));
                    }
                    serde_json::to_writer(&mut bytes, &value).map_err(A::Error::custom)?;
                    values.push(value);
                }
                Ok(BoundedSequence(values))
            }
        }
        deserializer.deserialize_seq(SequenceVisitor::<T, LIMIT>(PhantomData))
    }
}

pub(crate) fn bounded_strings<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<String>, D::Error> {
    Ok(
        BoundedSequence::<Text, MAX_ENTRIES>::deserialize(deserializer)?
            .0
            .into_iter()
            .map(|text| text.0)
            .collect(),
    )
}

pub(super) fn bounded_native_schemas(
    source: &str,
) -> crate::Result<Vec<crate::native_project::NativeProjectSchema>> {
    serde_json::from_str::<BoundedSequence<crate::native_project::NativeProjectSchema, MAX_ENTRIES>>(source)
        .map(|schemas| schemas.0)
        .map_err(|error| super::serialization_error(&error))
}

pub(super) fn bounded_json(value: &(impl Serialize + ?Sized)) -> crate::Result<String> {
    struct Writer(Vec<u8>);
    impl std::io::Write for Writer {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if self.0.len().saturating_add(bytes.len()) > MAX_RECORD_BYTES {
                return Err(std::io::Error::other(
                    "loading input exceeds its byte budget",
                ));
            }
            self.0.extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut writer = Writer(Vec::new());
    serde_json::to_writer(&mut writer, value)
        .map_err(|error| super::serialization_error(&error))?;
    Ok(String::from_utf8(writer.0).expect("JSON is UTF-8"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_and_decoding_bound_small_entry_vectors_before_retaining_them() {
        let mut loading = LoadingInputs::default();
        let path = String::new();
        assert!(loading
            .record_modules(
                std::path::Path::new("/"),
                std::iter::repeat_n(&path, MAX_ENTRIES + 1)
            )
            .is_err());
        assert!(loading.0.membership.is_empty());
        let entries = std::iter::repeat_n("\"\"", MAX_ENTRIES + 1)
            .collect::<Vec<_>>()
            .join(",");
        let source = format!(
            r#"{{"files":{{}},"paths":{{}},"membership":[{{"kind":"modules","root":"/","paths":[{entries}]}}]}}"#
        );
        assert!(serde_json::from_str::<LoadingInputs>(&source)
            .unwrap_err()
            .to_string()
            .contains("entry budget"));
    }

    #[test]
    fn legacy_resolver_membership_without_package_cannot_be_replayed() {
        let source = r#"{"files":{},"paths":{},"membership":[{"kind":"resolver_files","root":"/workspace/package","include":["metadata.lock"],"exclude":[],"paths":["metadata.lock"]}]}"#;
        assert!(serde_json::from_str::<LoadingInputs>(source)
            .unwrap_err()
            .to_string()
            .contains("missing resolver package"));
    }

    #[test]
    fn capture_serialization_stops_at_the_byte_limit() {
        assert!(bounded_json(&"x".repeat(MAX_RECORD_BYTES)).is_err());
    }
}
