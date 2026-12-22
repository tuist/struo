_GO_PACKAGE_SCAN = r'''package main

import (
    "bytes"
    "encoding/json"
    "errors"
    "fmt"
    "go/build"
    "go/parser"
    "go/token"
    "io"
    "io/fs"
    "os"
    "path"
    "path/filepath"
    "sort"
    "strconv"
    "strings"
    "unicode"
    "unicode/utf8"
)

const sourceLimit = 8 << 20

type module struct { Path, Version, Dir string; Main bool }
type config struct {
    Modules []module
    Module, Pattern, GOOS, GOARCH, GOROOT string
    Tests, Cgo bool
    Tags []string
    // Extraction reads Sources, which map each source path to the file that
    // holds its content, and writes Headers and References.
    Sources map[string]string
    Headers, References string
    // Loading restores RestoreHeaders and merges MergeReferences into References.
    RestoreHeaders, MergeReferences []string
}
// The relative literals in one file that can name files outside its directory.
type references struct { Reads, Includes []string }
type record struct {
    *build.Package
    Module *module `json:",omitempty"`
    DepOnly bool
    Standard bool
    EmbedFiles, TestEmbedFiles, XTestEmbedFiles []string
    Error *loadError `json:",omitempty"`
}
type loadError struct { Err string }
type scanner struct {
    config
    context build.Context
    records map[string]*record
    active map[string]bool
    files, bytes, directories int
}

func (s *scanner) budget() error {
    if s.files > 100000 || s.bytes > 64<<20 || s.directories > 100000 {
        return fmt.Errorf("go_package_budget: package loading exceeds the source metadata budget")
    }
    return nil
}

func (s *scanner) provider(imported string) (*module, string, error) {
    if imported == "C" || imported == "unsafe" { return nil, "", nil }
    if imported == "" || strings.ContainsAny(imported, "\\ :\t\n") || path.Clean(imported) != imported || strings.HasPrefix(imported, ".") {
        return nil, "", fmt.Errorf("go_import_invalid: invalid module import %q", imported)
    }
    standard := filepath.Join(s.GOROOT, "src", filepath.FromSlash(imported))
    if !strings.Contains(strings.Split(imported, "/")[0], ".") {
        if info, err := os.Stat(standard); err == nil && info.IsDir() { return nil, standard, nil }
    }
    var selected *module
    directory := ""
    for i := range s.Modules {
        m := &s.Modules[i]
        if imported != m.Path && !strings.HasPrefix(imported, m.Path + "/") { continue }
        candidate := filepath.Join(m.Dir, filepath.FromSlash(strings.TrimPrefix(strings.TrimPrefix(imported, m.Path), "/")))
        if _, err := os.Stat(m.Dir); os.IsNotExist(err) { continue }
        info, err := os.Stat(candidate)
        if err != nil || !info.IsDir() { continue }
        boundary := candidate
        nested := false
        for boundary != filepath.Clean(m.Dir) {
            if _, err := os.Stat(filepath.Join(boundary, "go.mod")); err == nil { nested = true; break }
            parent := filepath.Dir(boundary)
            if parent == boundary { return nil, "", fmt.Errorf("go_module_boundary: package escapes module") }
            boundary = parent
        }
        if nested { continue }
        if selected != nil { return nil, "", fmt.Errorf("go_import_ambiguous: %s is provided by %s and %s", imported, selected.Path, m.Path) }
        selected, directory = m, candidate
    }
    if selected != nil { return selected, directory, nil }
    for i := range s.Modules {
        m := &s.Modules[i]
        if imported == m.Path || strings.HasPrefix(imported, m.Path + "/") {
            if _, err := os.Stat(m.Dir); os.IsNotExist(err) { return m, "", nil }
        }
    }
    return nil, "", fmt.Errorf("go_import_unresolved: no selected module provides %s", imported)
}

func badEmbedName(name string) bool {
    if name == "" || strings.HasSuffix(name, ".") { return true }
    switch name { case ".git", ".hg", ".svn", ".bzr": return true }
    stem := strings.ToUpper(strings.Split(name, ".")[0])
    if stem == "CON" || stem == "PRN" || stem == "AUX" || stem == "NUL" { return true }
    if len(stem) == 4 && (strings.HasPrefix(stem, "COM") || strings.HasPrefix(stem, "LPT")) && stem[3] >= '1' && stem[3] <= '9' { return true }
    for _, r := range name {
        if r >= 128 { if !unicode.IsLetter(r) { return true }; continue }
        if !strings.ContainsRune("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789!#$%&()+,-.=@[]^_{}~ ", r) { return true }
    }
    return false
}

func (s *scanner) embeds(directory string, patterns []string) ([]string, error) {
    files := map[string]bool{}
    for _, pattern := range patterns {
        all := strings.HasPrefix(pattern, "all:")
        pattern = strings.TrimPrefix(pattern, "all:")
        if !fs.ValidPath(pattern) || pattern == "." { return nil, fmt.Errorf("go_embed_invalid: %s", pattern) }
        matches, err := filepath.Glob(filepath.Join(directory, filepath.FromSlash(pattern)))
        if err != nil { return nil, fmt.Errorf("go_embed_invalid: %w", err) }
        count := 0
        for _, match := range matches {
            for ancestor := match; ancestor != directory; ancestor = filepath.Dir(ancestor) {
                if badEmbedName(filepath.Base(ancestor)) { return nil, fmt.Errorf("go_embed_invalid: invalid file or directory name %s", ancestor) }
                if _, err := os.Stat(filepath.Join(ancestor, "go.mod")); err == nil { return nil, fmt.Errorf("go_embed_module_boundary: %s is in another module", match) }
                if ancestor != match {
                    info, err := os.Lstat(ancestor)
                    if err != nil { return nil, err }
                    if !info.IsDir() { return nil, fmt.Errorf("go_embed_unsupported: non-directory embed ancestor %s", ancestor) }
                }
            }
            err = filepath.WalkDir(match, func(name string, entry fs.DirEntry, walkError error) error {
                if walkError != nil { return walkError }
                s.directories++
                if err := s.budget(); err != nil { return err }
                base := entry.Name()
                if name != match && (badEmbedName(base) || (!all && (strings.HasPrefix(base, ".") || strings.HasPrefix(base, "_")))) {
                    if entry.IsDir() { return filepath.SkipDir }
                    if strings.HasPrefix(base, ".") || strings.HasPrefix(base, "_") { return nil }
                    if badEmbedName(base) { return fmt.Errorf("go_embed_invalid: invalid file name %s", name) }
                    return nil
                }
                if entry.IsDir() {
                    if _, err := os.Stat(filepath.Join(name, "go.mod")); err == nil { return filepath.SkipDir }
                    return nil
                }
                if !entry.Type().IsRegular() {
                    if name == match { return fmt.Errorf("go_embed_unsupported: non-regular embed input %s", name) }
                    return nil
                }
                relative, err := filepath.Rel(directory, name)
                if err != nil { return err }
                files[filepath.ToSlash(relative)] = true
                count++
                return nil
            })
            if err != nil { return nil, err }
        }
        if count == 0 { return nil, fmt.Errorf("go_embed_unmatched: pattern %s matches no embeddable files", pattern) }
    }
    out := make([]string, 0, len(files))
    for file := range files { out = append(out, file) }
    sort.Strings(out)
    return out, nil
}

func (s *scanner) load(imported string, root, tests, recursive bool) error {
    if imported == "C" || imported == "unsafe" { return nil }
    if s.active[imported] { return fmt.Errorf("go_import_cycle: %s", imported) }
    if old := s.records[imported]; old != nil { old.DepOnly = old.DepOnly && !root; return nil }
    m, directory, err := s.provider(imported)
    if err != nil { return err }
    if directory == "" {
        if m != nil { s.records[imported] = &record{Package: &build.Package{ImportPath: imported}, Module: m, DepOnly: !root, Error: &loadError{"go_module_source_missing: selected module source is unavailable for " + imported}} }
        return nil
    }
    if m == nil { return nil }
    pkg, loadErr := s.context.ImportDir(directory, build.ImportComment)
    if _, empty := loadErr.(*build.NoGoError); empty && !root { return fmt.Errorf("go_package_empty: %s: %w", imported, loadErr) }
    if _, empty := loadErr.(*build.NoGoError); empty && root { return nil }
    pkg.ImportPath = imported
    r := &record{Package: pkg, Module: m, DepOnly: !root}
    s.records[imported] = r
    if loadErr != nil { r.Error = &loadError{loadErr.Error()}; return nil }
    if len(pkg.SwigFiles) + len(pkg.SwigCXXFiles) > 0 {
        return fmt.Errorf("go_swig_unsupported: %s requires generated import discovery", imported)
    }
    if len(pkg.CgoPkgConfig) > 0 {
        return fmt.Errorf("go_pkg_config_unsupported: %s requires pkg-config; declare explicit targets until system dependency discovery is modeled", imported)
    }
    for _, field := range []struct { patterns []string; files *[]string }{
        {pkg.EmbedPatterns, &r.EmbedFiles}, {pkg.TestEmbedPatterns, &r.TestEmbedFiles}, {pkg.XTestEmbedPatterns, &r.XTestEmbedFiles},
    } {
        *field.files, err = s.embeds(directory, field.patterns)
        if err != nil { return fmt.Errorf("%s: %w", imported, err) }
    }
    if !recursive { return nil }
    s.active[imported] = true
    for _, dependency := range pkg.Imports {
        if err := s.checkInternal(imported, dependency); err != nil { return err }
        if err := s.load(dependency, false, false, true); err != nil { return err }
    }
    delete(s.active, imported)
    if tests {
        for _, dependency := range append(append([]string{}, pkg.TestImports...), pkg.XTestImports...) {
            if dependency == imported { continue }
            if err := s.checkInternal(imported, dependency); err != nil { return err }
            if err := s.load(dependency, false, false, true); err != nil { return err }
        }
    }
    return nil
}

func (s *scanner) checkInternal(imported, dependency string) error {
    parts := strings.Split(dependency, "/")
    for i, part := range parts {
        if part != "internal" || i == 0 { continue }
        parent := strings.Join(parts[:i], "/")
        if imported != parent && !strings.HasPrefix(imported, parent + "/") { return fmt.Errorf("go_internal_import: %s cannot import %s", imported, dependency) }
    }
    return nil
}

// The part of a source file go/build reads. Anything the cut could change, such
// as a syntax error or an embed directive after the imports, keeps the file whole.
func header(content []byte) []byte {
    if len(content) > sourceLimit { return content[:sourceLimit + 1] }
    if bytes.IndexByte(content, 0) >= 0 { return content }
    set := token.NewFileSet()
    file, err := parser.ParseFile(set, "", content, parser.ImportsOnly|parser.ParseComments)
    if err != nil { return content }
    for _, spec := range file.Imports { if imported, err := strconv.Unquote(spec.Path.Value); err != nil || imported == "embed" { return content } }
    end := file.Name.End()
    for _, declaration := range file.Decls { end = declaration.End() }
    offset := set.File(file.Package).Offset(end)
    line := bytes.IndexByte(content[offset:], '\n')
    if line < 0 { return content }
    cut := content[:offset + line + 1]
    if _, err := parser.ParseFile(token.NewFileSet(), "", cut, parser.ImportsOnly|parser.ParseComments); err != nil { return content }
    return cut
}

func relativeReferences(content []byte) references {
    found := references{}
    if !utf8.Valid(content) || !bytes.Contains(content, []byte("../")) { return found }
    text := string(content)
    for i, chunk := range strings.Split(text, `"`) {
        literal := strings.TrimLeft(chunk, "/")
        if i % 2 == 1 && strings.HasPrefix(literal, "../") && !strings.Contains(literal, "\n") { found.Reads = append(found.Reads, literal) }
    }
    for _, line := range strings.Split(text, "\n") {
        line = strings.TrimSpace(strings.TrimPrefix(strings.TrimSpace(line), "//"))
        parts := strings.Split(line, `"`)
        if strings.HasPrefix(line, "#") && strings.Contains(line, "include") && len(parts) > 2 && strings.HasPrefix(parts[1], "../") { found.Includes = append(found.Includes, parts[1]) }
    }
    return found
}

func writeJSON(name string, value any) error {
    data, err := json.Marshal(value)
    if err != nil { return err }
    return os.WriteFile(name, data, 0o644)
}

func readJSON(name string, value any) error {
    data, err := os.ReadFile(name)
    if err != nil { return err }
    return json.Unmarshal(data, value)
}

func extract(cfg config) error {
    headers := map[string][]byte{}
    found := map[string]references{}
    for name, stored := range cfg.Sources {
        content, err := os.ReadFile(stored)
        if err != nil { return err }
        headers[name] = header(content)
        if r := relativeReferences(content); len(r.Reads) + len(r.Includes) > 0 { found[name] = r }
    }
    if err := writeJSON(cfg.Headers, headers); err != nil { return err }
    return writeJSON(cfg.References, found)
}

// Put each header where its source would be in this private directory. A file
// that is already there is the source itself and is never replaced.
func place(source string, content []byte) error {
    if _, err := os.Lstat(source); err == nil { return nil }
    // The private directory copies the modes of the workspace, where the
    // nearest existing directory can be read-only.
    directory := filepath.Dir(source)
    for existing := directory; ; existing = filepath.Dir(existing) {
        info, err := os.Stat(existing)
        if errors.Is(err, fs.ErrNotExist) && existing != filepath.Dir(existing) { continue }
        if err != nil { return err }
        if mode := info.Mode().Perm(); mode & 0o300 != 0o300 { if err := os.Chmod(existing, mode | 0o700); err != nil { return err } }
        break
    }
    if err := os.MkdirAll(directory, 0o755); err != nil { return err }
    file, err := os.OpenFile(source, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0o644)
    if err != nil { return err }
    _, err = file.Write(content)
    return errors.Join(err, file.Close())
}

func restore(cfg config) error {
    for _, name := range cfg.RestoreHeaders {
        headers := map[string][]byte{}
        if err := readJSON(name, &headers); err != nil { return err }
        for source, content := range headers { if err := place(source, content); err != nil { return err } }
    }
    if cfg.References == "" { return nil }
    merged := map[string]references{}
    for _, name := range cfg.MergeReferences { if err := readJSON(name, &merged); err != nil { return err } }
    return writeJSON(cfg.References, merged)
}

func run() error {
    args := os.Args[1:]
    if len(args) > 0 && args[0] == "--" { args = args[1:] }
    if len(args) != 1 { return fmt.Errorf("Go package scan requires one configuration file") }
    file, err := os.Open(args[0]); if err != nil { return err }; defer file.Close()
    var cfg config
    if err := json.NewDecoder(io.LimitReader(file, 16<<20)).Decode(&cfg); err != nil { return err }
    if cfg.Headers != "" { return extract(cfg) }
    if err := restore(cfg); err != nil { return err }
    if len(cfg.Modules) > 10000 { return fmt.Errorf("go_module_budget: too many selected modules") }
    for i := range cfg.Modules {
        cfg.Modules[i].Dir, err = filepath.Abs(cfg.Modules[i].Dir)
        if err != nil { return err }
    }
    s := &scanner{config: cfg, context: build.Default, records: map[string]*record{}, active: map[string]bool{}}
    s.context.GOOS, s.context.GOARCH, s.context.GOROOT = cfg.GOOS, cfg.GOARCH, cfg.GOROOT
    s.context.CgoEnabled, s.context.BuildTags = cfg.Cgo, cfg.Tags
    tags := []string{}
    for _, tag := range s.context.ToolTags {
        if strings.HasPrefix(tag, "goexperiment.") { tags = append(tags, tag) }
    }
    defaults := map[string][]string{
        "386": {"386.sse2"}, "amd64": {"amd64.v1"}, "arm": {"arm.5", "arm.6", "arm.7"},
        "arm64": {"arm64.v8.0"}, "mips": {"mips.hardfloat"}, "mipsle": {"mipsle.hardfloat"},
        "mips64": {"mips64.hardfloat"}, "mips64le": {"mips64le.hardfloat"},
        "ppc64": {"ppc64.power8"}, "ppc64le": {"ppc64le.power8"},
        "riscv64": {"riscv64.rva20u64"}, "wasm": {"wasm.satconv", "wasm.signext"},
    }
    s.context.ToolTags = append(tags, defaults[cfg.GOARCH]...)
    s.context.OpenFile = func(name string) (io.ReadCloser, error) {
        info, err := os.Stat(name); if err != nil { return nil, err }
        s.files++; s.bytes += int(info.Size())
        if info.Size() > sourceLimit { return nil, fmt.Errorf("go_source_budget: %s exceeds 8 MiB", name) }
        if err := s.budget(); err != nil { return nil, err }
        return os.Open(name)
    }
    s.context.ReadDir = func(name string) ([]fs.FileInfo, error) {
        entries, err := os.ReadDir(name); if err != nil { return nil, err }
        s.directories += len(entries)
        if err := s.budget(); err != nil { return nil, err }
        infos := make([]fs.FileInfo, 0, len(entries))
        for _, entry := range entries { info, err := entry.Info(); if err != nil { return nil, err }; infos = append(infos, info) }
        return infos, nil
    }
    var main *module
    for i := range s.Modules { if s.Modules[i].Path == s.Module { main = &s.Modules[i] } }
    if main == nil { return fmt.Errorf("go_module_missing: main module is absent") }
    if cfg.Pattern == "./..." {
        err = filepath.WalkDir(main.Dir, func(name string, entry fs.DirEntry, walkErr error) error {
            if walkErr != nil { return walkErr }
            if !entry.IsDir() { return nil }
            s.directories++; if err := s.budget(); err != nil { return err }
            if name != main.Dir {
                base := entry.Name()
                if base == "vendor" || base == "testdata" || strings.HasPrefix(base, ".") || strings.HasPrefix(base, "_") { return filepath.SkipDir }
                if _, err := os.Stat(filepath.Join(name, "go.mod")); err == nil { return filepath.SkipDir }
            }
            relative, err := filepath.Rel(main.Dir, name); if err != nil { return err }
            imported := main.Path
            if relative != "." { imported += "/" + filepath.ToSlash(relative) }
            return s.load(imported, true, false, false)
        })
    } else {
        suffix := strings.TrimPrefix(cfg.Pattern, "./")
        imported := main.Path
        if suffix != "." { imported += "/" + suffix }
        err = s.load(imported, true, cfg.Tests, true)
    }
    if err != nil { return err }
    names := make([]string, 0, len(s.records))
    for name := range s.records { names = append(names, name) }; sort.Strings(names)
    encoder := json.NewEncoder(os.Stdout)
    encoder.SetIndent("", "\t")
    for _, name := range names { if err := encoder.Encode(s.records[name]); err != nil { return err } }
    return nil
}
func main() { if err := run(); err != nil { fmt.Fprintln(os.Stderr, err); os.Exit(1) } }
'''

