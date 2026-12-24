def _llvm_ir_attr(ctx, key, default):
    return _configured_attr(ctx, key, default)

def _llvm_ir_safe_name(value):
    out = ""
    for i in range(len(value)):
        ch = value[i]
        if (ch >= "a" and ch <= "z") or (ch >= "A" and ch <= "Z") or (ch >= "0" and ch <= "9") or ch in ("_", "-", "."):
            out = out + ch
        else:
            out = out + "_"
    return out or "unit"

def _llvm_ir_opt_flag(opt_level):
    value = (opt_level or "3").strip()
    if value.startswith("-O"):
        return value
    if value in ("0", "1", "2", "3", "s", "z", "fast", "g"):
        return "-O" + value
    fail("unsupported LLVM optimization level `" + value + "`; expected one of 0, 1, 2, 3, s, z, fast, g")

def _llvm_ir_resolve_bin(explicit, llvm_bin_dir, names):
    if explicit:
        return explicit
    if llvm_bin_dir:
        base = llvm_bin_dir.rstrip("/")
        for name in names:
            candidate = base + "/" + name
            if host_file_exists(candidate):
                return candidate
    for name in names:
        found = host_which_optional(name)
        if found:
            return found
    return host_which(names[0])

def _llvm_ir_toolchain(ctx, needs_cxx = False, needs_lld = True, needs_python = True, needs_ar = False):
    llvm_bin_dir = _llvm_ir_attr(ctx, "llvm_bin_dir", "")
    clang = _llvm_ir_resolve_bin(_llvm_ir_attr(ctx, "clang", ""), llvm_bin_dir, ["clang"])
    clang_version = host_command([clang, "--version"]).strip()
    identity = "struo.llvm_ir.v1\x00host\x00" + host_os() + "\x00" + host_arch()
    identity = identity + "\x00clang\x00" + clang + "\x00" + clang_version

    clangxx = ""
    if needs_cxx:
        clangxx = _llvm_ir_resolve_bin(_llvm_ir_attr(ctx, "clangxx", ""), llvm_bin_dir, ["clang++"])
        clangxx_version = host_command([clangxx, "--version"]).strip()
        identity = identity + "\x00clangxx\x00" + clangxx + "\x00" + clangxx_version

    lld = ""
    if needs_lld:
        lld_names = ["ld64.lld", "ld.lld"] if host_os() == "macos" else ["ld.lld", "lld"]
        lld = _llvm_ir_resolve_bin(_llvm_ir_attr(ctx, "lld", ""), llvm_bin_dir, lld_names)
        lld_version = host_command([lld, "--version"]).strip()
        identity = identity + "\x00lld\x00" + lld + "\x00" + lld_version

    ar = ""
    if needs_ar:
        ar = _llvm_ir_resolve_bin(_llvm_ir_attr(ctx, "archiver", ""), llvm_bin_dir, ["llvm-ar", "ar"])
        identity = identity + "\x00ar\x00" + ar + "\x00" + _llvm_ir_attr(ctx, "archiver_identity", "")

    python = ""
    if needs_python:
        python = _llvm_ir_attr(ctx, "python", "") or host_which_optional("python3") or host_which("python")
        py_version = host_command([python, "--version"]).strip()
        identity = identity + "\x00python\x00" + python + "\x00" + py_version

    return {
        "clang": clang,
        "clangxx": clangxx,
        "lld": lld,
        "ar": ar,
        "python": python,
        "llvm_bin_dir": llvm_bin_dir,
        "identity": identity,
    }

