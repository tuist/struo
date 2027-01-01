//! Markdown CLI reference generator.
//!
//! Walks the static command metadata exposed by [`Cli`] and emits one
//! markdown file per leaf or intermediate command into `out`, plus a
//! top-level `index.md`. Driven by the hidden `struo reference --out`
//! subcommand and called from the docs build (`npm run
//! build:reference`), so the website's flag, synopsis, and exit-code
//! sections always reflect the real command declarations instead of
//! drifting from the code.

use std::fmt::Write;
use std::fs;
use std::path::Path;
use std::process::ExitCode;

use anyhow::{Context, Result};
use usage_rs::spec::{ArgMeta, CommandMeta, FlagMeta};
use usage_rs::DoubleDash;

use crate::cli::Cli;

/// Generate the full reference under `out`.
///
/// Returns a successful exit code on completion. Layout produced:
///
/// ```text
/// out/
///   index.md            # link list of all commands
///   build.md
///   run.md
///   ...
///   cache.md            # `struo cache` (lists its subs)
///   cache/
///     stats.md
///     get.md
///     ...
/// ```
pub fn generate(out: &Path) -> Result<ExitCode> {
    fs::create_dir_all(out)
        .with_context(|| format!("creating reference output dir `{}`", out.display()))?;

    for (id, body) in cli_pages() {
        let path = out.join(id).with_extension("md");
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&path, body)
            .with_context(|| format!("writing reference page `{}`", path.display()))?;
    }

    let mcp_dir = out.join("mcp");
    fs::create_dir_all(&mcp_dir)
        .with_context(|| format!("creating reference mcp dir `{}`", mcp_dir.display()))?;
    write_mcp_tools_page(&mcp_dir)?;

    Ok(ExitCode::SUCCESS)
}

struct CommandEntry {
    /// Path segments after the binary name (e.g. `["cache", "stats"]`).
    /// Empty for the root command itself, which we render at
    /// `index.md` only; the per-command files start at depth 1.
    path: Vec<String>,
    about: Option<String>,
    long_about: Option<String>,
    /// Concrete options, in declaration order.
    options: Vec<OptionEntry>,
    positionals: Vec<PositionalEntry>,
    /// Direct child subcommand path segments. Used by intermediate
    /// command pages to link to their children.
    children: Vec<String>,
}

struct OptionEntry {
    name: String,
    required: bool,
    description: Option<String>,
    takes_value: bool,
    value_name: Option<String>,
    default: Option<String>,
}

struct PositionalEntry {
    name: String,
    description: Option<String>,
    required: bool,
    after_double_dash: bool,
    repeats: bool,
}

fn walk(
    cmd: &CommandMeta<'_>,
    path: &mut Vec<String>,
    entries: &mut Vec<CommandEntry>,
    is_root: bool,
) {
    if !is_root {
        let children: Vec<String> = cmd
            .subcommands
            .iter()
            .copied()
            .filter(|sub| !sub.hide)
            .map(|sub| sub.cmd.name.to_string())
            .collect();
        entries.push(CommandEntry {
            path: path.clone(),
            about: cmd.about.map(ToString::to_string),
            long_about: cmd.long_about.map(ToString::to_string),
            options: collect_options(cmd),
            positionals: collect_positionals(cmd),
            children,
        });
    }
    for sub in cmd.subcommands {
        if sub.hide {
            continue;
        }
        path.push(sub.cmd.name.to_string());
        walk(sub, path, entries, false);
        path.pop();
    }
}

fn collect_options(cmd: &CommandMeta<'_>) -> Vec<OptionEntry> {
    cmd.flags
        .iter()
        .filter(|arg| !arg.hide && !arg.builtin)
        .map(option_entry)
        .collect()
}

fn collect_positionals(cmd: &CommandMeta<'_>) -> Vec<PositionalEntry> {
    cmd.args
        .iter()
        .filter(|arg| !arg.hide)
        .map(positional_entry)
        .collect()
}