def _go_package_vendor(root, package, work):
    manifest = work or root + "/" + _go_native_join(package, "go.mod")
    _go_native_relative(root, manifest, "Go workspace manifest" if work else "Go module manifest")
    state = _go_state_parse(host_file_read(manifest), manifest, mode = "workspace" if work else "module")
    if "go" not in state["_seen"] or _go_language_key(state["go"]) < _go_language_key("1.14"):
        return ""
    vendor = _parent_dir(manifest) + "/vendor"
    if not host_path_exists(vendor) or host_file_exists(vendor):
        return ""
    _go_native_relative(root, vendor + "/modules.txt", "Go vendor manifest")
    content = host_file_read(vendor + "/modules.txt") if host_file_exists(vendor + "/modules.txt") else ""
    first = content[:512].split("\n", 1)[0]
    workspace_vendor = first.startswith("## ") and "workspace" in [part.strip() for part in first[3:].split(";")]
    if workspace_vendor != bool(work):
        return ""
    return _go_native_relative(root, vendor, "Go vendor directory")

def _go_graph_workspace_seed(ctx):
    package = ctx["label"]["package"]
    if [part for part in package.split("/") if part.startswith("_") or part.startswith(".")]:
        return {"targets": [], "roots": [], "attrs": {"_default_test_roots": []}}
    root = workspace_root()
    attrs = dict(ctx.get("attrs") or {})
    go = attrs.get("go") or host_which("go")
    settings_path = _go_configuration_values(go, ["GOENV"]).get("GOENV") or "off"
    settings = _go_configuration_settings(settings_path) if settings_path != "off" else {}
    supported = {"GOAMD64": "v1", "GO386": "sse2", "GOARM": "7", "GOARM64": "v8.0", "GOMIPS": "hardfloat", "GOMIPS64": "hardfloat", "GOPPC64": "power8", "GORISCV64": "rva20u64", "GOWASM": "", "GOEXPERIMENT": "", "GOFLAGS": "", "GODEBUG": "", "GOFIPS140": "off"}
    for key, default in supported.items():
        configured = host_env(key) or settings.get(key, "")
        if key == "GOFLAGS" and configured.strip() == "-mod=readonly":
            continue
        if configured.strip() and configured != default:
            _diagnostic_fail("go_setting_unsupported", key, "Go graph loading does not support " + key + " overrides", "Unset this setting for native discovery. Use go_workspace tags/goos/goarch/cgo for supported selection, or declare explicit Go targets for other compiler settings.")
    if not host_env("GOWORK"):
        directory = (root + "/" + package).rstrip("/")
        for _ in range(len(directory.split("/"))):
            candidate = directory + "/go.work"
            if host_file_exists(candidate):
                host_file_sha256(candidate)
                break
            directory = _parent_dir(directory)
    host = _go_configuration_values(go, ["CGO_ENABLED", "GOWORK", "GOOS", "GOARCH"], cwd = root + "/" + package)
    work = host.get("GOWORK") or ""
    work = "" if work == "off" else work
    flags = (host_env("GOFLAGS") or settings.get("GOFLAGS", "")).strip()
    vendor = "" if flags == "-mod=readonly" else _go_package_vendor(root, package, work)
    attrs["workspace_file"] = _go_native_from_package(package, _go_native_relative(root, work, "Go workspace file")) if work else ""
    if work:
        state = _go_state_parse(host_file_read(work), work, mode = "workspace")
        state["root"] = _parent_dir(_go_native_relative(root, work, "Go workspace file"))
        state = _go_graph_local_state(state, root)
        members = [_go_resolution_local(state["root"], member) for member in state["uses"]]
        if _go_resolution_local("", package or ".") not in members:
            return {"targets": [], "roots": [], "attrs": {"_default_test_roots": []}}
    seed_ctx = dict(ctx)
    seed_ctx["attrs"] = attrs
    result = _go_graph_seed(seed_ctx, {"cgo": attrs.get("cgo", host.get("CGO_ENABLED") == "1"), "goos": attrs.get("goos") or host["GOOS"], "goarch": attrs.get("goarch") or host["GOARCH"], "tags": attrs.get("tags") or [], "vendor": vendor})
    result["attrs"] = {"_default_test_roots": [ctx["label"]["name"] + "-ready"]}
    return result