def _llvm_ir_partitioner_script():
    return r'''#!/usr/bin/env python3
"""Deterministic, content-stable LLVM IR (.ll) partitioner for incremental -O3 and ThinLTO."""

import hashlib
import json
import os
import re
import sys
from collections import defaultdict

SYM_RE = re.compile(r'@(?:"(?:\\.|[^"\\])*"|[A-Za-z$._0-9-]+)')
SYM_SCAN_RE = re.compile(
    r';[^\n]*'
    r'|[%$]"(?:\\.|[^"\\])*"'
    r'|"(?:\\.|[^"\\])*"'
    r'|(@(?:"(?:\\.|[^"\\])*"|[A-Za-z$._0-9-]+))'
)
TYPE_REF_RE = re.compile(r'%(?:"(?:\\.|[^"\\])*"|[A-Za-z$._][A-Za-z$._0-9-]*)')
ATTR_REF_RE = re.compile(r'#([0-9]+)\b')
MD_REF_RE = re.compile(r'!([0-9]+)\b')
COMDAT_REF_RE = re.compile(r'comdat\s*\(\s*(\$(?:"(?:\\.|[^"\\])*"|[A-Za-z$._0-9-]+))\s*\)')
BARE_COMDAT_RE = re.compile(r'\bcomdat\b(?!\s*\()')
BLOCKADDR_RE = re.compile(r'blockaddress\s*\(\s*(@(?:"(?:\\.|[^"\\])*"|[A-Za-z$._0-9-]+))\s*,')
ALIAS_TARGET_RE = re.compile(r'\b(?:alias|ifunc)\b.*?\bptr\b[^(]*?(@(?:"(?:\\.|[^"\\])*"|[A-Za-z$._0-9-]+))')

SPECIAL_GLOBALS = {
    "@llvm.global_ctors",
    "@llvm.global_dtors",
    "@llvm.used",
    "@llvm.compiler.used",
    "@llvm.global.annotations",
}

SMALL_CONST_DUPLICATE_BYTES = 4096


def stable_hash(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def extract_comdat(text: str, sym_name: str):
    m = COMDAT_REF_RE.search(text)
    if m:
        return m.group(1)
    if BARE_COMDAT_RE.search(text):
        return "$" + sym_name[1:]
    return None


def strip_comment(line: str) -> str:
    in_str = False
    esc = False
    for i, ch in enumerate(line):
        if esc:
            esc = False
            continue
        if in_str:
            if ch == "\\":
                esc = True
            elif ch == '"':
                in_str = False
        else:
            if ch == '"':
                in_str = True
            elif ch == ";":
                return line[:i]
    return line


def find_symbols_outside_strings(text: str):
    syms = {m.group(1) for m in SYM_SCAN_RE.finditer(text) if m.group(1) is not None}
    return syms, ""


def parse_llvm_type(s: str, pos: int):
    n = len(s)
    while pos < n and s[pos].isspace():
        pos += 1
    start = pos
    if pos >= n:
        return ("", pos)

    def skip_balanced(p: int, open_ch: str, close_ch: str) -> int:
        depth = 0
        in_str = False
        while p < n:
            c = s[p]
            if in_str:
                if c == "\\" and p + 1 < n:
                    p += 2
                    continue
                if c == '"':
                    in_str = False
                p += 1
                continue
            if c == '"':
                in_str = True
            elif c == open_ch:
                depth += 1
            elif c == close_ch:
                depth -= 1
                if depth == 0:
                    return p + 1
            p += 1
        return p

    ch = s[pos]
    if ch == "{":
        pos = skip_balanced(pos, "{", "}")
    elif ch == "<":
        pos = skip_balanced(pos, "<", ">")
    elif ch == "[":
        pos = skip_balanced(pos, "[", "]")
    elif ch == "%":
        pos += 1
        if pos < n and s[pos] == '"':
            pos += 1
            while pos < n:
                if s[pos] == "\\" and pos + 1 < n:
                    pos += 2
                    continue
                if s[pos] == '"':
                    pos += 1
                    break
                pos += 1
        else:
            while pos < n and (s[pos].isalnum() or s[pos] in "$._-"):
                pos += 1
    else:
        while pos < n and (s[pos].isalnum() or s[pos] in "_"):
            pos += 1
        if s[start:pos] == "ptr":
            save = pos
            while pos < n and s[pos].isspace():
                pos += 1
            if s.startswith("addrspace(", pos):
                pos = skip_balanced(pos + len("addrspace"), "(", ")")
            else:
                pos = save

    save = pos
    while pos < n and s[pos].isspace():
        pos += 1
    if pos < n and s[pos] == "(":
        pos = skip_balanced(pos, "(", ")")
    else:
        pos = save

    return (s[start:pos].strip(), pos)


def extract_global_type_and_attrs(line: str):
    eq = line.find("=")
    rhs = line[eq + 1 :].strip()
    tokens = []
    pos = 0
    n = len(rhs)
    kind = None
    while pos < n:
        while pos < n and rhs[pos].isspace():
            pos += 1
        if pos >= n:
            break
        start = pos
        if rhs.startswith("thread_local(", pos) or rhs.startswith("addrspace(", pos):
            depth = 0
            while pos < n:
                if rhs[pos] == "(":
                    depth += 1
                elif rhs[pos] == ")":
                    depth -= 1
                    if depth == 0:
                        pos += 1
                        break
                pos += 1
            tokens.append(rhs[start:pos])
            continue
        while pos < n and not rhs[pos].isspace():
            pos += 1
        tok = rhs[start:pos]
        if tok in ("global", "constant"):
            kind = tok
            break
        tokens.append(tok)

    if kind is None:
        return None

    ty, after_ty = parse_llvm_type(rhs, pos)
    tail = rhs[after_ty:].strip()

    linkage = "external"
    for t in tokens:
        if t in (
            "private",
            "internal",
            "available_externally",
            "linkonce",
            "weak",
            "common",
            "appending",
            "extern_weak",
            "linkonce_odr",
            "weak_odr",
            "external",
        ):
            linkage = t
            break

    is_ext_decl = ("external" in tokens or "extern_weak" in tokens) and (
        not tail or tail.startswith(",")
    )
    sym_m = SYM_RE.match(line.strip())
    comdat = extract_comdat(line, sym_m.group(0)) if sym_m else None
    return {
        "kind": kind,
        "tokens": tokens,
        "type": ty,
        "tail": tail,
        "linkage": linkage,
        "comdat": comdat,
        "is_ext_decl": is_ext_decl,
    }


def make_global_decl(name: str, info: dict, promoted: bool) -> str:
    toks = info["tokens"]
    dso = ["dso_local"] if (promoted or "dso_local" in toks) else []
    vis = ["hidden"] if promoted else [t for t in toks if t in ("hidden", "protected")]
    tl = [t for t in toks if t == "thread_local" or t.startswith("thread_local(")]
    ua = [t for t in toks if t in ("unnamed_addr", "local_unnamed_addr")]
    addr = [t for t in toks if t.startswith("addrspace(")]
    prefix = " ".join(["external"] + dso + vis + tl + ua + addr)
    return f"{name} = {prefix} {info['kind']} {info['type']}"


def make_func_decl(header_lines: list, name: str, promoted: bool) -> str:
    header = " ".join(l.strip() for l in header_lines)
    brace = header.rfind("{")
    if brace != -1:
        header = header[:brace].strip()
    rest = header[len("define ") :].strip()

    idx = rest.find(name + "(")
    if idx == -1:
        m = re.search(re.escape(name) + r"\s*\(", rest)
        idx = m.start()
    before_name = rest[:idx].strip()
    from_name = rest[idx:]

    drop_linkage = {
        "private",
        "internal",
        "available_externally",
        "linkonce",
        "weak",
        "common",
        "appending",
        "extern_weak",
        "linkonce_odr",
        "weak_odr",
        "external",
    }
    toks = before_name.split()
    kept_before = []
    for t in toks:
        if t in drop_linkage:
            continue
        if promoted and t in ("hidden", "protected", "default"):
            continue
        kept_before.append(t)
    if promoted:
        if "dso_local" not in kept_before:
            kept_before.insert(0, "dso_local")
        kept_before.insert(1 if kept_before[0] == "dso_local" else 0, "hidden")

    p = from_name.find("(")
    depth = 0
    in_str = False
    end_params = p
    while p < len(from_name):
        c = from_name[p]
        if in_str:
            if c == "\\" and p + 1 < len(from_name):
                p += 2
                continue
            if c == '"':
                in_str = False
            p += 1
            continue
        if c == '"':
            in_str = True
        elif c == "(":
            depth += 1
        elif c == ")":
            depth -= 1
            if depth == 0:
                end_params = p + 1
                break
        p += 1

    sig_and_params = from_name[:end_params]
    after_params = from_name[end_params:].strip()

    cleaned_after = after_params
    cleaned_after = re.sub(r'![A-Za-z0-9_.$-]+\s+![0-9]+', '', cleaned_after)
    cleaned_after = re.sub(r'\bcomdat(?:\s*\([^)]*\))?', '', cleaned_after)
    cleaned_after = re.sub(r'\bsection\s+"(?:\\.|[^"\\])*"', '', cleaned_after)
    cleaned_after = re.sub(r'\bgc\s+"(?:\\.|[^"\\])*"', '', cleaned_after)
    cleaned_after = re.sub(r'\bpersonality\b.*?(?=\s(?:#[0-9]+|align\s+[0-9]+|unnamed_addr|local_unnamed_addr)|$)', '', cleaned_after)
    cleaned_after = re.sub(r'\b(?:prefix|prologue)\b.*?(?=\s(?:#[0-9]+|align\s+[0-9]+|unnamed_addr|local_unnamed_addr)|$)', '', cleaned_after)
    suffix = [m.group(0) for m in re.finditer(r'\b(?:unnamed_addr|local_unnamed_addr|align\s+[0-9]+)\b|#[0-9]+', cleaned_after)]

    parts = ["declare"]
    if kept_before:
        parts.append(" ".join(kept_before))
    parts.append(sig_and_params)
    if suffix:
        parts.append(" ".join(suffix))
    return " ".join(parts)


def replace_symbol(text: str, old_name: str, new_name: str) -> str:
    pat = re.compile(re.escape(old_name) + r'(?![A-Za-z$._0-9-])')
    return pat.sub(lambda _: new_name, text)


def promote_definition_text(text: str, old_name: str, new_name: str, is_func: bool) -> str:
    if is_func:
        text = re.sub(
            r'^define\s+(?:private|internal)\s+(?:dso_local\s+)?(?:hidden\s+|protected\s+|default\s+)?',
            lambda _: "define dso_local hidden ",
            text,
            count=1,
        )
    else:
        text = re.sub(
            r'^(' + re.escape(old_name) + r'\s*)=\s*(?:private|internal)\s+(?:dso_local\s+)?(?:hidden\s+|protected\s+|default\s+)?',
            lambda m: m.group(1) + "= dso_local hidden ",
            text,
            count=1,
        )
    if old_name != new_name:
        text = replace_symbol(text, old_name, new_name)
        text = re.sub(r'(?:,\s*|\s+)!guid\s+![0-9]+', '', text, count=1)
    return text


def replace_symbols_bulk(text: str, rename_map: dict) -> str:
    if not rename_map:
        return text
    return SYM_SCAN_RE.sub(
        lambda m: rename_map.get(m.group(1), m.group(1)) if m.group(1) is not None else m.group(0),
        text,
    )


def parse_module(ll_text: str):
    lines = ll_text.splitlines()
    n = len(lines)
    i = 0

    headers = []
    module_asms = []
    comdats = {}
    types = {}
    globals_def = {}
    globals_decl = {}
    aliases = {}
    func_decls = {}
    func_defs = {}
    attr_groups = {}
    md_nodes = {}
    named_md = {}

    while i < n:
        line = lines[i]
        stripped = line.strip()
        if not stripped or stripped.startswith(";"):
            i += 1
            continue
        if stripped.startswith(("source_filename =", "target datalayout =", "target triple =")):
            headers.append(stripped)
            i += 1
            continue
        if stripped.startswith("module asm "):
            module_asms.append(line)
            i += 1
            continue
        if stripped.startswith("$"):
            m = re.match(r'^(\$(?:"(?:\\.|[^"\\])*"|[A-Za-z$._0-9-]+))\s*=\s*comdat\b', stripped)
            if m:
                comdats[m.group(1)] = stripped
                i += 1
                continue
        if stripped.startswith("%"):
            m = re.match(r'^(%(?:"(?:\\.|[^"\\])*"|[A-Za-z$._0-9-]+))\s*=\s*type\b', stripped)
            if m:
                types[m.group(1)] = stripped
                i += 1
                continue
        if stripped.startswith("attributes #"):
            m = re.match(r'^attributes\s+#([0-9]+)\s*=\s*(.+)$', stripped)
            if m:
                attr_groups[int(m.group(1))] = m.group(2).strip()
                i += 1
                continue
        if stripped.startswith("!"):
            m_num = re.match(r'^!([0-9]+)\s*=\s*(.+)$', stripped)
            if m_num:
                rhs = m_num.group(2).strip()
                if rhs == "!DISubroutineType()":
                    rhs = "!DISubroutineType(types: !{})"
                md_nodes[int(m_num.group(1))] = rhs
                i += 1
                continue
            m_named = re.match(r'^!([A-Za-z0-9_.$-]+)\s*=\s*(.+)$', stripped)
            if m_named:
                named_md[m_named.group(1)] = m_named.group(2).strip()
                i += 1
                continue
        if stripped.startswith("declare "):
            m = SYM_RE.search(stripped)
            if m:
                func_decls[m.group(0)] = stripped
            i += 1
            continue
        if stripped.startswith("define "):
            start_i = i
            header_lines = [line]
            while i < n and not strip_comment(lines[i]).rstrip().endswith("{"):
                i += 1
                if i < n:
                    header_lines.append(lines[i])
            i += 1
            while i < n and lines[i] != "}":
                i += 1
            end_i = i
            i += 1
            block_text = "\n".join(lines[start_i : end_i + 1])
            header_joined = " ".join(l.strip() for l in header_lines)
            m = re.search(r'(@(?:"(?:\\.|[^"\\])*"|[A-Za-z$._0-9-]+))\s*\(', header_joined)
            fname = m.group(1)
            linkage = "external"
            for tok in header_joined[len("define "):header_joined.find(fname)].split():
                if tok in ("private", "internal", "available_externally", "linkonce", "weak", "linkonce_odr", "weak_odr", "external"):
                    linkage = tok
                    break
            comdat = extract_comdat(header_joined, fname)
            syms, _ = find_symbols_outside_strings(block_text)
            syms.discard(fname)
            func_defs[fname] = {
                "text": block_text,
                "header_lines": header_lines,
                "linkage": linkage,
                "comdat": comdat,
                "syms": syms,
            }
            continue
        if stripped.startswith("@"):
            m = SYM_RE.match(stripped)
            gname = m.group(0)
            eq = stripped.find("=")
            rhs = stripped[eq + 1 :].strip()
            if re.search(r'\b(?:alias|ifunc)\b', rhs.split(",")[0]):
                tm = ALIAS_TARGET_RE.search(stripped)
                target = tm.group(1) if tm else None
                syms, _ = find_symbols_outside_strings(stripped)
                syms.discard(gname)
                linkage = "external"
                for tok in rhs.split():
                    if tok in ("private", "internal", "linkonce", "weak", "linkonce_odr", "weak_odr", "external"):
                        linkage = tok
                        break
                    if tok in ("alias", "ifunc"):
                        break
                aliases[gname] = {
                    "line": stripped,
                    "target": target,
                    "linkage": linkage,
                    "syms": syms,
                }
                i += 1
                continue

            info = extract_global_type_and_attrs(stripped)
            if info is not None and info["is_ext_decl"]:
                globals_decl[gname] = stripped
                i += 1
                continue

            syms, _ = find_symbols_outside_strings(stripped)
            syms.discard(gname)
            baddrs = set(BLOCKADDR_RE.findall(stripped))
            globals_def[gname] = {
                "line": stripped,
                "info": info,
                "syms": syms,
                "blockaddrs": baddrs,
                "linkage": info["linkage"] if info else "external",
                "comdat": info["comdat"] if info else None,
            }
            i += 1
            continue

        headers.append(line)
        i += 1

    return {
        "headers": headers,
        "module_asms": module_asms,
        "comdats": comdats,
        "types": types,
        "globals_def": globals_def,
        "globals_decl": globals_decl,
        "aliases": aliases,
        "func_decls": func_decls,
        "func_defs": func_defs,
        "attr_groups": attr_groups,
        "md_nodes": md_nodes,
        "named_md": named_md,
    }


class UnionFind:
    def __init__(self):
        self.parent = {}

    def find(self, x):
        if x not in self.parent:
            self.parent[x] = x
            return x
        while self.parent[x] != x:
            self.parent[x] = self.parent[self.parent[x]]
            x = self.parent[x]
        return x

    def union(self, a, b):
        ra, rb = self.find(a), self.find(b)
        if ra != rb:
            if ra < rb:
                self.parent[rb] = ra
            else:
                self.parent[ra] = rb


def partition_module(mod: dict, num_partitions: int, module_id: str):
    func_defs = mod["func_defs"]
    globals_def = mod["globals_def"]
    aliases = mod["aliases"]

    special_refs = set()
    for sg in SPECIAL_GLOBALS:
        if sg in globals_def:
            special_refs.update(globals_def[sg]["syms"])

    alias_targets = {a["target"] for a in aliases.values() if a["target"]}

    pure_const_candidates = {}
    for gname, g in globals_def.items():
        if gname in SPECIAL_GLOBALS or gname in special_refs or gname in alias_targets:
            continue
        info = g["info"]
        if not info or info["kind"] != "constant":
            continue
        if g["linkage"] not in ("private", "internal"):
            continue
        if g["comdat"] or g["blockaddrs"]:
            continue
        if any(t == "thread_local" or t.startswith("thread_local(") for t in info["tokens"]):
            continue
        if re.search(r'\bsection\s+"', g["line"]):
            continue
        pure_const_candidates[gname] = g

    const_canon_name = {}
    const_normalized_line = {}
    visiting = set()

    def canonicalize_const(gname: str):
        if gname in const_canon_name:
            return const_canon_name[gname]
        if gname in visiting:
            return None
        g = pure_const_candidates.get(gname)
        if g is None:
            return None
        visiting.add(gname)
        dep_renames = {}
        for s in sorted(g["syms"]):
            if s in pure_const_candidates:
                cn = canonicalize_const(s)
                if cn is None:
                    visiting.remove(gname)
                    return None
                dep_renames[s] = cn
            elif s in globals_def and globals_def[s]["linkage"] in ("private", "internal"):
                visiting.remove(gname)
                return None
            elif s in func_defs and func_defs[s]["linkage"] in ("private", "internal"):
                visiting.remove(gname)
                return None
        visiting.remove(gname)

        eq = g["line"].find("=")
        rhs = g["line"][eq + 1 :].strip()
        rhs_renamed = replace_symbols_bulk(rhs, dep_renames)
        rhs_no_dbg = re.sub(r',\s*!(?:dbg|guid)\s+![0-9]+', '', rhs_renamed)
        rhs_norm = re.sub(r'^(?:private|internal)\b', 'private', rhs_no_dbg)
        h = stable_hash(rhs_norm)[:16]
        cname = f"@__struo_c_{h}"
        const_canon_name[gname] = cname
        const_normalized_line[cname] = f"{cname} = {rhs_norm}"
        return cname

    for gname in sorted(pure_const_candidates):
        canonicalize_const(gname)

    duplicable_consts = set()
    for gname, cname in const_canon_name.items():
        if len(const_normalized_line[cname]) <= SMALL_CONST_DUPLICATE_BYTES:
            duplicable_consts.add(gname)

    const_rename_map = {g: c for g, c in const_canon_name.items() if g in duplicable_consts}
    dup_const_deps = {}
    for gname in duplicable_consts:
        cname = const_canon_name[gname]
        line = const_normalized_line[cname]
        syms, _ = find_symbols_outside_strings(line)
        syms.discard(cname)
        dup_const_deps[cname] = syms

    active_globals = {}
    for gname, g in globals_def.items():
        if gname in duplicable_consts:
            continue
        if const_rename_map and not g["syms"].isdisjoint(const_rename_map):
            new_line = replace_symbols_bulk(g["line"], const_rename_map)
            syms = {const_rename_map.get(s, s) for s in g["syms"]}
        else:
            new_line = g["line"]
            syms = set(g["syms"])
        syms.discard(gname)
        active_globals[gname] = {**g, "line": new_line, "syms": syms}

    active_funcs = {}
    for fname, f in func_defs.items():
        if const_rename_map and not f["syms"].isdisjoint(const_rename_map):
            new_text = replace_symbols_bulk(f["text"], const_rename_map)
            syms = {const_rename_map.get(s, s) for s in f["syms"]}
        else:
            new_text = f["text"]
            syms = set(f["syms"])
        syms.discard(fname)
        active_funcs[fname] = {**f, "text": new_text, "syms": syms}

    active_aliases = {}
    for aname, a in aliases.items():
        if const_rename_map and not a["syms"].isdisjoint(const_rename_map):
            new_line = replace_symbols_bulk(a["line"], const_rename_map)
            syms = {const_rename_map.get(s, s) for s in a["syms"]}
        else:
            new_line = a["line"]
            syms = set(a["syms"])
        syms.discard(aname)
        target = const_rename_map.get(a["target"], a["target"]) if a["target"] else None
        active_aliases[aname] = {**a, "line": new_line, "target": target, "syms": syms}

    uf = UnionFind()
    all_defs = list(active_funcs.keys()) + list(active_globals.keys()) + list(active_aliases.keys())
    for sym in all_defs:
        uf.find(sym)

    comdat_members = defaultdict(list)
    for fname, f in active_funcs.items():
        if f["comdat"]:
            comdat_members[f["comdat"]].append(fname)
    for gname, g in active_globals.items():
        if g["comdat"]:
            comdat_members[g["comdat"]].append(gname)
    for members in comdat_members.values():
        for m in members[1:]:
            uf.union(members[0], m)

    for aname, a in active_aliases.items():
        if a["target"] and a["target"] in uf.parent:
            uf.union(aname, a["target"])

    for gname, g in active_globals.items():
        for fn in g["blockaddrs"]:
            if fn in uf.parent:
                uf.union(gname, fn)

    pinned_anchor = None
    for sg in sorted(SPECIAL_GLOBALS):
        if sg in active_globals:
            if pinned_anchor is None:
                pinned_anchor = sg
            else:
                uf.union(pinned_anchor, sg)

    changed = True
    while changed:
        changed = False
        referencers = defaultdict(set)
        for fname, f in active_funcs.items():
            rc = uf.find(fname)
            for s in f["syms"]:
                if s in uf.parent:
                    referencers[uf.find(s)].add(rc)
        for gname, g in active_globals.items():
            rc = uf.find(gname)
            for s in g["syms"]:
                if s in uf.parent:
                    referencers[uf.find(s)].add(rc)
        for aname, a in active_aliases.items():
            rc = uf.find(aname)
            for s in a["syms"]:
                if s in uf.parent:
                    referencers[uf.find(s)].add(rc)

        clusters = defaultdict(list)
        for sym in all_defs:
            clusters[uf.find(sym)].append(sym)
        for root, members in list(clusters.items()):
            if pinned_anchor and uf.find(pinned_anchor) == root:
                continue
            all_local = True
            for m in members:
                if m in active_funcs and active_funcs[m]["linkage"] not in ("private", "internal"):
                    all_local = False
                    break
                if m in active_globals and active_globals[m]["linkage"] not in ("private", "internal"):
                    all_local = False
                    break
                if m in active_aliases and active_aliases[m]["linkage"] not in ("private", "internal"):
                    all_local = False
                    break
            if not all_local:
                continue
            ext_refs = referencers[root] - {root}
            if len(ext_refs) == 1:
                only_caller = next(iter(ext_refs))
                uf.union(root, only_caller)
                changed = True

    clusters = defaultdict(list)
    for sym in all_defs:
        clusters[uf.find(sym)].append(sym)

    shard_funcs = [[] for _ in range(num_partitions)]
    shard_globals = [[] for _ in range(num_partitions)]
    shard_aliases = [[] for _ in range(num_partitions)]
    sym_to_shard = {}

    pinned_root = uf.find(pinned_anchor) if pinned_anchor else None

    for root, members in sorted(clusters.items()):
        if root == pinned_root:
            shard_idx = 0
        else:
            ext_fns = sorted(m for m in members if m in active_funcs and active_funcs[m]["linkage"] not in ("private", "internal"))
            ext_any = sorted(
                m for m in members
                if (m in active_funcs and active_funcs[m]["linkage"] not in ("private", "internal"))
                or (m in active_globals and active_globals[m]["linkage"] not in ("private", "internal"))
                or (m in active_aliases and active_aliases[m]["linkage"] not in ("private", "internal"))
            )
            key = ext_fns[0] if ext_fns else (ext_any[0] if ext_any else sorted(members)[0])
            h = int(stable_hash(key)[:8], 16)
            shard_idx = h % num_partitions

        for m in sorted(members):
            sym_to_shard[m] = shard_idx
            if m in active_funcs:
                shard_funcs[shard_idx].append(m)
            elif m in active_globals:
                shard_globals[shard_idx].append(m)
            elif m in active_aliases:
                shard_aliases[shard_idx].append(m)

    mod_tag = stable_hash(module_id)[:10]
    promoted_rename = {}
    weaken_linkonce = set()
    for sidx in range(num_partitions):
        referenced = set()
        for f in shard_funcs[sidx]:
            referenced.update(active_funcs[f]["syms"])
        for g in shard_globals[sidx]:
            referenced.update(active_globals[g]["syms"])
        for a in shard_aliases[sidx]:
            referenced.update(active_aliases[a]["syms"])
        for sym in referenced:
            owner = sym_to_shard.get(sym)
            if owner is not None and owner != sidx:
                linkage = (
                    active_funcs[sym]["linkage"]
                    if sym in active_funcs
                    else active_globals[sym]["linkage"]
                    if sym in active_globals
                    else active_aliases[sym]["linkage"]
                )
                if linkage in ("private", "internal") and sym not in promoted_rename:
                    raw_id = sym[1:].strip('"')
                    safe = re.sub(r'[^A-Za-z0-9_$.]', '_', raw_id)
                    sym_h = stable_hash(sym)[:8]
                    promoted_rename[sym] = f"@__struo_p_{mod_tag}_{sym_h}_{safe[:40]}"
                elif linkage in ("linkonce", "linkonce_odr"):
                    weaken_linkonce.add(sym)

    shard_texts = []
    for sidx in range(num_partitions):
        f_list = sorted(shard_funcs[sidx])
        g_list = sorted(shard_globals[sidx])
        a_list = sorted(shard_aliases[sidx])

        defined_here = set(f_list) | set(g_list) | set(a_list)

        body_globals = []
        body_aliases = []
        body_funcs = []

        needed_syms = set()
        needed_comdats = set()

        for gname in g_list:
            g = active_globals[gname]
            line = g["line"]
            if gname in promoted_rename:
                line = promote_definition_text(line, gname, promoted_rename[gname], is_func=False)
            elif gname in weaken_linkonce:
                line = re.sub(r'^(' + re.escape(gname) + r'\s*=\s*)linkonce(_odr)?\b', r'\1weak\2', line, count=1)
            line = replace_symbols_bulk(line, promoted_rename)
            body_globals.append(line)
            needed_syms.update(g["syms"])
            if g["comdat"]:
                needed_comdats.add(g["comdat"])

        for aname in a_list:
            a = active_aliases[aname]
            line = a["line"]
            if aname in promoted_rename:
                line = promote_definition_text(line, aname, promoted_rename[aname], is_func=False)
            elif aname in weaken_linkonce:
                line = re.sub(r'^(' + re.escape(aname) + r'\s*=\s*)linkonce(_odr)?\b', r'\1weak\2', line, count=1)
            line = replace_symbols_bulk(line, promoted_rename)
            body_aliases.append(line)
            needed_syms.update(a["syms"])

        for fname in f_list:
            f = active_funcs[fname]
            txt = f["text"]
            if fname in promoted_rename:
                txt = promote_definition_text(txt, fname, promoted_rename[fname], is_func=True)
            elif fname in weaken_linkonce:
                txt = re.sub(r'^define\s+linkonce(_odr)?\b', r'define weak\1', txt, count=1)
            txt = replace_symbols_bulk(txt, promoted_rename)
            body_funcs.append(txt)
            needed_syms.update(f["syms"])
            if f["comdat"]:
                needed_comdats.add(f["comdat"])

        shard_dup_consts = set()
        queue = [s for s in needed_syms if s in const_normalized_line]
        while queue:
            cn = queue.pop()
            if cn in shard_dup_consts:
                continue
            shard_dup_consts.add(cn)
            for dep in dup_const_deps.get(cn, ()):
                needed_syms.add(dep)
                if dep in const_normalized_line and dep not in shard_dup_consts:
                    queue.append(dep)

        dup_const_lines = [
            replace_symbols_bulk(const_normalized_line[cn], promoted_rename)
            for cn in sorted(shard_dup_consts)
        ]

        ext_global_decl_lines = []
        ext_func_decl_lines = []
        for sym in sorted(needed_syms):
            if sym in defined_here or sym in shard_dup_consts:
                continue
            if sym in active_funcs:
                decl_name = promoted_rename.get(sym, sym)
                decl = make_func_decl(active_funcs[sym]["header_lines"], sym, sym in promoted_rename)
                if sym in promoted_rename:
                    decl = replace_symbol(decl, sym, decl_name)
                ext_func_decl_lines.append(decl)
            elif sym in active_globals:
                decl_name = promoted_rename.get(sym, sym)
                decl = make_global_decl(decl_name, active_globals[sym]["info"], sym in promoted_rename)
                ext_global_decl_lines.append(decl)
            elif sym in active_aliases:
                a = active_aliases[sym]
                decl_name = promoted_rename.get(sym, sym)
                tgt = a["target"]
                if tgt and tgt in active_funcs:
                    decl = make_func_decl(active_funcs[tgt]["header_lines"], tgt, sym in promoted_rename)
                    decl = replace_symbol(decl, tgt, decl_name)
                    ext_func_decl_lines.append(decl)
                elif tgt and tgt in active_globals:
                    decl = make_global_decl(decl_name, active_globals[tgt]["info"], sym in promoted_rename)
                    ext_global_decl_lines.append(decl)
                else:
                    ext_global_decl_lines.append(f"{decl_name} = external global i8")
            elif sym in mod["func_decls"]:
                ext_func_decl_lines.append(mod["func_decls"][sym])
            elif sym in mod["globals_decl"]:
                ext_global_decl_lines.append(mod["globals_decl"][sym])

        core_chunks = (
            dup_const_lines
            + body_globals
            + ext_global_decl_lines
            + body_aliases
            + body_funcs
            + ext_func_decl_lines
        )
        core_text = "\n".join(core_chunks)

        needed_types = set()
        tqueue = list(TYPE_REF_RE.findall(core_text))
        while tqueue:
            tname = tqueue.pop()
            if tname in needed_types or tname not in mod["types"]:
                continue
            needed_types.add(tname)
            tqueue.extend(TYPE_REF_RE.findall(mod["types"][tname]))
        type_lines = [mod["types"][t] for t in sorted(needed_types)]

        comdat_lines = [mod["comdats"][c] for c in sorted(needed_comdats) if c in mod["comdats"]]

        attr_remap = {}
        next_attr = 0
        for m in ATTR_REF_RE.finditer(core_text):
            aid = int(m.group(1))
            if aid in mod["attr_groups"] and aid not in attr_remap:
                attr_remap[aid] = next_attr
                next_attr += 1
        attr_lines = [
            f"attributes #{new_id} = {mod['attr_groups'][old_id]}"
            for old_id, new_id in sorted(attr_remap.items(), key=lambda kv: kv[1])
        ]

        md_nodes = mod["md_nodes"]
        named_md = mod["named_md"]

        root_mds = [int(m.group(1)) for m in MD_REF_RE.finditer(core_text) if int(m.group(1)) in md_nodes]
        has_dbg = any("!dbg" in chunk for chunk in core_chunks)

        shard_digves = set()
        for gline in body_globals:
            for m in re.finditer(r'!dbg\s+!([0-9]+)', gline):
                shard_digves.add(int(m.group(1)))

        shard_named_md_order = []
        for nm in sorted(named_md.keys()):
            if nm == "llvm.dbg.cu" and not has_dbg:
                continue
            shard_named_md_order.append(nm)
            for m in MD_REF_RE.finditer(named_md[nm]):
                mid = int(m.group(1))
                if mid in md_nodes:
                    root_mds.append(mid)

        pruned_md_override = {}
        if has_dbg and "llvm.dbg.cu" in named_md:
            for m in MD_REF_RE.finditer(named_md["llvm.dbg.cu"]):
                cu_id = int(m.group(1))
                cu_rhs = md_nodes.get(cu_id, "")
                if "!DICompileUnit(" in cu_rhs:
                    gm = re.search(r',\s*globals:\s*!([0-9]+)', cu_rhs)
                    if gm:
                        if shard_digves:
                            glist_id = int(gm.group(1))
                            glist_rhs = md_nodes.get(glist_id, "")
                            kept = [
                                int(x.group(1))
                                for x in MD_REF_RE.finditer(glist_rhs)
                                if int(x.group(1)) in shard_digves
                            ]
                            if kept:
                                pruned_md_override[glist_id] = "!{" + ", ".join(f"!{k}" for k in kept) + "}"
                            else:
                                pruned_md_override[cu_id] = re.sub(r',\s*globals:\s*![0-9]+', '', cu_rhs)
                        else:
                            pruned_md_override[cu_id] = re.sub(r',\s*globals:\s*![0-9]+', '', cu_rhs)

        md_remap = {}
        md_order = []

        def visit_md(mid: int):
            stack = [mid]
            while stack:
                cur = stack.pop()
                if cur in md_remap or cur not in md_nodes:
                    continue
                md_remap[cur] = len(md_order)
                md_order.append(cur)
                rhs = pruned_md_override.get(cur, md_nodes[cur])
                children = [int(m.group(1)) for m in MD_REF_RE.finditer(rhs) if int(m.group(1)) in md_nodes]
                for c in reversed(children):
                    if c not in md_remap:
                        stack.append(c)

        for r in root_mds:
            visit_md(r)

        def remap_attrs_and_md(s: str) -> str:
            if attr_remap:
                s = ATTR_REF_RE.sub(lambda m: f"#{attr_remap[int(m.group(1))]}" if int(m.group(1)) in attr_remap else m.group(0), s)
            if md_remap:
                s = MD_REF_RE.sub(lambda m: f"!{md_remap[int(m.group(1))]}" if int(m.group(1)) in md_remap else m.group(0), s)
            return s

        out_sections = [f"; ModuleID = '{module_id}.part_{sidx:03d}'"]
        out_sections.extend(mod["headers"])
        if sidx == 0 and mod["module_asms"]:
            out_sections.append("")
            out_sections.extend(mod["module_asms"])
        if comdat_lines:
            out_sections.append("")
            out_sections.extend(comdat_lines)
        if type_lines:
            out_sections.append("")
            out_sections.extend(type_lines)
        if dup_const_lines:
            out_sections.append("")
            out_sections.extend(remap_attrs_and_md(l) for l in dup_const_lines)
        if body_globals:
            out_sections.append("")
            out_sections.extend(remap_attrs_and_md(l) for l in body_globals)
        if ext_global_decl_lines:
            out_sections.append("")
            out_sections.extend(remap_attrs_and_md(l) for l in ext_global_decl_lines)
        if body_aliases:
            out_sections.append("")
            out_sections.extend(remap_attrs_and_md(l) for l in body_aliases)
        if body_funcs:
            out_sections.append("")
            out_sections.append("\n\n".join(remap_attrs_and_md(f) for f in body_funcs))
        if ext_func_decl_lines:
            out_sections.append("")
            out_sections.extend(remap_attrs_and_md(l) for l in ext_func_decl_lines)
        if attr_lines:
            out_sections.append("")
            out_sections.extend(attr_lines)
        if shard_named_md_order:
            out_sections.append("")
            for nm in shard_named_md_order:
                out_sections.append(f"!{nm} = {remap_attrs_and_md(named_md[nm])}")
        if md_order:
            out_sections.append("")
            for old_id in md_order:
                rhs = pruned_md_override.get(old_id, md_nodes[old_id])
                out_sections.append(f"!{md_remap[old_id]} = {remap_attrs_and_md(rhs)}")

        shard_texts.append("\n".join(out_sections) + "\n")

    return shard_texts


def main():
    if len(sys.argv) < 5:
        print("usage: partition_ir.py <input.ll> <output_dir> <num_partitions> <module_id>", file=sys.stderr)
        sys.exit(2)
    input_ll = sys.argv[1]
    out_dir = sys.argv[2]
    num_partitions = int(sys.argv[3])
    module_id = sys.argv[4]

    with open(input_ll, "r", encoding="utf-8") as f:
        text = f.read()

    mod = parse_module(text)
    shards = partition_module(mod, num_partitions, module_id)
    os.makedirs(out_dir, exist_ok=True)
    manifest = {"module_id": module_id, "partitions": []}
    for idx, content in enumerate(shards):
        fname = f"part_{idx:03d}.ll"
        fpath = os.path.join(out_dir, fname)
        with open(fpath, "w", encoding="utf-8") as out:
            out.write(content)
        manifest["partitions"].append({
            "index": idx,
            "path": fname,
            "sha256": stable_hash(content),
            "bytes": len(content),
        })
    with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8") as mf:
        json.dump(manifest, mf, indent=2)


if __name__ == "__main__":
    main()
'''

