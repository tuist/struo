# Host functions

Resolvers, implementations and planners can read the computer that runs Struo with
these functions. They work while the graph loads or a target is analyzed. While a
schema loads they return an empty value. Deferred callbacks can read files but
cannot run commands.

Struo records each answer. A later command asks the same questions, and analyzes
again when an answer changed.

Modules are trusted code, because `host_command` runs programs while the graph
loads. Load modules only from sources you trust. A discovery command must give the
same answer each time and must not change the project or its outputs. Temporary
files belong under `.struo/tmp`. Do builds and downloads in actions.

## Platform, environment and tools

```starlark
compiler = host_which("cc")
flags = host_env("CFLAGS", default = None)
```

| Function | Returns |
| --- | --- |
| `host_os()`, `host_arch()` | Names such as `linux` and `x86_64` |
| `workspace_root()` | Absolute path of the workspace |
| `host_env(name, default = "", *, preserve_absence = False)` | One variable, or `default` when unset. `default = None` tells an unset variable from an empty one, and `preserve_absence = True` is short for that. A value that is not UTF-8 fails |
| `host_env_snapshot(name, *, include_value = False)` | `{"state": ..., "value": ...}`; see below |
| `host_environment_sha256()` | A digest of the whole environment. Any change to any variable changes it. Call it before a command whose answer depends on variables you cannot name |
| `host_which(name)` | Absolute path of a tool. Fails when it is missing |
| `host_which_optional(name)` | The same, or `""` when it is missing |
| `host_path_executable(name, cwd = None)` | The first match on `PATH` alone, without the workspace's tool versions, or `""` |
| `analysis_warning(message)` | Nothing. Prints a warning. It is not repeated when the analysis is reused |