def _go_package_validate_vendor(args):
    manifest = args["packages"].get("vendor_manifest")
    if not manifest:
        _diagnostic_fail("go_vendor_inconsistent", None, "Go vendor/modules.txt is missing", "Regenerate the vendor directory with the matching Go vendor command.")
    entries = _go_vendor_modules(host_file_read(workspace_root() + "/" + manifest), include_empty = True)
    requirements = {}
    for state in args["roots"]:
        for entry in state["requires"]:
            requirements.setdefault(entry["path"], []).append(entry["version"])
    policies = _go_resolution_policies(args["roots"], args["workspace"], {state["module"]: state for state in args["roots"]})
    explicit = {}
    for entry in entries:
        path = entry["path"]
        if entry["explicit"]:
            if entry["version"] not in requirements.get(path, []):
                _diagnostic_fail("go_vendor_inconsistent", None, "Go vendor explicit requirement disagrees with module manifests: " + path, "Regenerate vendor after updating module requirements.")
            explicit[path + "@" + entry["version"]] = True
        if not entry["version"]:
            continue
        source = _go_resolution_source(path, entry["version"], policies, {}, args["workspace"])
        replacement_path = entry["replacement_path"]
        if source["local"]:
            directory = _parent_dir((args["workspace"] or {}).get("_path") or args["roots"][0]["_path"])
            matches = replacement_path and not entry["replacement_version"] and _go_resolution_local(directory, replacement_path) == source["local"]
        elif source["path"] != path or source["version"] != entry["version"]:
            matches = replacement_path == source["path"] and entry["replacement_version"] == source["version"]
        else:
            matches = not replacement_path
        if not matches:
            _diagnostic_fail("go_vendor_inconsistent", None, "Go vendored replacement disagrees with module manifests: " + path, "Regenerate vendor after updating replacements.")
    for path, versions in requirements.items():
        for version in versions:
            if path + "@" + version not in explicit:
                _diagnostic_fail("go_vendor_inconsistent", None, "Go requirement is not marked explicit in vendor/modules.txt: " + path + "@" + version, "Regenerate vendor with the matching Go vendor command.")