fn option_entry(arg: &FlagMeta<'_>) -> OptionEntry {
    let mut name = String::new();
    for short in arg.flag.shorts {
        if !name.is_empty() {
            name.push_str(", ");
        }
        write!(&mut name, "-{}", *short as char).ok();
    }
    for long in arg.flag.longs {
        if !name.is_empty() {
            name.push_str(", ");
        }
        write!(&mut name, "--{long}").ok();
    }
    if name.is_empty() {
        name = arg.flag.name.to_string();
    }
    let takes_value = arg.flag.takes_value;
    let value_name = arg
        .value_name
        .or_else(|| arg.value_names().first().copied())
        .map(ToString::to_string);
    let default = arg.default.first().map(ToString::to_string);
    OptionEntry {
        name,
        required: arg.required,
        description: arg.help.map(ToString::to_string),
        takes_value,
        value_name,
        default,
    }
}

fn positional_entry(arg: &ArgMeta<'_>) -> PositionalEntry {
    PositionalEntry {
        name: arg
            .value_names
            .first()
            .copied()
            .unwrap_or(arg.arg.name)
            .to_string(),
        description: arg.help.map(ToString::to_string),
        required: arg.required,
        after_double_dash: arg.arg.double_dash == DoubleDash::Required,
        repeats: arg.arg.var,
    }
}

fn render_command_page(bin: &str, entry: &CommandEntry, entries: &[CommandEntry]) -> String {
    let mut body = String::new();
    let command_path = format!("{bin} {}", entry.path.join(" "));
    writeln!(&mut body, "# `{command_path}`\n").ok();
    if let Some(about) = &entry.about {
        writeln!(&mut body, "{about}\n").ok();
    }

    let synopsis = build_synopsis(&command_path, entry);
    writeln!(&mut body, "## Synopsis\n").ok();
    writeln!(&mut body, "```text\n{synopsis}\n```\n").ok();

    if let Some(long) = entry
        .long_about
        .as_deref()
        .and_then(|l| trim_leading_about(l, entry.about.as_deref()))
    {
        writeln!(&mut body, "## Description\n").ok();
        writeln!(&mut body, "{long}\n").ok();
    }

    render_arguments(&mut body, &entry.positionals);
    render_options(&mut body, &entry.options);
    render_subcommands(&mut body, bin, entry, entries);

    body
}

fn build_synopsis(command_path: &str, entry: &CommandEntry) -> String {
    let mut synopsis = command_path.to_string();
    for option in entry.options.iter().filter(|option| option.required) {
        let flag = option.name.rsplit(", ").next().unwrap_or(&option.name);
        write!(&mut synopsis, " {flag}").ok();
        if option.takes_value {
            write!(
                &mut synopsis,
                " <{}>",
                option.value_name.as_deref().unwrap_or("VALUE")
            )
            .ok();
        }
    }
    if entry.options.iter().any(|option| !option.required) {
        synopsis.push_str(" [OPTIONS]");
    }
    if entry.path == ["query"] {
        return format!("{synopsis} <QUERY>\n{synopsis} <SUBCOMMAND>");
    }
    for positional in &entry.positionals {
        if positional.after_double_dash {
            write!(&mut synopsis, " [-- <{}>...]", positional.name).ok();
            continue;
        }
        if positional.required {
            write!(&mut synopsis, " <{}>", positional.name).ok();
        } else {
            write!(&mut synopsis, " [{}]", positional.name).ok();
        }
        if positional.repeats {
            synopsis.push_str("...");
        }
    }
    if !entry.children.is_empty() {
        synopsis.push_str(" <SUBCOMMAND>");
    }
    synopsis
}

fn render_arguments(body: &mut String, positionals: &[PositionalEntry]) {
    if positionals.is_empty() {
        return;
    }
    writeln!(body, "## Arguments\n").ok();
    writeln!(body, "| Argument | Required | Description |").ok();
    writeln!(body, "| --- | --- | --- |").ok();
    for positional in positionals {
        let required = if positional.required { "yes" } else { "no" };
        let description = positional.description.as_deref().unwrap_or("");
        let name = &positional.name;
        writeln!(body, "| `<{name}>` | {required} | {description} |").ok();
    }
    body.push('\n');
}

