use std::collections::{BTreeMap, BTreeSet};

use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};

use crate::WorkspacePath;

#[derive(Default)]
pub(super) struct Counters {
    files: BTreeMap<String, BTreeMap<u64, u64>>,
    /// Test code the tests ran, reported without lines and left out of
    /// coverage figures: its executable line count and the lines any test
    /// hit. Observations carry only a test file's hit lines.
    test_files: BTreeMap<String, (u64, BTreeSet<u64>)>,
    /// Per file, each function by name: its first line and its calls.
    functions: BTreeMap<String, BTreeMap<String, (u64, u64)>>,
    paths: BTreeMap<String, usize>,
    scopes: Vec<Value>,
    collector: Option<[Value; 3]>,
    universe: Option<BTreeMap<String, BTreeSet<u64>>>,
}

impl Counters {
    /// Seeds each file's functions with those test discovery listed, so the
    /// ones no test ran are reported too.
    pub fn declare_functions(&mut self, universe: &Value) -> Result<()> {
        for (path, functions) in universe.as_object().into_iter().flatten() {
            self.add_functions(path, functions)?;
        }
        Ok(())
    }

    fn add_functions(&mut self, path: &str, functions: &Value) -> Result<()> {
        let folded = self.functions.entry(path.into()).or_default();
        for function in functions.as_array().into_iter().flatten() {
            let name = function_name(function["name"].as_str().context("missing function name")?);
            let line = function["line_number"]
                .as_u64()
                .filter(|line| *line > 0)
                .context("invalid function line")?;
            let calls = function["execution_count"]
                .as_u64()
                .context("invalid function count")?;
            let (first, total) = folded.entry(name).or_insert((line, 0));
            *first = (*first).min(line);
            *total = total
                .checked_add(calls)
                .context("coverage count overflow")?;
        }
        Ok(())
    }

    /// Names the collector of a skipped test, so a target that skipped every
    /// test still reports its coverage, as partial.
    pub fn unmeasured(&mut self, coverage: &Value) {
        let identity = ["tool", "tool_version", "platform"].map(|field| coverage[field].clone());
        if self.collector.is_none() && identity.iter().all(Value::is_string) {
            self.collector = Some(identity);
        }
    }

    pub fn observe(
        &mut self,
        target: &str,
        unit: &str,
        suite_separator: Option<&str>,
        coverage: &Value,
    ) -> Result<bool> {
        let identity = ["tool", "tool_version", "platform"].map(|field| coverage[field].clone());
        ensure!(
            identity
                .iter()
                .all(|value| value.as_str().is_some_and(|value| !value.is_empty())),
            "incomplete collector identity"
        );
        if let Some(previous) = &self.collector {
            ensure!(*previous == identity, "incompatible coverage collectors");
        }
        self.collector = Some(identity);
        let mut universe = BTreeMap::new();
        let mut tested = BTreeSet::new();
        let mut covered = Vec::new();
        for file in coverage["files"]
            .as_array()
            .context("missing instrumented files")?
        {
            let path = file["path"].as_str().context("missing instrumented path")?;
            WorkspacePath::try_from(path)?;
            let numbers = file["line_numbers"]
                .as_array()
                .context("missing instrumented lines")?;
            let counts = file["execution_counts"]
                .as_array()
                .context("missing execution counts")?;
            ensure!(
                numbers.len() == counts.len() && !numbers.is_empty(),
                "incomplete instrumented counters"
            );
            let test = file["is_test"] == true;
            let mut lines = BTreeSet::new();
            let mut hit = false;
            let mut counted = Vec::with_capacity(numbers.len());
            for (line, count) in numbers.iter().zip(counts) {
                let line = line
                    .as_u64()
                    .filter(|line| *line > 0)
                    .context("invalid instrumented line")?;
                let count = count.as_u64().context("invalid execution count")?;
                ensure!(lines.insert(line), "duplicate instrumented line");
                counted.push((line, count));
                hit |= count > 0;
            }
            if test {
                let executable = file["executable_lines"]
                    .as_u64()
                    .filter(|total| *total >= lines.len() as u64)
                    .context("invalid test file line count")?;
                let (total, hits) = self.test_files.entry(path.into()).or_default();
                *total = (*total).max(executable);
                hits.extend(
                    counted
                        .iter()
                        .filter(|(_, count)| *count > 0)
                        .map(|(line, _)| *line),
                );
            } else {
                let aggregate = self.files.entry(path.into()).or_default();
                for (line, count) in counted {
                    let total = aggregate.entry(line).or_default();
                    *total = total
                        .checked_add(count)
                        .context("coverage count overflow")?;
                }
            }
            if test {
                ensure!(
                    !universe.contains_key(path) && tested.insert(path),
                    "duplicate instrumented file"
                );
            } else {
                self.add_functions(path, &file["functions"])?;
                ensure!(
                    !tested.contains(path) && universe.insert(path.to_owned(), lines).is_none(),
                    "duplicate instrumented file"
                );
            }
            if hit {
                let next = self.paths.len();
                covered.push(*self.paths.entry(path.to_owned()).or_insert(next));
            }
        }
        let complete = !universe.is_empty()
            && self
                .universe
                .as_ref()
                .is_none_or(|previous| *previous == universe);
        self.universe = Some(universe);
        let (suite, name) = crate::test_identity(suite_separator, target, unit);
        self.scopes.push(
            json!({"kind":"test", "module":target, "suite":suite, "name":name, "files":covered}),
        );
        Ok(complete)
    }