def _go_package_state(args, resolved):
    mains = {state["module"]: state for state in args["roots"]}
    for state in args["roots"] + ([args["workspace"]] if args["workspace"] else []):
        for line in state["text"].split("\n"):
            tokens, _ = _go_state_tokens(line, state["_path"])
            if tokens and tokens[0][0] == "ignore":
                _diagnostic_fail("go_ignore_unsupported", None, "Go ignore directives are not supported by owned package discovery", "Remove the ignore directive or declare explicit Go targets for the intended package set.")
            if tokens and tokens[0][0] == "godebug":
                _diagnostic_fail("go_setting_unsupported", None, "Go godebug directives are not supported by owned package discovery", "Remove the godebug directive or declare explicit Go targets for these runtime and embed settings.")
    vendor = args["packages"].get("vendor") or ""
    if vendor:
        _go_package_validate_vendor(args)
        sources = {path: {"path": path, "version": "", "local": state["root"] or "."} for path, state in mains.items()}
        for entry in args["packages"]["vendor_modules"]:
            sources[entry["path"]] = {"path": entry["path"], "version": entry["version"], "local": vendor + "/" + entry["path"], "vendored": True, "replacement_path": entry["replacement_path"], "replacement_version": entry["replacement_version"]}
    else:
        policies = _go_resolution_policies(args["roots"], args["workspace"], mains)
        sources = {path: _go_resolution_source(path, version, policies, mains, args["workspace"]) for path, version in resolved["selected"].items()}
    module_names = {}
    name_counts = {}
    for path, source in sources.items():
        if source["version"]:
            name = "go_module_" + source["path"].replace("/", "_") + "-" + source["version"]
            module_names[path] = name
            name_counts[name] = name_counts.get(name, 0) + 1
    metadata = {}
    for key, state in args["summaries"].items():
        if key.startswith("local:"):
            continue
        path, version = key.rsplit("@", 1)
        metadata["cache/download/" + _go_escape_module(path) + "/@v/" + _go_escape_module(version) + ".mod"] = state["text"]
    for line in args["checksums"]:
        path, version, checksum = _go_state_sum_record(line, "Go checksum")
        if not version.endswith("/go.mod") and checksum.startswith("h1:"):
            metadata["cache/download/" + _go_escape_module(path) + "/@v/" + _go_escape_module(version) + ".ziphash"] = checksum
    package = args["package"]
    root_state = [state for state in args["roots"] if state["root"] in [package, package or "."]]
    if len(root_state) != 1:
        fail("Go workspace seed must belong to exactly one workspace module")
    return {
        "package": package,
        "module": root_state[0]["module"],
        "workspace_modules": sorted(mains),
        "work": (args["workspace"] or {}).get("_path", ""),
        "metadata": metadata,
        "pruned_roots": {entry["path"]: True for entry in root_state[0]["requires"]} if not vendor and not args["workspace"] and _go_prunes_graph(root_state[0]) else None,
        "vendor": vendor,
        "vendor_manifest": args["packages"].get("vendor_manifest") or "",
        "selected": resolved["selected"],
        "sources": sources,
        "module_names": {path: name if name_counts[name] == 1 else "go-module-" + content_digest(_json_encode([path, sources[path]["path"], sources[path]["version"]]), "sha256") for path, name in module_names.items()},
        "graph_files": sorted(_unique([_go_native_join(state["root"], "go.mod") for state in args["roots"]] + [_go_native_join(key[6:], "go.mod") for key in args["summaries"] if key.startswith("local:")] + ([args["packages"]["vendor_manifest"]] if args["packages"].get("vendor_manifest") else []))),
        "go": args["go"],
        "toolchain": args["toolchain"],
        "download_policy": args["download_policy"],
        "sum_files": [_go_native_join(state["root"], "go.sum") for state in args["roots"]] + ([(args["workspace"] or {})["_path"] + ".sum"] if args["workspace"] else []),
        "resolution": _json_encode(resolved),
        "result": args["result"],
        "inventory": args["packages"]["inventory"],
        "unscanned": args["packages"].get("unscanned") or [],
        "links": args["packages"].get("links") or {},
        "runtime_reads": {},
        "cgo_includes": {},
        "cgo": args["packages"]["cgo"],
        "goos": args["packages"].get("goos") or args["toolchain"]["host_os"],
        "goarch": args["packages"].get("goarch") or args["toolchain"]["host_arch"],
        "tags": args["packages"].get("tags") or [],
    }

