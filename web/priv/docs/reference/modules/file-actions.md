# File and download actions

Copying files, packing an archive or downloading a release needs no shell script. These functions
declare an [action](/reference/modules/actions) that Struo carries out itself, so it works the
same on every system and its result is cached like any other.

## File actions

These work on every platform without a shell. Paths are workspace-relative. Each
source is an input automatically, and `inputs` adds other paths that affect the
result. Where the signature shows them, `identifier` names the action and
`cacheable` defaults to `True`.

| Function | Effect |
| --- | --- |
| `write_path(path, content)` | Write a string or a list of byte values |
| `copy_path(source, destination, kind = "file", inputs = [], toolchain_identity = None, identifier = None, cacheable = True, *, strip_prefix = None, exclude_names = [])` | Copy files; see the kinds below |
| `link_path(source, destination, identifier = None)` | Create a relative link to an existing path. Never cached. Windows needs permission to create links |
| `prepare_path(path, kind, identifier = None)` | `"remove"` a path, create a `"directory"`, or `"unlink"` an entry that is not a directory. Never cached. `"unlink"` works on Linux and Apple systems and follows no symbolic link in the workspace path |
| `write_tree_digest(root, output, include_suffixes = [], inputs = [], identifier = None, cacheable = True)` | Write a list of the files in a directory with their digests. A missing directory gives an empty file |
| `materialize_host_file(source, destination)` | Copy one file from an absolute path on this computer, with its permissions |
| `materialize_host_tree(source, destination)` | Copy a directory from an absolute path on this computer |

`copy_path` has four kinds:

| `kind` | Copies |
| --- | --- |
| `"file"` | One path. A link to a directory becomes a real directory |
| `"executable_file"` | One file, marked executable |
| `"tree"` | Files and directory contents, replacing the destination and keeping links as links. `[]` makes an empty directory |
| `"files"` | A list of files into a directory, each at its path below `strip_prefix`. A file outside `strip_prefix` fails analysis. The outputs are the files, so several copies can fill one directory |

```starlark
copy_path(["web/a.css", "web/js/b.js"], out_dir, kind = "files", strip_prefix = "web")
copy_path("vendor/Kit.framework", bundle, kind = "tree", exclude_names = ["Headers", "*.tbd"])
```

Prefer one `"files"` copy over many single copies, because every action has its own
cache lookup. `exclude_names` applies to `"tree"` and skips matching entries at any
depth, with everything below them. A pattern is a name or `*suffix`, without `/`. A
source you pass directly is always copied. A `"tree"` destination cannot be the
workspace root, and its parent cannot pass through a link. Declaring the same copy
twice in one target has no effect, so helpers can repeat it.

Both `materialize_host_*` functions record the content during analysis and check it
again when they run. In a directory, a link to a file outside it is copied as that
file, and a link to a directory outside it fails analysis.

## Archives

`write_archive(entries, output, sha256_output = None, format = "tar", inputs = [], identifier = None, cacheable = True, uncompressed_sha256_output = None)`
writes an archive whose bytes depend only on its entries. Each `source` is an input automatically:

```starlark
write_archive(
    [
        {"kind": "file", "source": binary, "path": "bin/tool", "mode": 493},
        {"kind": "symlink", "target": "tool", "path": "bin/tool-latest"},
    ],
    archive,
    format = "tar.gz",
)
```

| Entry key | Default | Meaning |
| --- | --- | --- |
| `kind` | | `"file"`, `"directory"`, `"tree"` or `"symlink"` |
| `path` | | Path in the archive |
| `source` | | File or directory to add. Only for `"file"` and `"tree"`, and required there |
| `target` | | Where the link points. Only for `"symlink"`, and required there |
| `mode` | 420 (0644), or 493 (0755) for a directory | Permission bits, at most 4095 |
| `directory_mode` | 493 (0755) | Permission bits of directories in a tree |
| `owner_id`, `group_id`, `mtime` | `0` | Numeric owner, group and modification time |

`format` is `"tar"`, `"tar.gz"` or `"zip"`. `sha256_output` receives the digest of
the archive. `uncompressed_sha256_output` receives the digest of the tar inside a
`"tar.gz"`, and other formats reject it. A zip has fixed timestamps and does not
store owners. Outputs cannot overlap a source or each other, or be symbolic links.