def _llvm_ir_shard_index_str(idx):
    if idx < 10:
        return "00" + str(idx)
    if idx < 100:
        return "0" + str(idx)
    return str(idx)

def _llvm_ir_partition_module(ctx, raw_path, is_bitcode, partitions, unit_prefix, tc, env, source_files = []):
    if partitions <= 1:
        return [(unit_prefix, raw_path)]

    ll_path = raw_path
    if is_bitcode:
        ll_path = declare_output("llvm_ir/" + unit_prefix + ".upgraded.ll")
        run_action(
            display_name = "Upgrade LLVM bitcode · " + unit_prefix,
            resources = {"memory_bytes": 512 * 1024 * 1024},
            presentation = _action_metadata(context = [_action_context("llvm.stage", "upgrade-ir")]),
            source_files = _action_source_files(source_files or [raw_path]),
            argv = [
                tc["clang"],
                "-x",
                "ir",
                "-S",
                "-emit-llvm",
                "-Xclang",
                "-disable-llvm-passes",
                "-Wno-override-module",
                "-Wno-unused-command-line-argument",
                raw_path,
                "-o",
                ll_path,
            ],
            inputs = [raw_path],
            outputs = [ll_path],
            depends_on_prior_actions = False,
            env = env,
            toolchain_identity = tc["identity"],
            identifier = ctx["label"]["id"] + ":llvm-ir-upgrade:" + unit_prefix,
        )

    script = declare_output("llvm_ir/" + unit_prefix + "_partition_ir.py")
    write_path(script, _llvm_ir_partitioner_script())
    shard_dir_marker = declare_output("llvm_ir/shards/" + unit_prefix + "/manifest.json")
    shard_dir = _parent_dir(shard_dir_marker)
    shards = []
    outputs = [shard_dir_marker]
    for i in range(partitions):
        idx_s = _llvm_ir_shard_index_str(i)
        shard_path = declare_output("llvm_ir/shards/" + unit_prefix + "/part_" + idx_s + ".ll")
        outputs.append(shard_path)
        shards.append((unit_prefix + "_p" + idx_s, shard_path))

    run_action(
        display_name = "Partition LLVM IR (" + str(partitions) + " shards) · " + unit_prefix,
        resources = {"memory_bytes": 512 * 1024 * 1024},
        presentation = _action_metadata(context = [_action_context("llvm.stage", "partition-ir")]),
        source_files = _action_source_files(source_files or [ll_path]),
        argv = [tc["python"], script, ll_path, shard_dir, str(partitions), ctx["label"]["id"] + ":" + unit_prefix],
        inputs = [script, ll_path],
        outputs = outputs,
        create_dirs = [shard_dir],
        depends_on_prior_actions = False,
        env = env,
        toolchain_identity = tc["identity"],
        identifier = ctx["label"]["id"] + ":llvm-ir-partition:" + unit_prefix,
    )
    return shards