# At most this many scans run per module. Struo compares every action of a
# target with the earlier ones, so one scan per directory would make a build of
# a module with thousands of directories slow even when nothing changed.
_GO_SCAN_GROUPS = 64

# Go files that are symbolic links, with the workspace file each resolves to,
# and Go paths that hold no file the scan can read.
def _go_package_links(root, inventory):
    links = {}
    unscanned = []
    base = ""
    for path in inventory:
        if not path.endswith(".go"):
            continue
        if not host_file_exists(root + "/" + path):
            unscanned.append(path)
        elif host_symlink_target(root + "/" + path):
            base = base or host_path_canonicalize(root)
            resolved = host_path_canonicalize(root + "/" + path)
            if resolved.startswith(base + "/"):
                links[path] = resolved[len(base) + 1:]
            else:
                unscanned.append(path)
    return {"links": links, "unscanned": unscanned}

def _go_package_scan_groups(paths):
    directories = {}
    for path in paths:
        directories.setdefault(_parent_dir(path), []).append(path)
    if len(directories) <= _GO_SCAN_GROUPS:
        return {content_sha256(directory)[:16]: files for directory, files in directories.items()}
    groups = {}
    for directory, files in directories.items():
        group = int(content_sha256(directory)[:4], 16) % _GO_SCAN_GROUPS
        groups.setdefault("group-" + str(group), []).extend(files)
    return groups

# Go files whose import headers stand in for them when packages are loaded.
def _go_package_scanned(state):
    unscanned = {path: True for path in state.get("unscanned") or []}
    return [path for path in state["inventory"] if path.endswith(".go") and path not in unscanned]

def _go_package_unscanned(state):
    scanned = {path: True for path in _go_package_scanned(state)}
    return [path for path in state["inventory"] if path not in scanned]

# The `./...` probe extracts import headers. Every other probe depends on it.
def _go_package_probe(name, state, pattern, modules, tests = False):
    sources = state["inventory"] if pattern == "./..." else _go_package_unscanned(state)
    return {
        "name": name,
        "kind": "go_package_probe",
        "srcs": [_go_native_from_package(state["package"], path) for path in sources if path != state["vendor"]],
        "deps": ["./" + module for module in modules] + ([] if pattern == "./..." else ["./" + state["result"] + "-packages"]),
        "attrs": {"state": _json_encode(state), "pattern": pattern, "tests": tests, "go": state["go"], "cgo": state["cgo"], "_go_toolchain": state["toolchain"], "_affected_srcs": [_go_native_from_package(state["package"], path) for path in _unique(state["graph_files"] + state["sum_files"] + ([state["work"]] if state["work"] else []))]},
    }

def _go_package_seed(args, resolved):
    state = _go_package_state(args, resolved)
    name = args["result"] + "-packages"
    targets = [_go_package_probe(name, state, "./...", [])]
    for path, source in state["sources"].items():
        if not source["version"]:
            continue
        module_name = _go_package_module_name(state, path)
        if source.get("vendored"):
            files = [file for file in state["inventory"] if file.startswith(source["local"] + "/")]
            targets.append({"name": module_name, "kind": "go_module", "srcs": [_go_native_from_package(state["package"], file) for file in files], "attrs": {
                "module_path": path, "version": source["version"], "_go_locked": True,
                "source_root": _go_native_from_package(state["package"], source["local"]), "_go_source_files": files,
            }})
            continue
        cached = _go_escape_module(source["path"]) + "@" + _go_escape_module(source["version"])
        targets.append({"name": module_name, "kind": "go_module", "attrs": {
            "module_path": path, "version": state["selected"][path],
            "replacement_path": source["path"] if source["path"] != path else "",
            "replacement_version": source["version"] if source["path"] != path or source["version"] != state["selected"][path] else "",
            "_go_locked": True, "_go_sum_files": state["sum_files"], "_go_cache_module": cached,
            "_go_toolchain": state["toolchain"], "_go_download_policy": state["download_policy"],
            "source_root": ".struo/out/" + _go_native_join(state["package"], state["result"][:-6]) + "/gomodcache/" + cached, "go": state["go"],
        }})
    return {
        "targets": targets,
        "deferred": [defer_graph(
            key = name,
            after = ["./" + name],
            implementation = "go_discover_packages",
            promises = _go_graph_promises(args),
            selectors = {prefix: "./" + args["result"] for prefix in ["go_", "go-module-"]},
            args = state,
            read = {"./" + name: ["packages.json", "references.json"]},
        )],
    }

def _go_package_cache(ctx, state):
    if state.get("vendor"):
        return "", []
    cache = declare_output("gomodcache")
    inputs = []
    for path, text in state["metadata"].items():
        destination = cache + "/" + path
        write_path(destination, text)
        inputs.append(destination)
    for module in ctx["deps"]:
        if module.get("go_module"):
            source = state["sources"][module["module_path"]]
            if source["version"]:
                destination = cache + "/" + _go_escape_module(source["path"]) + "@" + _go_escape_module(source["version"])
                copy_path(module["sources"][0], destination)
                inputs.append(destination)
                manifest = "cache/download/" + _go_escape_module(source["path"]) + "/@v/" + _go_escape_module(source["version"]) + ".mod"
                if manifest not in state["metadata"]:
                    destination = cache + "/" + manifest
                    copy_path(module["manifest"], destination)
                    inputs.append(destination)
    return cache, inputs