fn render_options(body: &mut String, options: &[OptionEntry]) {
    if options.is_empty() {
        return;
    }
    writeln!(body, "## Options\n").ok();
    writeln!(body, "| Flag | Value | Default | Description |").ok();
    writeln!(body, "| --- | --- | --- | --- |").ok();
    for opt in options {
        let value = if opt.takes_value {
            format!("`<{}>`", opt.value_name.as_deref().unwrap_or("VALUE"))
        } else {
            "(flag)".to_string()
        };
        let default = match opt.default.as_deref().filter(|d| !d.is_empty()) {
            Some(d) => format!("`{d}`"),
            None => String::new(),
        };
        let description = opt.description.as_deref().unwrap_or("");
        let name = &opt.name;
        writeln!(body, "| `{name}` | {value} | {default} | {description} |").ok();
    }
    body.push('\n');
}

fn render_subcommands(
    body: &mut String,
    bin: &str,
    entry: &CommandEntry,
    entries: &[CommandEntry],
) {
    if entry.children.is_empty() {
        return;
    }
    writeln!(body, "## Subcommands\n").ok();
    // Hoist `parent` to a local so every interpolation in the bullet
    // line is an inline capture; mixing implicit captures and
    // positional placeholders here is unnecessarily hard to read.
    let parent = entry.path.join(" ");
    for child in &entry.children {
        let mut child_path = entry.path.clone();
        child_path.push(child.clone());
        let child_link = format!("/reference/cli/{}", child_path.join("/"));
        write!(body, "- [`{bin} {parent} {child}`]({child_link})").ok();
        let about = entries
            .iter()
            .find(|candidate| candidate.path == child_path)
            .and_then(|candidate| candidate.about.as_deref());
        if let Some(about) = about {
            write!(body, ": {about}").ok();
        }
        body.push('\n');
    }
    body.push('\n');
}

pub(crate) fn cli_pages() -> Vec<(String, String)> {
    let spec = Cli::spec();
    let bin = spec.bin.unwrap_or(spec.name);
    let mut entries = Vec::new();
    walk(spec.root, &mut Vec::new(), &mut entries, true);
    let mut pages = vec![("cli/index".to_owned(), render_index(bin, &entries))];
    for entry in &entries {
        let body = render_command_page(bin, entry, &entries);
        pages.push((
            format!("cli/{}", entry.path.join("/")),
            trim_trailing_blank_lines(body),
        ));
    }
    pages
}

fn trim_trailing_blank_lines(mut body: String) -> String {
    while body.ends_with("\n\n") {
        body.pop();
    }
    body
}

/// Return the prose portion of a command's long description, dropping
/// the leading summary sentence. Returns `None` when
/// there is no extra prose past the summary.
fn trim_leading_about<'a>(long: &'a str, about: Option<&str>) -> Option<&'a str> {
    let trimmed = long.trim_start();
    let trailing = match about {
        Some(about) => {
            // The leading summary may or may not end with a period; try
            // both and pick whichever actually matched. After stripping,
            // also peel off the blank line that separates the summary
            // from the prose so we don't render a hanging newline.
            let without_summary = trimmed
                .strip_prefix(about)
                .or_else(|| trimmed.strip_prefix(about.trim_end_matches('.')))
                .or_else(|| {
                    about
                        .strip_suffix('.')
                        .and_then(|stripped| trimmed.strip_prefix(stripped))
                });
            without_summary.map_or(trimmed, |rest| {
                rest.trim_start_matches(|c: char| c == '.' || c.is_whitespace())
            })
        }
        None => trimmed,
    };
    if trailing.is_empty() {
        None
    } else {
        Some(trailing)
    }
}