`host_env_snapshot` returns a `state` of `{"kind": "absent"}` or
`{"kind": "sha256", "digest": "..."}`, which fits an environment guard in a
[source update](/reference/modules/resolvers#propose-changes-to-source-files). `value` is `None` unless
`include_value = True` and the value is UTF-8. Struo stores the name and digest,
never the value.

`host_path_executable` takes a plain file name. It checks relative and empty `PATH`
entries against `cwd`, an absolute path, and returns the first match even when it is
relative. It needs a Unix system.

## Run a discovery command

`host_command(argv, env = {}, cwd = None, merge_stderr = False, check = True, max_output_bytes = None, *, read_only_workspace = False, allow_network_bind = False, files = {})`
runs a command and returns its standard output:

```starlark
version = host_command([host_which("cc"), "--version"]).split("\n")[0]
```

| Option | Meaning |
| --- | --- |
| `cwd` | Absolute path, usually built from `workspace_root()` |
| `merge_stderr` | Add standard error to the result |
| `check` | `False` returns the output when the command fails, instead of failing |
| `max_output_bytes` | Raises the limit of 16 MiB |
| `files` | Relative paths mapped to text, for large inputs. `{{struo.command_files}}` in an `env` value becomes their directory. At most 4096 files and 16 MiB. Struo stores the text, so never pass a secret. Cannot be combined with `read_only_workspace` |
| `read_only_workspace` | Run without network access and with writes limited to a private directory |
| `allow_network_bind` | With `read_only_workspace`, also allow creating and binding a socket |

The command gets no standard input and must finish within five minutes. On Unix,
Struo ends any process left in its group. A command must not start a process that
detaches itself.

With `read_only_workspace = True`, the first argument must be an absolute path. The
command receives only the variables in `env`. `TMPDIR`, `TMP` and `TEMP` name the
private directory, and `HOME` does too unless you set it. Use
[`private_path`](/reference/modules/actions#outputs-and-paths) to name files in it. On Linux (x86-64 and
arm64), Struo records what the command reads, so read-only queries can reuse the
result without running it. On other systems, or when the command connects a
socket, they cannot. If the computer cannot enforce the protection, the command
does not run.

## Keep the result of a slow command

`host_cached_command(argv, inputs, env = {}, cwd = None, check = True, identity = None, *, files = {}, merge_stderr = False)`
keeps the output across commands until something you listed changes:

```starlark
graph = host_cached_command(
    [tool, "print-graph"],
    inputs = [workspace_root() + "/project.lock"],
)
```

| Option | Meaning |
| --- | --- |
| `inputs` | Absolute paths of every file and directory the command reads. A directory counts with everything below it |
| `cwd` | Absolute path. Defaults to the workspace root |
| `identity` | Extra text for the key, such as the result of a recorded walk, to notice added and removed files |
| `files` | As in `host_command`, and `{{struo.command_files}}` also works in `argv` |
| `check` | With `False`, a failing command returns its output, which is not kept |

The program, inputs, working directory and `env` select the answer. Struo also
runs the command again under an environment it has not seen, and remembers up to 16
environments for the same output. Values of `env` are not stored. The time limit is
that of `host_command`, and output holds at most 16 MiB. Do not use this for a
command with side effects.

## Lock a shared directory

`host_with_lock(name, callback)` calls a function without arguments while it holds
a lock that other Struo processes in the workspace respect, and returns the
function's result. Use the same name in every reader and writer of a shared
directory. Only resolvers can call it, and calls cannot be nested.

## Check out a repository while loading

| Function | Effect |
| --- | --- |
| `host_git_checkout(url, revision, path, cache_root)` | Check out one commit |
| `host_git_checkouts(repositories, cache_root)` | Check out a list of `{"url": ..., "revision": ..., "path": ...}` at the same time |

`revision` is a full commit ID. `path` is an absolute path inside the workspace, and
`cache_root` is an absolute path for shared repositories, which must stay in place
while the checkouts are used. In a list, the paths must be different and not contain
each other. A checkout of another address at `path` fails. Both return `None`.
Prefer [`git_acquire`](/reference/modules/file-actions#get-source-from-git) when an action can do the work.

## Read files and directories

These take paths on the computer. Build workspace paths with `workspace_root()`.

```starlark
lock = host_file_read(workspace_root() + "/project.lock", optional = True)
```

| Function | Returns |
| --- | --- |
| `host_file_read(path, *, capture_errors = False, optional = False, max_bytes = None)` | UTF-8 text of a file, at most 16 MiB. `max_bytes` lowers the limit |
| `host_file_contains(path, needle)` | Whether the text occurs in the file, at most 16 MiB |
| `host_file_cms_content(path)` | The text inside a signed [CMS](https://www.rfc-editor.org/rfc/rfc5652) message, at most 16 MiB. The signature is not checked, so do not trust the content |
| `host_file_sha256(path)`, `host_tree_sha256(path)` | Digest of a file, or of a directory's contents and structure |
| `host_file_size(path)` | Size in bytes |
| `host_file_mode(path)`, `host_path_mode(path)` | Unix permission bits of a file, or of a file or directory |
| `host_file_exists(path, *, no_follow = False)` | Whether a regular file exists |
| `host_directory_exists(path, *, no_follow = False)` | Whether a directory exists |
| `host_path_exists(path)` | Whether anything exists there, including a link |
| `host_symlink_target(path)` | Where a link points, as written, or `""` |
| `host_path_canonicalize(path)` | The real path of an existing file or directory |
| `host_path_is_within(path, root)` | Whether one existing path is inside another, after following links |
| `host_read_dir(path, *, exclude = [], max_entries = None)` | Sorted names in a directory, or `[]` when it is missing |

- `no_follow = True` returns `False` for a symbolic link at that path.
- `host_file_read(capture_errors = True)` returns `{"value": ..., "error": ...}`,
  with an error when the text is not UTF-8. A missing or oversized file still fails.
  With `optional = True`, any read failure returns `None`, or the error record, and
  this analysis is not reused.
- `host_read_dir(exclude = [...])` also ignores later changes to those names. Use it
  for build directories. `max_entries` returns
  `{"entries": [...], "complete": bool}` and stops after that many entries, counted
  before exclusions. `complete` is false when names are missing.
- `host_tree_sha256` rejects a link that leaves the directory and names that are not
  UTF-8.
- Paths and link targets that are not UTF-8 fail. The two mode functions need a Unix
  system and do not report owners.

A digest identifies a file on this computer. It does not send the file to another
one.

## Find source files

```starlark
sources = glob(ctx["srcs"], exclude = ["**/*_test.c"])
```

| Function | Returns |
| --- | --- |
| `glob(patterns, exclude = [], *, symlinks = None, ignore_files = [], ignore_symlinks = False, workspace_relative = False)` | Sorted workspace-relative paths of matching files in the package |
| `walk_files(root, excluded_paths = [], excluded_names = [], include_empty_directories = False, *, workspace_relative = False)` | Every file and link below a directory of the package |
| `walk_symlinks(root, excluded_paths = [], excluded_names = [], *, workspace_relative = False)` | One string per link: its path and its target, separated by a NUL character |
| `walk_workspace_files(root, excluded_paths = [], excluded_names = [])` | Like `walk_files`, from a workspace-relative directory |
| `glob_matches(pattern, path)` | Whether a path matches, without reading the disk |
| `glob_components(pattern)` | The pattern's path segments, without reading the disk |

In a pattern, `*` and `?` stay within one segment and `**` crosses segments.
Matching is case-sensitive, and a leading dot is an ordinary character. An invalid
pattern fails. `glob_components` keeps a separator inside `[...]` and keeps empty
segments.

| `glob` option | Meaning |
| --- | --- |
| `workspace_relative` | Patterns and exclusions start at the workspace root. For a walk, `root` does |
| `ignore_files` | Names such as `.gitignore` whose rules also remove matches, as Git applies them. Only files in the workspace count, never your global ignore file |
| `ignore_symlinks` | Leave out matches that are links |
| `symlinks = "reject"` | Fail when a match, or a directory above it, is a link. Cannot be combined with the two options above |

`glob` returns a path from a `srcs` dependency as written, even before the file
exists. It leaves out `.struo` directories unless a pattern in the root package
starts with `.struo/`.

For the walks, `excluded_paths` are relative to `root`, and excluded directories are
not entered. `include_empty_directories = True` also returns directories without
entries, so a copy keeps them. No walk follows links. Names that start with
`.struo-scratch-` never appear.

## Decode and encode data

These functions read only their arguments. A decoder fails on invalid input unless
you capture the error.

```starlark
manifest = toml_decode(ctx["files"]["project.toml"])
result = json_decode(text, capture_errors = True)
if result["error"]:
    fail(ctx["label"]["id"] + ": " + result["error"])
```

| Function | Notes |
| --- | --- |
| `json_decode(src, *, trailing_commas = False, comments = False, capture_errors = False, report_duplicates = False, report_order = False, toolchain_paths = False)` | See below |
| `json_encode(value)` | Compact text with sorted keys. Accepts `None`, booleans, integers, strings, lists and dictionaries with string keys, up to 128 levels deep |
| `toml_decode(src, *, capture_errors = False)` | At most 16 MiB |
| `yaml_decode(src, *, capture_errors = False, mapping_entries = False)` | Scalar keys become strings, and keys that then collide fail. `mapping_entries = True` needs a mapping at the root and returns `[[key, value], ...]` in source order |
| `hcl_decode(src)` | `None` for invalid HCL. Expressions stay as text. At most 16 MiB |
| `plist_decode(src, *, format = "xml", toolchain_paths = False)` | A property list. Dates become RFC 3339 strings and data becomes Base64. At most 256 levels. `format = "openstep"` reads the old ASCII format, where every scalar is a string and octal escapes above `\177` fail |
| `plist_encode(value)` | An XML property list, in insertion order. Accepts dictionaries with string keys, lists, tuples, strings, integers, floats and booleans |
| `xml_decode(text, *, preserve_comments = False)` | See below |
| `select_lines(text, *, key = None, needles = None, max_lines = None, max_line_chars = None)` | Matching lines of a large text; see below |

`capture_errors = True` returns `{"value": decoded, "error": None}`, or
`{"value": None, "error": message}`. Going over a size limit always fails.

`json_decode` options:

| Option | Meaning |
| --- | --- |
| `trailing_commas` | Accept a comma after the last value |
| `comments` | Accept `//` and `/* */` comments. At most 16 MiB |
| `report_duplicates` | Return `value` and `duplicates`. Each duplicate has `path` (a list of keys and indexes), `key`, `previous` and `value`. The last one wins in the decoded value |
| `report_order` | Return `value` and `object_keys`, which maps a JSON Pointer to the member names in source order, with `""` for the root |
| `toolchain_paths` | Turn placeholder text back into [toolchain paths](/reference/modules/toolchains). Also on `plist_decode` |

The two reports accept at most 16 MiB of source, 32,768 records and 16 MiB of
metadata, and are empty after a captured error. Both add `error` with
`capture_errors`.

`xml_decode` returns records with `name`, `attributes`, `text` and `children`, and
`comments` when you ask for them. `text` leaves out the children's text and does not
say where they stood in it. It reads XML 1.0 in UTF-8. ASCII text may declare
US-ASCII, ISO-8859-1, latin1 or windows-1252. Document type definitions, external or
unknown entities, invalid namespaces, XML 1.1 and entity references in namespace
declarations fail. It accepts 4 MiB of source, 64 levels, 32,768 elements, 128
active namespaces, 2 MiB of decoded text and 16 MiB of expanded attribute names.

`select_lines` returns
`{"lines": [...], "total_lines": int, "exceeded_lines": bool, "exceeded_line_chars": bool}`.
`lines` holds the lines that are not blank and contain one of `needles`, or all such
lines without `needles`. With `key`, `text` is a dictionary and `text[key]` is read.
`max_lines` and `max_line_chars` apply to the whole text, and `lines` is empty when
one is exceeded.

## Work with text, addresses and digests

```starlark
digest = content_digest(text, "sha256", output_encoding = "base64")
```

| Function | Notes |
| --- | --- |
| `content_sha256(text)` | SHA-256 as hexadecimal |
| `content_digest(text, algorithm, *, input_encoding = "utf8", output_encoding = "hex")` | `sha1`, `sha256`, `sha384`, `sha512`, `blake3` or `xxh3_64`. Input is `utf8`, `utf16le` or `hex`. Output is `hex`, `base64`, or `decimal` for `xxh3_64`. Do not use `xxh3_64` for security |
| `url_normalize(text, *, capture_errors = False)` | The standard form of an absolute address. Relative addresses and invalid hosts or ports fail |
| `percent_decode(text)` | Decodes once. `+` and malformed escapes stay. Invalid UTF-8 fails |
| `form_urlencode(pairs)`, `form_urldecode(text, *, lossy = False)` | Form data as ordered pairs of strings, with duplicates kept. `lossy = True` replaces invalid UTF-8 |
| `unicode_normalize(text, *, form = "NFC")` | `NFC`, `NFD`, `NFKC` or `NFKD` |
| `unicode_is_xid(text, *, position = "start")` | Whether one character can start an identifier, or continue one with `position = "continue"`, in Unicode 17 |
| `freeze(value)` | An immutable copy. Cycles fail |