def _go_package_probe_impl(ctx):
    if ctx["attr"].get("all_tags"):
        return _go_update_probe_impl(ctx)
    state = json_decode(ctx["attr"]["state"])
    cache, metadata = _go_package_cache(ctx, state)
    out = declare_output("packages.json")
    scratch = ctx["scratch_dir"] + "/packages"
    module = {"module_cache": cache, "workspace_file": state["work"], "inputs": metadata, "root": state["package"], "manifest": _go_native_join(state["package"], "go.mod"), "vendor_manifest": state["vendor_manifest"], "sum_files": state["sum_files"]}
    env = _go_action_env(ctx, module, scratch)
    go = _go_toolchain(ctx)
    modules = []
    for path, source in state["sources"].items():
        directory = source["local"] or cache + "/" + _go_escape_module(source["path"]) + "@" + _go_escape_module(source["version"])
        modules.append({"Path": path, "Version": state["selected"].get(path) or "", "Dir": directory or ".", "Main": path == state["module"]})
    program = scratch + "/main.go"
    config = scratch + "/config.json"
    write_path(program, _GO_PACKAGE_SCAN)
    inherited = [dep["go_headers"] for dep in ctx["deps"] if "go_headers" in dep]
    references = "" if inherited else declare_output("references.json")
    extracted = []
    if not inherited:
        links = state.get("links") or {}
        groups = _go_package_scan_groups(_go_package_scanned(state))
        for group in sorted(groups):
            prefix = "sources/" + group
            extracted.append({
                "sources": {path: links.get(path, path) for path in groups[group]},
                "config": scratch + "/" + prefix + ".json",
                "headers": declare_output(prefix + "/headers.json"),
                "references": declare_output(prefix + "/references.json"),
            })
    headers = inherited[0] if inherited else [entry["headers"] for entry in extracted]
    merged = [entry["references"] for entry in extracted]
    write_path(config, _json_encode({"RestoreHeaders": headers, "References": references, "MergeReferences": merged, "Modules": modules, "Module": state["module"], "Pattern": ctx["attr"]["pattern"], "Tests": ctx["attr"]["tests"], "Cgo": state["cgo"], "GOOS": state.get("goos") or _go_host_os(), "GOARCH": state.get("goarch") or _go_host_arch(), "Tags": state["tags"], "GOROOT": go["goroot"]}))
    env.update({"GO111MODULE": "off", "GOWORK": "off", "GOFLAGS": "", "CGO_ENABLED": "0", "GOOS": _go_host_os(), "GOARCH": _go_host_arch()})
    # The scanner depends on the toolchain alone, so it is compiled by its own
    # action and stays cached across source edits. Compiling it inside the
    # probe would rebuild the standard library on every edit, because the
    # probe's private workspace view starts with an empty Go build cache.
    # An empty build ID keeps the binary identical across probes: the default
    # one records the directory the scanner source was compiled from.
    scanner = declare_output("scan.exe" if host_os() == "windows" else "scan")
    run_action(
        argv = [go["go"], "build", "-trimpath", "-buildvcs=false", "-ldflags=-buildid=", "-o", scanner, program],
        cwd = ".",
        env = env,
        inputs = [program],
        outputs = [scanner],
        create_dirs = [_GO_SHARED_BUILD_CACHE, scratch + "/tmp", scratch + "/home"],
        resources = {"memory_bytes": 250 * 1024 * 1024},
        toolchain_identity = go["identity"],
    )
    for entry in extracted:
        write_path(entry["config"], _json_encode({"Sources": entry["sources"], "Headers": entry["headers"], "References": entry["references"]}))

    # Nothing may come between the scans: consecutive independent actions run
    # at the same time.
    for entry in extracted:
        run_action(
            argv = [execution_path(scanner), "--", entry["config"]],
            cwd = ".",
            inputs = _unique(entry["sources"].values()) + [scanner, entry["config"]],
            outputs = [entry["headers"], entry["references"]],
            sandbox = "copied-inputs",
            depends_on_prior_actions = False,
        )

    # Loading sees import headers in place of Go sources, so an edit below the
    # imports of a file leaves this action cached.
    run_action(
        argv = [execution_path(scanner), "--", config],
        cwd = ".",
        env = env,
        inputs = _unique(_go_package_unscanned(state) + headers + merged + metadata + [scanner, config]),
        outputs = [out] + ([references] if references else []),
        stdout = out,
        sandbox = "copied-inputs",
        depends_on_prior_actions = False,
        create_dirs = ([cache] if cache else []) + [_GO_SHARED_BUILD_CACHE, scratch + "/tmp", scratch + "/home"],
        resources = {"memory_bytes": 250 * 1024 * 1024},
        toolchain_identity = go["identity"],
    )
    return {"go_metadata": True, "go_headers": headers}

def _go_package_references(ctx, state):
    for outputs in ctx["inputs"].values():
        for tree in outputs:
            for path, found in json_decode(tree["files"].get("references.json") or "{}").items():
                directory = _parent_dir(path) or "."
                reads = _go_native_relative_reads(found["Reads"] or [], directory)
                if reads:
                    state["runtime_reads"][path] = reads
                includes = _go_native_cgo_includes(found["Includes"] or [], directory)
                if includes:
                    state["cgo_includes"][path] = includes

def _go_package_records(ctx):
    records = []
    for outputs in ctx["inputs"].values():
        for tree in outputs:
            if "packages.json" in tree["files"]:
                records.extend(_go_native_objects(tree["files"]["packages.json"]))
    return records

def _go_package_relative(state, entry):
    imported = entry["ImportPath"].split(" ")[0]
    return imported[len(state["module"]) + 1:] if imported != state["module"] else "."

def _go_package_names(state, listed):
    names = {}
    used = {"go_dependencies": True}
    for entry in sorted(listed, key = lambda entry: entry["ImportPath"]):
        relative = _go_package_relative(state, entry)
        base = "go_" + _go_native_base_name(state["module"], relative).replace(":", "_").replace("\\", "_")
        name = base
        for suffix in range(2, len(listed) + 3):
            if name not in used and name + "_test" not in used:
                break
            name = base + "_" + str(suffix)
        used[name] = True
        used[name + "_test"] = True
        names[entry["ImportPath"]] = name
    return names