def _llvm_ir_prelink_shards(ctx, shards, opt_level, mode, tc, env, extra_flags = [], backend_flags = [], gc_sections = True, source_files = []):
    opt_flag = _llvm_ir_opt_flag(opt_level)
    gc_flags = ["-ffunction-sections", "-fdata-sections"] if gc_sections else []
    units = []
    objects = []
    for unit_id, shard_ll in shards:
        safe_id = _llvm_ir_safe_name(unit_id)
        if mode == "thin_lto":
            prelink_o = declare_output("llvm_ir/prelink/" + safe_id + ".o")
            indexing_o = declare_output("llvm_ir/prelink/" + safe_id + ".indexing.o")
            argv = [
                tc["clang"],
                "-x",
                "ir",
                opt_flag,
                "-flto=thin",
                "-fPIC",
            ] + gc_flags + [
                "-fthin-link-bitcode=" + indexing_o,
                "-Wno-override-module",
                "-Wno-unused-command-line-argument",
            ] + extra_flags + ["-c", shard_ll, "-o", prelink_o]
            run_action(
                display_name = "Pre-link LLVM IR " + opt_flag + " · " + safe_id,
                resources = {"memory_bytes": 1024 * 1024 * 1024},
                presentation = _action_metadata(context = [_action_context("llvm.stage", "thinlto-prelink")]),
                source_files = _action_source_files(source_files or [shard_ll]),
                argv = argv,
                inputs = [shard_ll],
                outputs = [prelink_o, indexing_o],
                depends_on_prior_actions = False,
                env = env,
                toolchain_identity = tc["identity"],
                identifier = ctx["label"]["id"] + ":llvm-ir-prelink:" + safe_id,
            )
            units.append({
                "id": safe_id,
                "bitcode": prelink_o,
                "indexing_bitcode": indexing_o,
                "flags": list(backend_flags),
            })
            objects.append(prelink_o)
        else:
            native_o = declare_output("llvm_ir/obj/" + safe_id + ".o")
            argv = [
                tc["clang"],
                "-x",
                "ir",
                opt_flag,
                "-fPIC",
            ] + gc_flags + [
                "-Wno-override-module",
                "-Wno-unused-command-line-argument",
            ] + extra_flags + ["-c", shard_ll, "-o", native_o]
            run_action(
                display_name = "Optimize LLVM IR " + opt_flag + " · " + safe_id,
                resources = {"memory_bytes": 1024 * 1024 * 1024},
                presentation = _action_metadata(context = [_action_context("llvm.stage", "codegen")]),
                source_files = _action_source_files(source_files or [shard_ll]),
                argv = argv,
                inputs = [shard_ll],
                outputs = [native_o],
                depends_on_prior_actions = False,
                env = env,
                toolchain_identity = tc["identity"],
                identifier = ctx["label"]["id"] + ":llvm-ir-codegen:" + safe_id,
            )
            objects.append(native_o)
    return (units, objects)