/// Render `mcp/tools.md` from the shared catalog so the reference
/// page can't drift from the tools the server advertises in
/// `tools/list`. Stable prose (transport, handshake, Claude Desktop
/// wiring) stays hand-authored in `docs/reference/mcp/index.md`.
fn write_mcp_tools_page(out: &Path) -> Result<()> {
    let body = render_mcp_tools_page();
    let path = out.join("tools.md");
    fs::write(&path, body)
        .with_context(|| format!("writing reference mcp tools page `{}`", path.display()))?;
    Ok(())
}

pub(crate) fn render_mcp_tools_page() -> String {
    let mut body = String::new();
    writeln!(&mut body, "# Model Context Protocol Tools\n").ok();
    writeln!(
        &mut body,
        "The tools that [`struo mcp`](/reference/cli/mcp) gives a coding agent over the [Model Context Protocol](https://modelcontextprotocol.io/), each with its input schema and an example result. Tools that need `--allow-run` stay hidden until you start the server with it. [Model Context Protocol](/reference/mcp/) describes how results and errors are wrapped.\n"
    )
    .ok();
    for tool in crate::commands::mcp::tool_catalog() {
        let name = tool.name;
        let description = tool.description;
        writeln!(&mut body, "## `{name}`\n").ok();
        writeln!(&mut body, "{description}\n").ok();
        if crate::commands::mcp::tool_requires_allow_run(name)
            && !tool.long_description.contains("--allow-run")
        {
            writeln!(&mut body, "Requires `struo mcp --allow-run`.\n").ok();
        }
        writeln!(&mut body, "{}\n", tool.long_description).ok();
        let schema = serde_json::to_string_pretty(&tool.input_schema)
            .unwrap_or_else(|_| tool.input_schema.to_string());
        writeln!(&mut body, "**Input schema**\n").ok();
        writeln!(&mut body, "```json\n{schema}\n```\n").ok();
        writeln!(&mut body, "**Example return**\n").ok();
        writeln!(&mut body, "```json\n{}\n```\n", tool.example_return).ok();
    }
    format!("{}\n", body.trim_end())
}