def go_discover_packages(ctx):
    state = dict(ctx["args"], runtime_reads = {}, cgo_includes = {})
    _go_package_references(ctx, state)
    records = _go_package_records(ctx)
    errors = _go_native_load_errors(records)
    if errors:
        _diagnostic_fail("go_package_load_failed", None, "Go source package loading failed: " + "; ".join(errors[:10]), "Repair the package sources or build settings, then retry.")
    listed = [entry for entry in records if (entry.get("Module") or {}).get("Path") == state["module"] and not entry.get("DepOnly")]
    names = _go_package_names(state, listed)
    state["names"] = names
    targets = []
    deferred = []
    builds = []
    tests = []
    test_metadata = []
    for entry in listed:
        name = names[entry["ImportPath"]]
        relative = _go_package_relative(state, entry)
        # Deferred declarations need package identity and relative file lists, not Go's host paths.
        fields = _GO_LIST_FILE_FIELDS + ["ImportPath", "Name", "Imports", "TestImports", "XTestImports", "TestGoFiles", "XTestGoFiles", "EmbedFiles", "TestEmbedFiles", "XTestEmbedFiles"]
        entry = {field: entry[field] for field in fields if field in entry}
        for test in [False, True]:
            if test and not (entry.get("TestGoFiles") or entry.get("XTestGoFiles")):
                continue
            if not test and not _go_native_files(entry, _GO_LIST_FILE_FIELDS):
                continue
            own = dict(state)
            own.update({"name": name + "_test" if test else name, "entry": entry, "relative": relative, "test": test, "modules": [], "round": 0})
            if test:
                tests.append(own["name"])
                test_metadata.append(_go_package_internal_name(own, "ready"))
            else:
                builds.append(own["name"])
            result = _go_package_round(own, [entry], initial = True)
            targets.extend(result["targets"])
            deferred.extend(result.get("deferred", []))
    targets.append({"name": state["result"], "kind": "go_resolved_graph", "deps": ["./" + name for name in builds + test_metadata], "attrs": {"resolution": state["resolution"], "_default_test_roots": tests}})
    return {"targets": targets, "deferred": deferred}

def _go_package_module_name(state, path):
    return state["module_names"][path]

def _go_package_internal_name(state, suffix):
    return "go-package-" + content_sha256(_json_encode([state["result"], state["name"]])) + "-" + suffix

def _go_package_round(state, records, initial = False):
    needed = {path: True for path in state["modules"]}
    imports = []
    for entry in records:
        imports.extend(entry.get("Imports") or [])
        if initial and state["test"]:
            imports.extend((entry.get("TestImports") or []) + (entry.get("XTestImports") or []))
    for imported in imports:
        for path, source in state["sources"].items():
            if (imported == path or imported.startswith(path + "/")) and source["version"]:
                roots = state.get("pruned_roots")
                if roots != None and path not in roots:
                    hash = "cache/download/" + _go_escape_module(source["path"]) + "/@v/" + _go_escape_module(source["version"]) + ".ziphash"
                    if hash not in state["metadata"]:
                        continue
                needed[path] = True
    next_state = dict(state)
    next_state["modules"] = sorted(needed.keys())
    # A vendored probe already sees all vendor files. Newly discovered module
    # edges change the consumer graph but do not add inputs to another probe.
    if not initial and (state["vendor"] or len(needed) == len(state["modules"])):
        errors = _go_native_load_errors(records)
        if errors:
            _diagnostic_fail("go_package_load_failed", None, "Offline fixed-selection Go package loading failed: " + "; ".join(errors[:10]), "Fix the native module files or package sources, then retry.")
        for entry in records:
            module = entry.get("Module") or {}
            if module.get("Path") in state["selected"] and (module.get("Version") or "") != state["selected"][module["Path"]]:
                fail("Go package evaluation disagrees with settled selection for " + module["Path"])
        targets = _go_package_lower(next_state, records)
        if state["test"]:
            targets.append({"name": _go_package_internal_name(state, "ready"), "kind": "go_resolved_graph", "attrs": {"resolution": state["resolution"]}})
        return {"targets": targets}
    next_state["round"] += 1
    name = _go_package_internal_name(state, "imports-" + str(next_state["round"]))
    module_names = [_go_package_module_name(state, path) for path in next_state["modules"]]
    probe = _go_package_probe(name, state, "." if state["relative"] == "." else "./" + state["relative"], module_names, state["test"])
    promises = {state["name"]: "go_test" if state["test"] else ("go_binary" if state["entry"].get("Name") == "main" else "go_library")}
    if state["test"]:
        promises[_go_package_internal_name(state, "ready")] = "go_resolved_graph"
    return {
        "targets": [probe],
        "deferred": [defer_graph(key = name, after = ["./" + name], implementation = "go_resolve_packages", promises = promises, args = next_state, read = {"./" + name: ["packages.json"]})],
    }

def go_resolve_packages(ctx):
    return _go_package_round(ctx["args"], _go_package_records(ctx))

def _go_package_dependencies_impl(ctx):
    state = json_decode(ctx["attr"]["state"])
    cache, metadata = _go_package_cache(ctx, state)
    manifests = state["graph_files"] + state["sum_files"] + ([state["work"]] if state["work"] else [])
    manifests = [path for path in manifests if path in state["inventory"]]
    return {"go_dependency_set": True, "module_root": state["package"], "manifest": _go_native_join(state["package"], "go.mod"), "sum_files": state["sum_files"], "workspace_file": state["work"], "module_cache": cache, "vendor_dir": state["vendor"], "vendor_manifest": state["vendor_manifest"], "transitive_sources": manifests + metadata + ctx["attr"]["local_sources"]}

def _go_package_headers(state, entry, directory):
    native_dir = entry.get("Dir") or ""
    if not native_dir:
        return []
    root = native_dir[:-len(directory)].rstrip("/") if directory and directory != "." else native_dir
    out = []
    for source in entry.get("CgoFiles") or []:
        out.extend(state["cgo_includes"].get(_go_native_join(directory, source), []))
    for include in _go_native_include_dirs(entry):
        if include != native_dir and include.startswith(root + "/"):
            path = _go_resolution_local("", include[len(root) + 1:]).rstrip("/") + "/"
            out.extend(glob([_go_native_from_package(state["package"], path) + "/**/*"]))
    return _unique(out)

def _go_dependency_inventories(state, records):
    ctx = {"label": {"id": (state["package"] + "/" if state["package"] else "") + state["result"]}}
    packages = {}
    for record in records:
        path = (record.get("Module") or {}).get("Path") or ""
        if not path or path in state.get("workspace_modules", [state["module"]]):
            continue
        source = state["sources"].get(path)
        if source == None:
            # An unmapped module must not turn into complete coverage.
            packages[path] = _dependency_inventory_record(ctx, "go.v1", "go", path)
            continue
        name = path if source["local"] else source["path"]
        version = source["version"]
        if source.get("vendored") and source.get("replacement_path"):
            version = source["replacement_version"]
            if version:
                name = source["replacement_path"]
        if source["local"]:
            origin = ("vendor:" if source.get("vendored") else "path:") + source["local"]
            public = False
        else:
            checksum_path = "cache/download/" + _go_escape_module(name) + "/@v/" + _go_escape_module(version) + ".ziphash"
            checksum = state["metadata"].get(checksum_path) or ""
            origin = "module:" + name + "\n" + checksum if checksum else ""
            policy = state["download_policy"]
            public = bool(checksum) and name == path and not any([_go_metadata_private(name, policy.get(key, "")) for key in ["GOPRIVATE", "GONOPROXY", "GONOSUMDB", "GOINSECURE"]]) and (policy.get("GOPROXY") or "https://proxy.golang.org,direct") in ["https://proxy.golang.org", "https://proxy.golang.org,direct"]
        packages[path] = _dependency_inventory_record(ctx, "go.v1", "go", name, version, source = origin,
            osv_ecosystem = "Go" if public else "")
    return [_dependency_inventory_record(ctx, "go.v1")] + [packages[path] for path in sorted(packages)]