def _llvm_ir_collect_deps(deps, own_units = []):
    units = []
    seen_bc = {}
    replaced_archives = {}
    for dep in deps:
        for arch in dep.get("transitive_llvm_ir_replaced_archives") or []:
            if arch:
                replaced_archives[arch] = True
        if dep.get("llvm_ir_replaces_archive"):
            replaced_archives[dep["llvm_ir_replaces_archive"]] = True
        for unit in dep.get("transitive_llvm_ir_units") or dep.get("llvm_ir_units") or []:
            bc = unit.get("bitcode") or ""
            if bc and bc not in seen_bc:
                seen_bc[bc] = True
                units.append(unit)
    for unit in own_units:
        bc = unit.get("bitcode") or ""
        if bc and bc not in seen_bc:
            seen_bc[bc] = True
            units.append(unit)
    return (units, replaced_archives)

def _llvm_ir_linker_flags(tc, gc_sections, icf):
    flags = ["-fuse-ld=" + tc["lld"]]
    if host_os() == "macos":
        if gc_sections:
            flags.append("-Wl,-dead_strip")
    else:
        if gc_sections:
            flags.append("-Wl,--gc-sections")
        if icf in ("safe", "all"):
            flags.append("-Wl,--icf=" + icf)
    return flags

def llvm_ir_thinlto_backend_plan(ctx):
    spec = ctx["args"]
    root = workspace_root() + "/"
    rsp_text = host_file_read(root + spec["rsp"])
    active_paths = {}
    for raw_line in rsp_text.splitlines():
        line = raw_line.strip()
        if line:
            active_paths[line] = True

    active_native_objs = []
    units_by_bitcode = {}
    for unit in spec["units"]:
        units_by_bitcode[unit["bitcode"]] = unit

    gc_flags = ["-ffunction-sections", "-fdata-sections"] if spec["gc_sections"] else []
    opt_flag = spec["opt_flag"]
    clang = spec["clang"]
    env = spec["env"]
    identity = spec["toolchain_identity"]
    label = spec["label"]

    for unit in spec["units"]:
        thin_obj_key = spec["thin_root"] + "/" + unit["bitcode"]
        if len(active_paths) > 0 and thin_obj_key not in active_paths:
            continue
        imports_text = host_file_read(root + unit["imports"])
        imported = []
        for raw_line in imports_text.splitlines():
            imp = raw_line.strip()
            if imp and imp not in imported:
                imported.append(imp)
        imported = sorted(imported)

        native_obj = unit["native_obj"]
        inputs = _unique([unit["bitcode"], unit["thinlto_bc"]] + imported)
        argv = [
            clang,
            "-x",
            "ir",
            opt_flag,
            "-fPIC",
        ] + gc_flags + [
            "-fthinlto-index=" + unit["thinlto_bc"],
            "-Wno-override-module",
            "-Wno-unused-command-line-argument",
        ] + (unit.get("flags") or []) + ["-c", unit["bitcode"], "-o", native_obj]

        run_action(
            display_name = "ThinLTO backend " + opt_flag + " · " + unit["id"],
            resources = {"memory_bytes": 1024 * 1024 * 1024},
            presentation = _action_metadata(context = [_action_context("llvm.stage", "thinlto-backend")]),
            source_files = _action_source_files([unit["bitcode"]]),
            argv = argv,
            inputs = inputs,
            outputs = [native_obj],
            create_dirs = [_parent_dir(native_obj)],
            depends_on_prior_actions = False,
            env = env,
            toolchain_identity = identity,
            identifier = label + ":llvm-thinlto-backend:" + unit["id"],
        )
        active_native_objs.append(native_obj)

    link_argv = [spec["driver"]] + spec["linker_flags"] + active_native_objs + spec["non_lto_static_libs"] + spec["dynamic_libs"] + spec["linkopts"] + ["-o", spec["output"]]
    link_inputs = _unique(active_native_objs + spec["non_lto_static_libs"] + spec["dynamic_libs"])
    run_action(
        display_name = "Link " + spec["target_name"],
        resources = {"memory_bytes": 1024 * 1024 * 1024},
        presentation = _action_metadata(context = [_action_context("llvm.stage", "link")]),
        source_files = _action_source_files(active_native_objs),
        argv = link_argv,
        inputs = link_inputs,
        outputs = [spec["output"]],
        create_dirs = [_parent_dir(spec["output"])],
        depends_on_prior_actions = False,
        env = env,
        toolchain_identity = identity,
        identifier = label + ":llvm-thinlto-link",
    )