| Function | Extracts |
| --- | --- |
| `extract_archive(*, source, destination, format, strip_components = 0, identifier = None)` | A workspace archive in any format `download` accepts, including one that an earlier action wrote |
| `extract_zip(source, destination)` | A workspace zip file |

The source is an input, and the destination is replaced. The two cannot overlap or
be symbolic links. A bad archive leaves an existing destination as it was. The
size rules of [`download`](#downloads) apply, based on the size of the file.

## Downloads

`download(*, urls, destination, integrity, extract = None, strip_components = 0, executables = [], request_headers = {}, authorization_env = None, memory_bytes = None, identifier = None)`
fetches content whose digest you know:

```starlark
download(
    urls = ["https://example.com/tool-1.2.0.tar.gz"],
    destination = declare_output("tool"),
    integrity = {"sha256": tool_sha256},
    extract = "tar.gz",
    strip_components = 1,
)
```

| Option | Meaning |
| --- | --- |
| `urls` | `http://`, `https://` or absolute `file://` addresses, tried in order until one serves the right bytes |
| `integrity` | A string such as `"sha512-<base64>"`, or one entry such as `{"sha256": "<hex>"}`. Supports `sha1`, `sha256`, `sha384` and `sha512`. Two different values for the strongest algorithm are rejected |
| `extract` | `None` keeps the file. `"zip"`, `"tar"`, `"tar.gz"`, `"tar.xz"`, `"tar.zst"`, `"nar.xz"` or `"nar"` writes a directory |
| `strip_components` | Leading path segments to drop from each entry |
| `executables` | Files below the destination to make executable. A missing one fails. Without `extract`, its one entry names the downloaded file, and the destination becomes a directory |
| `request_headers` | Extra headers with lowercase names. Never put a secret here |
| `authorization_env` | Name of an environment variable that holds the whole `Authorization` header, or a scheme and a name, such as `Bearer API_TOKEN`, when the variable holds only the credential. Struo reads it when the action runs and never stores it |
| `memory_bytes` | Memory to reserve. It decides how many downloads run at once, and an archive's entry list may use a quarter of it |

The cache key holds the integrity, extraction, `executables` and destination, not the
addresses, headers or credentials. Tar extraction skips hard links, keeps symbolic links that stay inside
the destination, and sets modes to 0755 or 0644. Tar paths and link targets hold at
most 4096 bytes. Nar extraction needs a Unix system, a directory at the root of
the archive and `strip_components = 0`. With `"nar"`, `integrity` is that of the
uncompressed archive, and a mirror may serve it as xz, zstd or uncompressed.

By default, an archive may hold at most 4 GiB and one million entries. Its files may expand to
at most 4 GiB, or 64 times the download size if that is smaller. A download fails
after 30 seconds without progress, or after 30 minutes. Zip files with several
disks, extra leading or trailing data or inconsistent records are refused.

| Shorthand | Same as |
| --- | --- |
| `download_file(url, sha256, destination, authorization_env = None, identifier = None, cacheable = True)` | `download` with one address and no extraction |
| `download_and_extract(url, sha256, destination, authorization_env = None, identifier = None, cacheable = True)` | `download` with one address and `extract = "zip"` |

## Get source from Git

`git_acquire(*, url, revision, destination, submodules, omit_absolute_links = False, cache_only = False, identifier = None)`
writes the files of one commit, without Git metadata:

| Option | Meaning |
| --- | --- |
| `url` | Anonymous HTTPS, or an absolute `file://` address in canonical form. No credentials, query or fragment |
| `revision` | Full commit ID of 40 or 64 hexadecimal characters. Branches and tags are not accepted |
| `submodules` | Required: `"reject"`, `"omit"` or `"recursive"` |
| `omit_absolute_links` | `True` leaves out links to absolute paths, such as those of a root filesystem kept in a submodule, and directories that hold nothing else |
| `cache_only` | `True` fails instead of contacting the origin when the result is not cached. Not part of the cache key |

With `"recursive"`, each submodule is fetched at the commit its parent records, and
relative addresses resolve against the parent. An HTTPS repository cannot refer to
local files. A missing or ambiguous submodule entry fails.

Your Git configuration and credential helpers are not used. Executable bits and
links that stay inside the tree are kept, and other links that leave it fail. Local
repositories that store their objects elsewhere are not supported. The destination
cannot overlap the source or pass through a symbolic link.

Git paths can contain UTF-8 names. Struo keeps their original spelling and rejects
paths that collide after Unicode normalization or case folding. The same check
prevents a symbolic link from reaching another link through a different spelling.
On Linux and macOS, Struo keeps literal `?` characters in Git paths. On Windows,
Struo reports the unsupported path and stops rather than renaming or skipping it.

## Look up changing data

`fetch_response(...)` fetches something that can change, such as a package index,
and keeps the answer until you ask for a new one:

```starlark
fetch_response(
    url = "https://registry.example.com/left-pad",
    destination = declare_output("left-pad"),
    trust_identity = "public-registry.v1",
    refresh_identity = ctx["attr"].get("refresh") or "initial",
    max_bytes = 16 * 1024 * 1024,
    allow_not_found = True,
)
```

| Option | Default | Meaning |
| --- | --- | --- |
| `url` | | HTTP(S), an absolute `file://` address, or `git+https://` and `git+file://` for a repository's references |
| `destination` | | Directory that receives `body` and `response.json` |
| `trust_identity` | | Name of the trust rules this answer belongs to. Not a secret. Use a different one for each private source |
| `refresh_identity` | | Change it to fetch again. Answers never expire by themselves |
| `max_bytes` | | Largest accepted response |
| `integrity` | `None` | Expected digest, as in `download` |
| `record_sha256` | `False` | Add the SHA-256 digest of `body` to `response.json` as `sha256`. The body may then be as large as an archive |
| `authorization_env` | `None` | Environment variable that holds the `Authorization` header, or `Bearer NAME`, as in `download` |
| `request_headers` | `{}` | Extra headers with lowercase names. Never put a secret here |
| `response_headers` | `[]` | Lowercase names of headers to keep in `response.json` |
| `allow_not_found` | `False` | Return a 404 as an answer |
| `capture_errors` | `False` | Return other HTTP and network errors as answers |
| `follow_redirects` | `False` | Follow at most ten requests. Never from HTTPS to HTTP, and without the authorization header on another origin |
| `cache_only` | `False` | Fail instead of contacting the source when nothing is cached. An infrastructure provider's cache still counts |
| `memory_bytes` | default estimate | Memory to reserve. Also limits the response to a sixteenth of it |
| `git_revision`, `git_object_prefix` | `None`, `False` | Resolve one commit; see below |

`response.json` holds `version = 1` and a `status`:

| `status` | When | Other fields |
| --- | --- | --- |
| `found` | Success | `headers`, when requested: each present name mapped to a list of values |
| `not_found` | 404 with `allow_not_found`; 404 or 410 with `capture_errors` | `http_status` with `capture_errors` |
| `error` | Any other failure with `capture_errors` | `error_kind`: `http`, `transport` or `timeout`; `http_status` when there was a response |

`body` is empty unless the status is `found`. With `capture_errors`, a 403 that says
the request limit is used up is an `error` too. Other 401, 403 and 407 responses, proxy
refusals, invalid options, size limits and a wrong digest always fail. Header
options hold at most 64 KiB and 128 names or values, with names up to 256 bytes.
Credential, routing and transport headers are rejected. Addresses cannot contain
credentials or a fragment.

For Git addresses, `body` is the raw output of `git ls-remote --symref`. With
`git_revision`, it is the full commit ID that the expression resolves to and a
newline. The expression can be a short ID, a tag or an ancestor such as `main~1`,
up to 4096 bytes, without spaces, options or path selectors. An expression that
does not resolve fails. `git_object_prefix = True` requires the expression to start
with 4 to 64 hexadecimal digits that match exactly one object, so a branch with
such a name is never used. Git addresses do not accept header options,
`allow_not_found`, `capture_errors`, `follow_redirects`, `integrity`,
`record_sha256` or `authorization_env`.

When several builds fetch the first answer at once, the local cache picks one
answer for all of them. With Tuist or another REAPI service, those builds may
use different answers. Later lookups use the last answer stored. See
[Retained answers](/reference/infrastructure/cache#retained-answers) for each
provider's behavior and when Struo refuses a lookup.