    /// Whether any test has evidence.
    pub fn attributed(&self) -> bool {
        !self.scopes.is_empty()
    }

    pub fn finish(self, target: &str, complete: bool, result: &mut Value) {
        let mut paths = vec![String::new(); self.paths.len()];
        for (path, index) in self.paths {
            paths[index] = path;
        }
        result["coverage_evidence"] = json!({"status":if complete {"collected"} else {"failed"}, "paths":paths,
            "scopes":if complete {self.scopes} else {Vec::new()}});
        if let Some([tool, version, platform]) = self.collector {
            let files = self
                .files
                .into_iter()
                .map(|(path, lines)| {
                    let functions = functions(self.functions.get(&path), &lines);
                    json!({
                        "path":path, "targets":[target], "executable_lines":lines.len(),
                        "covered_lines":lines.values().filter(|count| **count > 0).count(),
                        "line_numbers":lines.keys().collect::<Vec<_>>(),
                        "execution_counts":lines.values().collect::<Vec<_>>(), "functions":functions,
                    })
                })
                .chain(self.test_files.into_iter().map(|(path, (total, hits))| {
                    // As `tuist cargo test` reports test code: its counts
                    // without its lines.
                    json!({
                        "path":path, "targets":[target], "is_test":true, "executable_lines":total,
                        "covered_lines":hits.len(),
                        "line_numbers":[], "execution_counts":[], "functions":[],
                    })
                }))
                .collect::<Vec<_>>();
            result["coverage"] = json!({"tool":tool,"tool_version":version,"platform":platform,"partial":!complete,"files":files});
        }
    }
}

/// A Rust function's coverage name as `tuist cargo test` reports it:
/// demangled without hashes, LLVM's `<file>;` prefix for local symbols and
/// the generic arguments every instantiation differs by. Other languages'
/// names come back as given.
fn function_name(name: &str) -> String {
    let symbol = name.rsplit([';', ':']).next().unwrap_or(name);
    let Ok(demangled) = rustc_demangle::try_demangle(symbol) else {
        return name.to_owned();
    };
    let demangled = format!("{demangled:#}");
    if !demangled.ends_with('>') {
        return demangled;
    }
    let mut depth = 0;
    for (index, character) in demangled.char_indices().rev() {
        match character {
            '>' => depth += 1,
            '<' => {
                depth -= 1;
                if depth == 0 {
                    return demangled[..index]
                        .strip_suffix("::")
                        .map_or(demangled.clone(), str::to_owned);
                }
            }
            _ => {}
        }
    }
    demangled
}

/// Each function with the executable lines it owns: those from its first line
/// up to the next function's, as the other Tuist clients attribute them.
fn functions(
    functions: Option<&BTreeMap<String, (u64, u64)>>,
    lines: &BTreeMap<u64, u64>,
) -> Vec<Value> {
    let mut starts = functions
        .into_iter()
        .flatten()
        .map(|(name, (line, calls))| (*line, name, *calls))
        .collect::<Vec<_>>();
    starts.sort();
    starts
        .iter()
        .enumerate()
        .map(|(index, (line, name, calls))| {
            let end = starts.get(index + 1).map_or(u64::MAX, |next| next.0);
            let owned = lines.range(*line..end).map(|(_, count)| *count);
            let (covered, executable) = owned.fold((0, 0), |(covered, total), count| {
                (covered + u64::from(count > 0), total + 1)
            });
            json!({"name":name, "line_number":line, "execution_count":calls,
                "covered_lines":covered, "executable_lines":executable})
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn functions_fold_instantiations_and_own_lines_until_the_next_function() {
        let mut counters = Counters::default();
        counters
            .declare_functions(&json!({"src/lib.rs":[
                {"name":"_RNvCs1a_5crate5other","line_number":8,"execution_count":0},
                {"name":"_RNvCs1a_5crate6unused","line_number":12,"execution_count":0}]}))
            .unwrap();
        let file = |calls: u64| {
            json!({"tool":"llvm","tool_version":"1","platform":"linux/x86_64","partial":false,
                "files":[{"path":"src/lib.rs","line_numbers":[2,3,8,9],"execution_counts":[calls,0,1,0],
                "functions":[
                    {"name":"_RINvCs1a_5crate5applylEB2_","line_number":2,"execution_count":calls},
                    {"name":"_RINvCs1a_5crate5applymEB2_","line_number":2,"execution_count":1},
                    {"name":"src/lib.rs;_RNvCs1a_5crate5other","line_number":8,"execution_count":1}]}]})
        };
        assert!(counters.observe("crate", "a", None, &file(2)).unwrap());
        assert!(counters.observe("crate", "b", None, &file(0)).unwrap());
        let mut result = json!({});
        counters.finish("crate", true, &mut result);
        assert_eq!(
            result["coverage"]["files"][0]["functions"],
            json!([
                {"name":"crate::apply","line_number":2,"execution_count":4,"covered_lines":1,"executable_lines":2},
                {"name":"crate::other","line_number":8,"execution_count":2,"covered_lines":1,"executable_lines":2},
                {"name":"crate::unused","line_number":12,"execution_count":0,"covered_lines":0,"executable_lines":0}
            ])
        );
    }
}