def _llvm_ir_thinlto_link(ctx, units, non_lto_static_libs, dynamic_libs, linkopts, output, opt_level, gc_sections, icf, tc, env, use_cxx_driver):
    opt_flag = _llvm_ir_opt_flag(opt_level)
    driver = tc["clangxx"] if (use_cxx_driver and tc.get("clangxx")) else tc["clang"]
    rsp = declare_output("llvm_ir/thin/thinlto.rsp")
    thin_root = _parent_dir(rsp)

    index_inputs = []
    index_outputs = [rsp]
    create_dirs = [thin_root]
    plan_units = []
    has_minimized = False
    has_full_only = False

    for unit in units:
        bc = unit["bitcode"]
        idx_bc = unit.get("indexing_bitcode") or ""
        if idx_bc:
            has_minimized = True
            index_inputs.append(idx_bc)
        else:
            has_full_only = True
            index_inputs.append(bc)
        thinlto_bc = thin_root + "/" + bc + ".thinlto.bc"
        imports_file = thin_root + "/" + bc + ".imports"
        native_obj = thin_root + "/" + bc + ".native.o"
        parent = _parent_dir(thinlto_bc)
        if parent and parent not in create_dirs:
            create_dirs.append(parent)
        index_outputs.append(thinlto_bc)
        index_outputs.append(imports_file)
        plan_units.append({
            "id": unit["id"],
            "bitcode": bc,
            "thinlto_bc": thinlto_bc,
            "imports": imports_file,
            "native_obj": native_obj,
            "flags": unit.get("flags") or [],
        })

    if has_minimized and has_full_only:
        # Mixed minimized and full inputs: feed full bitcodes uniformly so suffix replacement stays exact.
        index_inputs = [unit["bitcode"] for unit in units]
        has_minimized = False

    linker_flags = _llvm_ir_linker_flags(tc, gc_sections, icf)
    thin_link_flags = [
        "-fuse-ld=" + tc["lld"],
        "-flto=thin",
        "-Wl,--thinlto-index-only=" + rsp,
        "-Wl,--thinlto-emit-imports-files",
        "-Wl,--thinlto-prefix-replace=;" + thin_root + "/",
    ]
    if has_minimized:
        thin_link_flags.append("-Wl,--thinlto-object-suffix-replace=.indexing.o;.o")
    if gc_sections and host_os() != "macos":
        thin_link_flags.append("-Wl,--gc-sections")

    index_argv = [driver] + thin_link_flags + index_inputs + non_lto_static_libs + dynamic_libs + linkopts
    all_index_inputs = _unique(index_inputs + non_lto_static_libs + dynamic_libs)
    run_action(
        display_name = "ThinLTO index (" + str(len(units)) + " units) · " + ctx["label"]["name"],
        resources = {"memory_bytes": 1024 * 1024 * 1024},
        presentation = _action_metadata(context = [_action_context("llvm.stage", "thinlto-index")]),
        source_files = _action_source_files(index_inputs),
        argv = index_argv,
        inputs = all_index_inputs,
        outputs = index_outputs,
        create_dirs = create_dirs,
        depends_on_prior_actions = False,
        env = env,
        toolchain_identity = tc["identity"],
        identifier = ctx["label"]["id"] + ":llvm-thinlto-index",
    )

    expand_actions(
        implementation = "llvm_ir_thinlto_backend_plan",
        presentation = _action_metadata(context = [_action_context("llvm.stage", "thinlto-plan")]),
        inputs = [rsp] + [u["imports"] for u in plan_units],
        outputs = [output],
        args = {
            "label": ctx["label"]["id"],
            "target_name": ctx["label"]["name"],
            "rsp": rsp,
            "thin_root": thin_root,
            "units": plan_units,
            "clang": tc["clang"],
            "driver": driver,
            "linker_flags": linker_flags,
            "opt_flag": opt_flag,
            "gc_sections": gc_sections,
            "non_lto_static_libs": non_lto_static_libs,
            "dynamic_libs": dynamic_libs,
            "linkopts": linkopts,
            "output": output,
            "env": env,
            "toolchain_identity": tc["identity"],
        },
    )