fn render_index(bin: &str, entries: &[CommandEntry]) -> String {
    let mut body = String::new();
    writeln!(&mut body, "# Command-line Reference\n").ok();
    writeln!(
        &mut body,
        "Every `{bin}` command, with its arguments and options. `{bin} <command> --help` prints the same text for the version you have installed. All commands also accept the [global options](/reference/#global-options), such as `--format json`.\n"
    )
    .ok();
    writeln!(&mut body, "## Commands\n").ok();
    let mut top_level: Vec<&CommandEntry> = entries.iter().filter(|e| e.path.len() == 1).collect();
    top_level.sort_by(|a, b| a.path.cmp(&b.path));
    for entry in top_level {
        let about = entry.about.as_deref().unwrap_or("");
        writeln!(
            &mut body,
            "- [`{bin} {name}`](/reference/cli/{name}): {about}",
            name = entry.path[0]
        )
        .ok();
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    // ---------- trim_leading_about ----------

    #[test]
    fn trim_leading_about_returns_none_when_long_matches_about_exactly() {
        assert_eq!(
            trim_leading_about("Build a target.", Some("Build a target.")),
            None
        );
    }

    #[test]
    fn trim_leading_about_drops_the_summary_and_blank_separator() {
        let long = "Build a target.\n\nExtra prose explaining the verb.";
        assert_eq!(
            trim_leading_about(long, Some("Build a target.")),
            Some("Extra prose explaining the verb.")
        );
    }

    #[test]
    fn trim_leading_about_tolerates_about_without_trailing_period() {
        // The summary omits its trailing period while the long form keeps it.
        let long = "Build a target.\n\nThe long form.";
        assert_eq!(
            trim_leading_about(long, Some("Build a target")),
            Some("The long form.")
        );
    }

    #[test]
    fn trim_leading_about_tolerates_long_without_trailing_period() {
        let long = "Build a target\n\nThe long form.";
        assert_eq!(
            trim_leading_about(long, Some("Build a target.")),
            Some("The long form.")
        );
    }

    #[test]
    fn trim_leading_about_keeps_the_whole_long_when_about_is_missing() {
        let long = "Standalone prose with no about.";
        assert_eq!(
            trim_leading_about(long, None),
            Some("Standalone prose with no about.")
        );
    }

    #[test]
    fn trim_leading_about_returns_none_for_empty_input() {
        assert_eq!(trim_leading_about("", None), None);
        assert_eq!(trim_leading_about("   \n  ", None), None);
    }

    fn entries() -> Vec<CommandEntry> {
        let mut entries = Vec::new();
        walk(Cli::spec().root, &mut Vec::new(), &mut entries, true);
        entries
    }

    #[test]
    fn walk_skips_hidden_subcommands_and_descends_into_children() {
        let entries = entries();
        let paths: Vec<Vec<String>> = entries.iter().map(|e| e.path.clone()).collect();
        assert!(paths.contains(&vec!["build".to_string()]));
        assert!(paths.contains(&vec!["cache".to_string()]));
        assert!(paths.contains(&vec!["cache".to_string(), "stats".to_string()]));
        assert!(!paths
            .iter()
            .any(|path| path.contains(&"reference".to_string())));
    }

    #[test]
    fn walk_records_about_and_long_about_when_present() {
        let entries = entries();
        let build = entries
            .iter()
            .find(|e| e.path == ["build".to_string()])
            .expect("build entry");
        assert!(build.about.is_some());
        assert!(build.long_about.is_some());
        let cache = entries
            .iter()
            .find(|e| e.path == ["cache".to_string()])
            .expect("cache entry");
        assert!(cache.children.contains(&"stats".to_string()));
    }

    // ---------- generate (end-to-end) ----------

    #[test]
    fn write_command_files_renders_synopsis_options_arguments_and_subcommands() {
        let tmp = TempDir::new().unwrap();
        assert_eq!(generate(tmp.path()).unwrap(), ExitCode::SUCCESS);
        let cli = tmp.path().join("cli");

        let build = std::fs::read_to_string(cli.join("build.md")).unwrap();
        assert!(build.contains("# `struo build`"));
        assert!(build.contains("## Synopsis"));
        assert!(build.contains("## Description"));

        let cache = std::fs::read_to_string(cli.join("cache.md")).unwrap();
        assert!(cache.contains("## Subcommands"));
        // Each child gets its own labelled link, and the format-string
        // cleanup keeps this in lockstep with the iteration variable.
        assert!(cache.contains("- [`struo cache stats`](/reference/cli/cache/stats)"));

        let stats = std::fs::read_to_string(cli.join("cache/stats.md")).unwrap();
        assert!(stats.contains("# `struo cache stats`"));
        assert!(cli.join("cache/action/get.md").is_file());
        let serve = std::fs::read_to_string(cli.join("cache/serve.md")).unwrap();
        assert!(serve.contains(
            "struo cache serve --data-dir <DATA_DIR> --token-file <TOKEN_FILE> [OPTIONS]"
        ));
        let query = std::fs::read_to_string(cli.join("query.md")).unwrap();
        assert!(query.contains("struo query <QUERY>\nstruo query <SUBCOMMAND>"));
    }

    #[test]
    fn write_index_lists_top_level_commands_in_sorted_order() {
        let entries = entries();
        let index = render_index("struo", &entries);
        // No "Generated from … crates/struo-cli/src/cli.rs" leak: the
        // index page is user-facing copy, not a developer note.
        assert!(!index.contains("crates/struo-cli"));
        assert!(!index.contains("build:reference"));
        // Top-level commands appear in sort order.
        let build_pos = index.find("struo build").expect("build entry");
        let cache_pos = index.find("struo cache").expect("cache entry");
        assert!(build_pos < cache_pos);
    }

    #[test]
    fn committed_mcp_tools_reference_matches_the_server_catalog() {
        let committed = include_str!("../../../web/priv/docs/reference/mcp/tools.md");
        assert_eq!(committed, render_mcp_tools_page());
    }
}
