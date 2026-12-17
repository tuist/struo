use super::{absolute, changed, LoadingInputs, LoadingMembership, Path, Result};

impl LoadingInputs {
    pub(crate) fn record_resolver_files(
        &mut self,
        root: &Path,
        package: &str,
        include: &[String],
        exclude: &[String],
        paths: Vec<String>,
    ) -> Result<()> {
        let _scratch = super::reserve()?;
        self.record_observed_membership(LoadingMembership::ResolverFiles {
            root: absolute(root)?,
            package: package.to_owned(),
            include: include.to_vec(),
            exclude: exclude.to_vec(),
            paths,
        })
    }

    pub(crate) fn record_configuration_ancestors(
        &mut self,
        root: &Path,
        package: &str,
    ) -> Result<()> {
        let owner = root.join(package);
        for directory in owner
            .ancestors()
            .take_while(|directory| directory.starts_with(root))
        {
            self.path_exists(&directory.join(crate::TOML_BUILD_FILE_NAME))?;
            self.path_exists(&directory.join(crate::STARLARK_BUILD_FILE_NAME))?;
        }
        Ok(())
    }
}

pub(super) fn validate_resolver_files(
    root: &Path,
    package: &str,
    include: &[String],
    exclude: &[String],
    paths: &[String],
) -> Result<()> {
    let owner = root.join(package);
    let owner_changed = || changed(&owner.to_string_lossy());
    let canonical_owner = owner.canonicalize().map_err(|_| owner_changed())?;
    let mut seen = vec![false; paths.len()];
    for pattern in include {
        let matches = crate::analysis::expand_globs_with_excludes(
            root,
            package,
            std::slice::from_ref(pattern),
            exclude,
        )
        .map_err(|error| changed(&error.to_string()))?;
        for matched in matches {
            let index = paths.binary_search(&matched).map_err(|_| owner_changed())?;
            if seen[index] {
                continue;
            }
            let path = root.join(matched);
            if !path.starts_with(&owner)
                || (path.is_file()
                    && !path
                        .canonicalize()
                        .map_err(|_| owner_changed())?
                        .starts_with(&canonical_owner))
            {
                return Err(owner_changed());
            }
            seen[index] = true;
        }
    }
    if seen.contains(&false) {
        return Err(owner_changed());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolver_binary_to_text_changes_invalidate_loading() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("modules")).unwrap();
        std::fs::write(
            root.path().join("modules/input.star"),
            "def resolve(ctx):\n    return {}\nitem = target_kind(resolver = resolve)\n",
        )
        .unwrap();
        std::fs::write(root.path().join("struo.toml"), "[modules]\npaths = [\"modules/*.star\"]\n[[target]]\nname = \"item\"\nkind = \"item\"\nsrcs = [\"metadata.lock\"]\n").unwrap();
        std::fs::write(root.path().join("metadata.lock"), [0xff, 0xfe]).unwrap();
        let mut loading = LoadingInputs::default();
        let targets = crate::load_workspace_with_configuration_recorded(
            root.path(),
            &crate::BuildConfiguration::default(),
            &mut loading,
        )
        .unwrap();
        let engine = crate::analysis::AnalysisEngine::for_workspace(root.path())
            .unwrap()
            .with_loading_inputs(Some(loading));
        let (_, record) = engine
            .load_graph_workspace_from_targets_recorded(root.path(), targets)
            .unwrap();
        let loading = record.loading.unwrap();
        loading.validate_current().unwrap();
        std::fs::write(root.path().join("metadata.lock"), "selected").unwrap();
        assert!(loading.validate_current().is_err());
    }

    #[test]
    fn workspace_packages_retain_missing_configuration_ancestors() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("team/app")).unwrap();
        std::fs::write(root.path().join("struo.toml"), "").unwrap();
        std::fs::write(root.path().join("team/app/struo.toml"), "").unwrap();
        let mut loading = LoadingInputs::default();
        crate::load_workspace_with_configuration_recorded(
            root.path(),
            &crate::BuildConfiguration::default(),
            &mut loading,
        )
        .unwrap();
        assert_eq!(
            loading
                .configuration_preimages(root.path())
                .unwrap()
                .get("team/struo.toml"),
            Some(&None)
        );
        std::fs::write(root.path().join("team/struo.toml"), "").unwrap();
        assert!(loading.validate_current().is_err());
    }
}