_LLVM_C_SOURCE_EXTS = [".c", ".cc", ".cpp", ".cxx"]
_LLVM_C_HEADER_EXTS = [".h", ".hh", ".hpp", ".hxx", ".inc"]

def _llvm_src_is_cxx(src):
    return _ends_with(src, ".cc") or _ends_with(src, ".cpp") or _ends_with(src, ".cxx")

def _llvm_binary_impl(ctx):
    files = glob(ctx["srcs"])
    sources = _filter_by_extensions(files, _LLVM_C_SOURCE_EXTS)
    private_headers = _filter_by_extensions(files, _LLVM_C_HEADER_EXTS)
    headers = [_package_relative(ctx, path) for path in _llvm_ir_attr(ctx, "hdrs", [])]
    include_dirs = [_package_relative(ctx, path) for path in _llvm_ir_attr(ctx, "includes", [])]
    for h in headers + private_headers:
        parent = _parent_dir(h)
        if parent and parent not in include_dirs:
            include_dirs.append(parent)
    deps = ctx["deps"]
    all_headers = _collect_transitive_set(deps, "transitive_headers", _unique(headers + private_headers))
    all_include_dirs = _collect_transitive_set(deps, "transitive_include_dirs", include_dirs)
    all_quote_dirs = _collect_transitive_set(deps, "transitive_quote_include_dirs", [])
    all_system_dirs = _collect_transitive_set(deps, "transitive_system_include_dirs", [])
    all_framework_dirs = _collect_transitive_set(deps, "transitive_framework_include_dirs", [])
    all_defines = _collect_transitive_set(deps, "transitive_defines", _llvm_ir_attr(ctx, "defines", []))

    lto = _llvm_ir_attr(ctx, "lto", "thin")
    opt_level = _llvm_ir_attr(ctx, "opt_level", "3")
    opt_flag = _llvm_ir_opt_flag(opt_level)
    partitions = _llvm_ir_attr(ctx, "ir_partitions", 1)
    gc_sections = _llvm_ir_attr(ctx, "gc_sections", True)
    icf = _llvm_ir_attr(ctx, "icf", "safe")
    copts = _llvm_ir_attr(ctx, "copts", [])
    env = _llvm_ir_attr(ctx, "env", {})

    uses_cxx = False
    for src in sources:
        if _llvm_src_is_cxx(src):
            uses_cxx = True
            break
    if not uses_cxx:
        for dep in deps:
            if dep.get("llvm_ir_uses_cxx"):
                uses_cxx = True
                break

    needs_python = partitions > 1
    tc = _llvm_ir_toolchain(ctx, needs_cxx = uses_cxx, needs_lld = True, needs_python = needs_python)

    own_units = []
    own_native_objs = []
    gc_flags = ["-ffunction-sections", "-fdata-sections"] if gc_sections else []

    for src in sources:
        compiler = tc["clangxx"] if _llvm_src_is_cxx(src) else tc["clang"]
        safe_src = _llvm_ir_safe_name(src)
        common_flags = [
            opt_flag,
            "-fPIC",
            cmd_args(all_defines, format = "-D{}"),
            cmd_args(all_include_dirs, before_each = "-I"),
            cmd_args(all_quote_dirs, before_each = "-I"),
            cmd_args(all_system_dirs, before_each = "-isystem"),
            cmd_args(all_framework_dirs, before_each = "-F"),
        ] + copts
        compile_inputs = transitive_set(direct = [src] + private_headers, transitive = [all_headers])

        if lto == "thin" and partitions <= 1:
            prelink_o = declare_output("llvm_ir/prelink/" + safe_src + ".o")
            indexing_o = declare_output("llvm_ir/prelink/" + safe_src + ".indexing.o")
            run_action(
                display_name = "Compile ThinLTO " + opt_flag + " · " + src,
                resources = {"memory_bytes": 1024 * 1024 * 1024},
                presentation = _action_metadata(context = [_action_context("llvm.stage", "thinlto-prelink")]),
                source_files = _action_source_files([src]),
                argv = [compiler] + common_flags + gc_flags + ["-flto=thin", "-fthin-link-bitcode=" + indexing_o, "-c", src, "-o", prelink_o],
                inputs = compile_inputs,
                outputs = [prelink_o, indexing_o],
                depends_on_prior_actions = False,
                env = env,
                toolchain_identity = tc["identity"],
                identifier = ctx["label"]["id"] + ":llvm-compile:" + safe_src,
            )
            own_units.append({
                "id": safe_src,
                "bitcode": prelink_o,
                "indexing_bitcode": indexing_o,
                "flags": [],
            })
        elif lto in ("thin", "partitioned") and partitions > 1:
            raw_ll = declare_output("llvm_ir/raw/" + safe_src + ".raw.ll")
            run_action(
                display_name = "Emit raw LLVM IR · " + src,
                resources = {"memory_bytes": 1024 * 1024 * 1024},
                presentation = _action_metadata(context = [_action_context("llvm.stage", "emit-ir")]),
                source_files = _action_source_files([src]),
                argv = [compiler] + common_flags + ["-Xclang", "-disable-llvm-passes", "-S", "-emit-llvm", src, "-o", raw_ll],
                inputs = compile_inputs,
                outputs = [raw_ll],
                depends_on_prior_actions = False,
                env = env,
                toolchain_identity = tc["identity"],
                identifier = ctx["label"]["id"] + ":llvm-emit-ir:" + safe_src,
            )
            shards = _llvm_ir_partition_module(ctx, raw_ll, False, partitions, safe_src, tc, env, source_files = [src])
            shard_units, shard_objs = _llvm_ir_prelink_shards(
                ctx,
                shards,
                opt_level,
                "thin_lto" if lto == "thin" else "partitioned",
                tc,
                env,
                gc_sections = gc_sections,
                source_files = [src],
            )
            own_units.extend(shard_units)
            if lto != "thin":
                own_native_objs.extend(shard_objs)
        else:
            native_o = declare_output("llvm_ir/obj/" + safe_src + ".o")
            run_action(
                display_name = "Compile " + opt_flag + " · " + src,
                resources = {"memory_bytes": 1024 * 1024 * 1024},
                presentation = _action_metadata(context = [_action_context("llvm.stage", "compile")]),
                source_files = _action_source_files([src]),
                argv = [compiler] + common_flags + gc_flags + ["-c", src, "-o", native_o],
                inputs = compile_inputs,
                outputs = [native_o],
                depends_on_prior_actions = False,
                env = env,
                toolchain_identity = tc["identity"],
                identifier = ctx["label"]["id"] + ":llvm-compile:" + safe_src,
            )
            own_native_objs.append(native_o)

    dep_units, replaced_archives = _llvm_ir_collect_deps(deps, own_units)
    use_thinlto = lto == "thin" and len(dep_units) > 0
    raw_static = _collect_transitive_set(deps, "transitive_static_libraries", []).to_list()
    for arch in _collect_transitive(deps, "transitive_archives", []):
        if arch and arch not in raw_static:
            raw_static.append(arch)
    non_lto_static_libs = [lib for lib in raw_static if lib and (not use_thinlto or lib not in replaced_archives)]
    dynamic_libs = _collect_transitive_set(deps, "transitive_dynamic_libraries", []).to_list()
    linkopt_groups = _linkopt_groups(
        ctx["label"]["id"],
        _llvm_ir_attr(ctx, "linkopts", []),
        [_dep_linkopt_groups(dep, dep.get("transitive_linkopts")) for dep in deps],
    )
    linkopts = _linkopts_of_groups(linkopt_groups)

    out_name = _llvm_ir_attr(ctx, "output_name", "") or ctx["label"]["name"]
    if host_os() == "windows" and not _ends_with(out_name, ".exe"):
        out_name = out_name + ".exe"
    output = declare_output(out_name)

    if use_thinlto:
        _llvm_ir_thinlto_link(
            ctx,
            dep_units,
            own_native_objs + non_lto_static_libs,
            dynamic_libs,
            linkopts,
            output,
            opt_level,
            gc_sections,
            icf,
            tc,
            env,
            uses_cxx,
        )
    else:
        driver = tc["clangxx"] if (uses_cxx and tc.get("clangxx")) else tc["clang"]
        linker_flags = _llvm_ir_linker_flags(tc, gc_sections, icf)
        link_inputs = _unique(own_native_objs + non_lto_static_libs + dynamic_libs)
        run_action(
            display_name = "Link " + ctx["label"]["name"],
            resources = {"memory_bytes": 1024 * 1024 * 1024},
            presentation = _action_metadata(context = [_action_context("llvm.stage", "link")]),
            source_files = _action_source_files(own_native_objs),
            argv = [driver] + linker_flags + own_native_objs + non_lto_static_libs + dynamic_libs + linkopts + ["-o", output],
            inputs = link_inputs,
            outputs = [output],
            depends_on_prior_actions = False,
            env = env,
            toolchain_identity = tc["identity"],
            identifier = ctx["label"]["id"] + ":llvm-link",
        )

    provider = {
        "llvm_binary": True,
        "label_id": ctx["label"]["id"],
        "target_kind": "llvm_binary",
        "binary": output,
        "default_output": output,
        "affected_inputs": _unique(sources + private_headers + headers),
    }
    provider.update(_struo_executable_fields(
        output,
        runtime_files = _collect_transitive_set(deps, "transitive_data", []).to_list(),
        os = _struo_normalize_os(host_os()),
        architecture = _struo_normalize_architecture(host_arch()),
    ))
    return provider

