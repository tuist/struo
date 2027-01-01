use serde::ser::SerializeSeq;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::graph::{
    AttrSchema, DepSchema, SourceReference, TargetKindExample, TargetKindExampleSource,
    TargetKindSchema, ToolRequirement, Verb,
};
use crate::native_project::NativeProjectSchema;

use super::PreludeExports;

// Public schema JSON deliberately omits resolvers and example locations.
#[derive(Serialize, Deserialize)]
#[serde(remote = "TargetKindSchema")]
#[allow(
    clippy::struct_excessive_bools,
    reason = "the cache mirrors the independent target-kind verb flags"
)]
struct Schema {
    kind: String,
    docs: String,
    attrs: Vec<AttrSchema>,
    has_resolver: bool,
    #[serde(default)]
    resolver_metadata_only: bool,
    #[serde(default)]
    lock: Option<String>,
    #[serde(default)]
    lock_per_target: bool,
    #[serde(default)]
    lock_name_fold: Option<String>,
    has_impl: bool,
    #[serde(default)]
    accepts_ready_dependencies: bool,
    deps: Vec<DepSchema>,
    providers: Vec<String>,
    verbs: Vec<Verb>,
    tools: Vec<ToolRequirement>,
    source_references: Vec<SourceReference>,
    #[serde(
        serialize_with = "serialize_examples",
        deserialize_with = "deserialize_examples"
    )]
    examples: Vec<TargetKindExample>,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "TargetKindExample")]
struct Example {
    name: String,
    slug: String,
    use_when: String,
    platforms: Vec<String>,
    #[serde(default)]
    entrypoint: Option<String>,
    source: TargetKindExampleSource,
}

#[derive(Serialize)]
struct ExampleRef<'a>(#[serde(with = "Example")] &'a TargetKindExample);

#[derive(Deserialize)]
struct OwnedExample(#[serde(with = "Example")] TargetKindExample);

fn serialize_examples<S: Serializer>(
    examples: &[TargetKindExample],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    let mut sequence = serializer.serialize_seq(Some(examples.len()))?;
    for example in examples {
        sequence.serialize_element(&ExampleRef(example))?;
    }
    sequence.end()
}

fn deserialize_examples<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<TargetKindExample>, D::Error> {
    Ok(Vec::<OwnedExample>::deserialize(deserializer)?
        .into_iter()
        .map(|example| example.0)
        .collect())
}

#[derive(Serialize)]
struct SchemaRef<'a>(#[serde(with = "Schema")] &'a TargetKindSchema);

#[derive(Deserialize)]
struct OwnedSchema(#[serde(with = "Schema")] TargetKindSchema);

#[derive(Serialize, Deserialize)]
enum MergedSchema<T> {
    BuiltIn(usize),
    Inline(T),
}

#[derive(Serialize)]
pub(super) struct RecordRef<'a> {
    built_in_target_kinds: Option<Vec<SchemaRef<'a>>>,
    target_kinds: Vec<MergedSchema<SchemaRef<'a>>>,
    native_projects: &'a [NativeProjectSchema],
}

impl<'a> RecordRef<'a> {
    pub(super) fn new(exports: &'a PreludeExports) -> Option<Self> {
        let built_in = match &exports.built_in_target_kinds {
            Some(schemas) => Some(schemas.as_ref().ok()?.as_slice()),
            None => None,
        };
        Some(Self {
            built_in_target_kinds: built_in.map(|schemas| schemas.iter().map(SchemaRef).collect()),
            target_kinds: exports
                .target_kinds
                .as_ref()
                .ok()?
                .iter()
                .map(|schema| {
                    built_in
                        .and_then(|schemas| {
                            schemas.iter().position(|candidate| candidate == schema)
                        })
                        .map_or(
                            MergedSchema::Inline(SchemaRef(schema)),
                            MergedSchema::BuiltIn,
                        )
                })
                .collect(),
            native_projects: exports.native_projects.as_ref().ok()?,
        })
    }
}

#[derive(Deserialize)]
pub(super) struct Record {
    built_in_target_kinds: Option<Vec<OwnedSchema>>,
    target_kinds: Vec<MergedSchema<Box<OwnedSchema>>>,
    native_projects: Vec<NativeProjectSchema>,
}

impl Record {
    pub(super) fn into_exports(self) -> Option<PreludeExports> {
        let built_in = self.built_in_target_kinds.as_deref().unwrap_or_default();
        let mut seen = vec![false; built_in.len()];
        let target_kinds = self
            .target_kinds
            .into_iter()
            .map(|schema| match schema {
                MergedSchema::Inline(schema) => Some(schema.0),
                MergedSchema::BuiltIn(index) => {
                    // Each built-in schema can be materialized at most once in the merged view.
                    if std::mem::replace(seen.get_mut(index)?, true) {
                        return None;
                    }
                    Some(built_in[index].0.clone())
                }
            })
            .collect::<Option<Vec<_>>>()?;
        Some(PreludeExports {
            built_in_target_kinds: self
                .built_in_target_kinds
                .map(|schemas| Ok(schemas.into_iter().map(|schema| schema.0).collect())),
            target_kinds: Ok(target_kinds),
            native_projects: Ok(self.native_projects),
        })
    }
}
