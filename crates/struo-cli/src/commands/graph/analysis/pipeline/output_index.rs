use std::collections::BTreeMap;
use std::ops::Bound::{Included, Unbounded};
use std::path::{Path, PathBuf};

pub(super) struct OutputIndex<T>(BTreeMap<PathBuf, Vec<T>>);

impl<T> Default for OutputIndex<T> {
    fn default() -> Self {
        Self(BTreeMap::new())
    }
}

impl<T> OutputIndex<T> {
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn insert(&mut self, path: &Path, output: T) {
        self.0.entry(path.to_path_buf()).or_default().push(output);
    }

    pub(super) fn remove(&mut self, path: &Path, mut matches: impl FnMut(&T) -> bool) {
        if let Some(outputs) = self.0.get_mut(path) {
            outputs.retain(|output| !matches(output));
            if outputs.is_empty() {
                self.0.remove(path);
            }
        }
    }

    pub(super) fn overlapping<'a>(&'a self, path: &'a Path) -> impl Iterator<Item = &'a T> {
        // Path ordering makes component descendants contiguous, unlike string ordering.
        let at_or_below = self
            .0
            .range::<Path, _>((Included(path), Unbounded))
            .take_while(move |(output, _)| output.starts_with(path))
            .flat_map(|(_, outputs)| outputs);
        let above = path
            .ancestors()
            .skip(1)
            // Rooted paths stop at the root, but an empty path is also a prefix.
            .filter(|ancestor| !ancestor.as_os_str().is_empty())
            .chain((!path.as_os_str().is_empty()).then_some(Path::new("")));
        #[cfg(windows)]
        let above = above.chain(rooted_volume_prefix(path));
        let above = above.filter_map(|ancestor| self.0.get(ancestor)).flatten();
        at_or_below.chain(above)
    }
}

#[cfg(windows)]
fn rooted_volume_prefix(path: &Path) -> Option<&Path> {
    let std::path::Component::Prefix(prefix) = path.components().next()? else {
        return None;
    };
    // A drive can match a rooted path without itself including the root.
    let volume = Path::new(prefix.as_os_str());
    (path.has_root() && !volume.has_root()).then_some(volume)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indexed_overlaps_match_component_prefixes() {
        let outputs = [
            "",
            "/",
            "out",
            "output",
            "out.ext",
            "out/x",
            "out/./x",
            "out//x/y/",
            "out/x-",
            "out/../external",
            "./out",
            "/out",
            "/out/x",
            "out/é/z",
            "C:",
            r"C:\",
            r"C:\out\x",
            r"C:out\x",
            r"\\server\share",
            r"\\server\share\out\x",
        ];
        let mut index = OutputIndex::default();
        for (i, output) in outputs.iter().enumerate() {
            index.insert(Path::new(output), i);
        }
        for input in outputs
            .into_iter()
            .chain(["out/x/y/z", "out/é", "out/missing"])
        {
            let input = Path::new(input);
            let expected = outputs
                .iter()
                .map(Path::new)
                .enumerate()
                .filter(|(_, output)| input.starts_with(output) || output.starts_with(input))
                .map(|(i, _)| i)
                .collect::<Vec<_>>();
            let mut actual = index.overlapping(input).copied().collect::<Vec<_>>();
            actual.sort_unstable();
            assert_eq!(actual, expected, "{input:?}");
        }
    }
}