_LLVM_BINARY_ATTRS = [
    attr("opt_level", "string", default = "3", allowed_values = ["0", "1", "2", "3", "s", "z", "fast", "g"], docs = "LLVM optimization level (`0`, `1`, `2`, `3`, `s`, `z`, `fast`, `g`). Defaults to `3`."),
    attr("lto", "string", default = "thin", allowed_values = ["thin", "partitioned", "off"], docs = "LLVM IR orchestration mode: `thin` runs content-addressed distributed ThinLTO across all C/C++, Zig, and Rust bitcode units; `partitioned` compiles sharded IR directly to native objects without cross-shard LTO; `off` compiles and links natively."),
    attr("ir_partitions", "int", default = "1", docs = "Number of deterministic, content-stable LLVM IR shards per own translation unit before `-O3` optimization. Set greater than 1 for large translation units so small edits re-optimize only changed shards."),
    attr("gc_sections", "bool", default = "true", docs = "Emit per-function and per-data sections and enable linker garbage collection (`--gc-sections`)."),
    attr("icf", "string", default = "safe", allowed_values = ["safe", "all", "none"], docs = "Identical Code Folding policy passed to lld (`safe`, `all`, or `none`)."),
    attr("hdrs", "list<string>", default = "[]", docs = "Header files available to own C/C++ sources."),
    attr("includes", "list<string>", default = "[]", docs = "Include directories for own C/C++ sources."),
    attr("defines", "list<string>", default = "[]", docs = "Preprocessor definitions for own C/C++ sources."),
    attr("copts", "list<string>", default = "[]", docs = "Additional compiler flags for own C/C++ sources."),
    attr("linkopts", "list<string>", default = "[]", docs = "Additional linker flags passed to the final link."),
    attr("llvm_bin_dir", "string", docs = "Optional directory containing matching `clang`, `clang++`, and `ld.lld` executables.", configurable = False),
    attr("clang", "string", docs = "Path to `clang`. Defaults to resolving inside `llvm_bin_dir` or on PATH.", configurable = False),
    attr("clangxx", "string", docs = "Path to `clang++`. Defaults to resolving inside `llvm_bin_dir` or on PATH.", configurable = False),
    attr("lld", "string", docs = "Path to `ld.lld` (or `ld64.lld` on macOS). Defaults to resolving inside `llvm_bin_dir` or on PATH.", configurable = False),
    attr("python", "string", docs = "Path to `python3` used by the deterministic LLVM IR partitioner when `ir_partitions > 1`.", configurable = False),
    attr("env", "map<string, string>", default = "{}", docs = "Environment variables passed to LLVM compile, index, backend, and link actions."),
    attr("output_name", "string", docs = "Output executable name. Defaults to the target name.", configurable = False),
    attr("args", "list<string>", default = "[]", docs = "Default arguments passed when running the executable with `struo run`.", configurable = False),
    attr("run_env", "map<string, string>", default = "{}", docs = "Environment variables set when running the executable with `struo run`.", configurable = False),
    attr("env_inherit", "list<string>", default = "[]", docs = "Host environment variable names inherited during `struo run`.", configurable = False),
]

llvm_binary = target_kind(
    docs = "Polyglot native executable linked through content-addressed LLVM IR partitioning and distributed ThinLTO across C, C++, Zig, and Rust dependencies.",
    attrs = _LLVM_BINARY_ATTRS,
    deps = [
        dep("deps", ["c_provider", "llvm_ir_provider", "native_linkable"], "C/C++, Zig, or Rust libraries providing native archives or ThinLTO LLVM bitcode units."),
        dep("srcs", ["files"], "Targets named in `srcs`, such as a `genrule`, whose files are compiled as sources or read as headers."),
    ],
    providers = ["llvm_binary", "struo_executable"],
    verbs = [
        verb("build", ["binary"]),
        verb("run", ["default"], ["binary"]),
    ],
    examples = [
        example(
            "llvm-binary-minimal",
            name = "Minimal LLVM ThinLTO binary",
            use_when = "Use this for optimized C, C++, Zig, or Rust binaries that share a distributed ThinLTO and partitioned LLVM IR cache.",
        ),
    ],
    impl = _llvm_binary_impl,
)