def _go_package_lower(state, records):
    entry = state["entry"]
    relative = state["relative"]
    name = state["name"]
    tests = state["test"]
    fields = ["TestGoFiles", "XTestGoFiles"] if tests else _GO_LIST_FILE_FIELDS
    embeds = (entry.get("TestEmbedFiles") or []) + (entry.get("XTestEmbedFiles") or []) if tests else entry.get("EmbedFiles") or []
    files = [_go_native_join(relative, path) for path in _go_native_files(entry, fields) + embeds]
    directory = state["package"] if relative == "." else _go_native_join(state["package"], relative)
    own_record = [record for record in records if record["ImportPath"] == entry["ImportPath"]]
    native_root = ""
    if own_record:
        files.extend([_go_native_from_package(state["package"], path) for path in _go_package_headers(state, own_record[0], directory)])
        native_dir = own_record[0].get("Dir") or ""
        native_root = native_dir[:-len(directory)].rstrip("/") if directory and directory != "." else native_dir
    local = []
    for record in records:
        module = record.get("Module") or {}
        path = module.get("Path") or ""
        source = state["sources"].get(path)
        imported = record["ImportPath"].split(" ")[0]
        hidden_local = path == state["module"] and imported not in state["names"] and (not own_record or record.get("Dir") != own_record[0].get("Dir"))
        if source and source["local"] and (path != state["module"] or hidden_local):
            suffix = record["ImportPath"].split(" ")[0][len(path):].lstrip("/")
            local_dir = _go_native_join(source["local"], suffix) if suffix else source["local"]
            local.extend([_go_native_join(local_dir, path) for path in _go_native_files(record, _GO_LIST_FILE_FIELDS + ["EmbedFiles"])])
            local.extend(_go_package_headers(state, record, local_dir))
            if not source.get("vendored"):
                local.append(_go_native_join(source["local"], "go.mod"))
        elif state["vendor"] and not path and native_root:
            native_dir = record.get("Dir") or ""
            if native_dir.startswith(native_root + "/" + state["vendor"] + "/"):
                local_dir = _go_resolution_local("", native_dir[len(native_root) + 1:])
                local.extend([_go_native_join(local_dir, path) for path in _go_native_files(record, _GO_LIST_FILE_FIELDS + ["EmbedFiles"])])
                local.extend(_go_package_headers(state, record, local_dir))
    dependencies = _go_package_internal_name(state, "dependencies")
    common = {"package": "." if relative == "." else "./" + relative, "importpath": entry["ImportPath"], "mod_mode": "vendor" if state["vendor"] else "readonly", "cgo": state["cgo"], "go": state["go"], "goos": state["goos"], "goarch": state["goarch"], "tags": state["tags"]}
    common["_go_toolchain"] = state["toolchain"]
    if embeds:
        common["embedsrcs"] = [_go_native_join(relative, path) for path in embeds]
    deps = ["./" + dependencies]
    for record in records:
        if own_record and record.get("Dir") == own_record[0].get("Dir"):
            continue
        imported = record["ImportPath"].split(" ")[0]
        imported_name = state["names"].get(imported)
        if imported_name and imported_name != state["names"][entry["ImportPath"]]:
            deps.append("./" + imported_name)
    target = {"name": name, "kind": "go_test" if tests else ("go_binary" if entry.get("Name") == "main" else "go_library"), "srcs": files, "deps": _unique(deps), "attrs": common}
    if tests:
        directory = state["package"] if relative == "." else _go_native_join(state["package"], relative)
        prefix = directory.rstrip("/") + "/" if directory else ""
        testdata = [_go_native_from_package(state["package"], path) for path in state["inventory"] if path.startswith(prefix + "testdata/")]
        inside = "" if relative == "." else relative + "/"
        excluded = [inside + "**/*.go", inside + "**/.*", inside + "**/.*/**"]
        package_dirs = [_go_package_relative(state, {"ImportPath": imported}) for imported in state["names"]]
        for child in package_dirs + list(_go_native_nested_roots(state["package"]).keys()):
            if child != relative and child.startswith(inside):
                excluded.append(child + "/**")
        if relative == ".":
            excluded.append("vendor/**")
        common["data"] = [_go_native_from_package(state["package"], path) for path in glob([inside + "**/*"], exclude = excluded)] + testdata
        for source in _go_native_files(entry, ["TestGoFiles", "XTestGoFiles"]):
            common["data"].extend([_go_native_from_package(state["package"], path) for path in state["runtime_reads"].get(_go_native_join(directory, source), [])])
        common["_affected_mentions"] = [_go_native_join(relative, "*.go")]
        target["srcs"].extend(testdata)
        if _go_native_files(entry, _GO_LIST_FILE_FIELDS):
            target["dependencies"] = {"target_under_test": ["./" + state["names"][entry["ImportPath"]]]}
    return [{"name": dependencies, "kind": "go_package_dependencies", "srcs": [_go_native_from_package(state["package"], path) for path in _unique(local + state["graph_files"])], "deps": ["./" + _go_package_module_name(state, path) for path in state["modules"]], "attrs": {"state": _json_encode(state), "local_sources": sorted(_unique(local)), "_dependency_inventories": _go_dependency_inventories(state, records)}}, target]

go_package_probe = target_kind(
    docs = "Resolver-owned offline package evaluation against a settled Go module selection.",
    attrs = [attr("state", "string", required = True), attr("pattern", "string", required = True), attr("tests", "bool", default = "false"), attr("all_tags", "bool", default = "false", docs = "Resolver-owned import inventory mode for update proposals. Scans main roots and explicitly requested package directories under native AnyTags rules, without native version selection."), attr("go", "string"), attr("cgo", "bool", default = "false"), attr("_go_toolchain", "map<string,string>", default = "{}"), attr("_affected_srcs", "list<string>", default = "[]", docs = "Resolver-owned manifest inputs for conservative graph-wide test selection. Generated package targets own precise source, embed and runtime-data selection.")],
    deps = [dep("deps", ["go_module", "go_metadata"])],
    providers = ["go_metadata", "go_headers"],
    verbs = [verb("build", ["default"])],
    tools = [_GO_TOOL],
    examples = _GO_GRAPH_EXAMPLES,
    impl = _go_package_probe_impl,
)

go_package_dependencies = target_kind(
    docs = "Resolver-owned consumer-scoped native-layout module cache, assembled from authenticated graph outputs.",
    attrs = _DEPENDENCY_INVENTORY_ATTRS + [attr("state", "string", required = True), attr("local_sources", "list<string>", default = "[]")],
    deps = [dep("deps", ["go_module"])],
    providers = ["go_dependency_set"],
    verbs = [verb("build", ["default"])],
    examples = _GO_GRAPH_EXAMPLES,
    impl = _go_package_dependencies_impl,
)
