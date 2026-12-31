#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Cross-platform UI copy lint gate for Hortus (macOS / Linux / Android / TUI).

Reads tools/copy-glossary.json and enforces all five UI copy gate categories
with zero external dependencies.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
import xml.etree.ElementTree as ET
from pathlib import Path
from typing import Any

GATE_CATEGORIES = (
    "glossary_and_forbidden",
    "single_point_labels",
    "punctuation_units_placeholders",
    "layout_and_shortcuts",
    "coverage_and_hygiene",
)

CN_CHAR_RE = re.compile(r"[\u4e00-\u9fff]")
CN_FULLWIDTH_PUNCT_RE = re.compile(r"[：，。「」]")
CJK_LATIN_MISSING_SPACE_RE = re.compile(
    r"([\u4e00-\u9fff][A-Za-z0-9]|[A-Za-z0-9][\u4e00-\u9fff])"
)
ELLIPSIS_BAD_RE = re.compile(r"……|\.{3,}")
ASCII_TERM_RE = re.compile(r"^[A-Za-z0-9_.+-]+(?: [A-Za-z0-9_.+-]+)*$")
SHORTCUT_HINT_RE = re.compile(r"\((?:Ctrl|Shift|Alt|Cmd|Option|Command|F\d+)\b|[⌘⌃⌥]")
PLACEHOLDER_STRIP_RE = re.compile(
    r"%(?:\d+\$)?(?:ll|l|h|hh)?(?:\.\d+)?[@dDuUxXoOfeEgGcCsSpFaA]"
    r"|\{\d+\}|\{guide\}|\{[A-Za-z_][A-Za-z0-9_]*(?::[^}]*)?\}|%%"
)
NAMED_PLACEHOLDER_RE = re.compile(r"(?<!\{)\{([A-Za-z_][A-Za-z0-9_]*)(?::[^}]*)?\}(?!\})")
EMPTY_PLACEHOLDER_RE = re.compile(r"(?<!\{)\{(?::[^}]*)?\}(?!\})")
CODE_TOKEN_STRIP_RE = re.compile(
    r"~?/[A-Za-z0-9_./-]+"
    r"|\b[a-z][a-z0-9_-]*\.[a-z]{2,5}\b"
    r"|--[a-z0-9-]+"
    r"|<[A-Za-z0-9_-]+>"
)
LOG_OR_ASSERT_LINE_RE = re.compile(
    r"\b(?:assert|precondition|assertionFailure|fatalError|NSLog|fputs|"
    r"println!|eprintln!|debug_assert!|assert_eq!|assert_ne!|panic!|"
    r"Log\.[dweiv])\s*\("
)
LEXICALIZED_COMPOUNDS = frozenset(
    {"查找替换", "导入导出", "复制粘贴", "撤销重做", "撤消重做"}
)


def load_glossary(path: Path) -> dict[str, Any]:
    with path.open("r", encoding="utf-8") as fh:
        return json.load(fh)


def add_violation(
    violations: list[dict[str, Any]],
    category: str,
    platform: str,
    key: str,
    rule: str,
    message: str,
    file: str = "",
    line: int = 0,
    locale: str = "",
) -> None:
    violations.append(
        {
            "category": category,
            "platform": platform,
            "key": key,
            "rule": rule,
            "locale": locale,
            "file": file,
            "line": line,
            "message": message,
        }
    )


def term_matches(term: str, text: str) -> bool:
    if not term or not text:
        return False
    if term == "新笔记":
        return bool(re.search(r"(?<![刷更])新笔记", text))
    if ASCII_TERM_RE.match(term):
        escaped = re.escape(term)
        return bool(re.search(rf"(?<![A-Za-z0-9_/-]){escaped}(?![A-Za-z0-9_/-])", text))
    return term in text


def is_diagnostic_key(key: str, prefixes: list[str]) -> bool:
    return any(key.startswith(prefix) or key == prefix for prefix in prefixes)


def is_single_point_candidate(
    key: str,
    zh: str,
    en: str,
    suffixes: list[str],
    menu_keys: set[str],
) -> bool:
    if key in menu_keys:
        return True
    if any(key.endswith(suffix) for suffix in suffixes):
        return True
    if key.startswith(("Menu", "SettingsPage", "SettingsGroup", "Section", "section_", "Tooltip")):
        return True
    # Short UI labels (<= 16 chars) without full-sentence punctuation
    if zh and len(zh) <= 16 and not any(p in zh for p in ("。", "？", "！", "，", "；", "\n")):
        return True
    if not zh and en and len(en) <= 24 and not any(p in en for p in (".", "?", "!", ";", "\n")):
        return True
    return False


def is_empty_state_key(key: str, zh: str) -> bool:
    if key.startswith(("Guide", "Err", "Toast")):
        return False
    low = key.lower()
    if any(tok in low for tok in ("empty", "no_notes", "no_results", "no_headings", "no_backlinks", "no_tags")):
        return True
    if low.startswith(("no ", "no_")) and len(zh) <= 18 and "。" in zh:
        return True
    if key in ("ChangesNoneInSession", "DiffNoTextChanges"):
        return True
    return False


def is_short_label_for_period(key: str, zh: str, suffixes: list[str], menu_keys: set[str]) -> bool:
    if not zh.endswith("。"):
        return False
    if is_empty_state_key(key, zh):
        # Allow multi-clause instructional hints like "打开文件夹，开始阅读。"
        if "，" in zh and not any(k in key.lower() for k in ("empty_outline", "empty_backlinks", "empty_tags")):
            return False
        if any(w in zh for w in ("请", "开始", "将在此", "从侧栏")):
            return False
        return True
    if key in menu_keys or any(key.endswith(s) for s in ("Title", "Header", "Section", "Label", "Tab", "Btn", "Page", "Group", "Switch")):
        return True
    return False


def extract_apple_placeholders(text: str) -> list[tuple[int, str]]:
    cleaned = text.replace("%%", "")
    tokens = re.findall(r"%(?:(\d+)\$)?(ll|l|h|hh|z|t|j)?([@dDuUxXoOfeEgGcCsSpFaA])", cleaned)
    indexed: list[tuple[int, str]] = []
    next_idx = 1
    for pos, length, conv in tokens:
        idx = int(pos) if pos else next_idx
        next_idx = idx + 1
        indexed.append((idx, length + conv))
    return sorted(indexed)


def extract_linux_placeholders(text: str) -> list[str]:
    return sorted(set(re.findall(r"\{\d+\}|\{guide\}", text)))


def extract_tui_placeholders(text: str) -> list[str]:
    return _extract_rust_format_placeholders(text)


def extract_android_placeholders(text: str) -> list[str]:
    cleaned = text.replace("%%", "")
    return sorted(re.findall(r"%(?:\d+\$)?(?:\.\d+)?[sdf]", cleaned))


def _skip_rust_string_or_comment(text: str, i: int) -> int:
    """If `text[i:]` starts a Rust comment, string, raw string, or char literal,
    return the index immediately after it; otherwise return `i`."""
    n = len(text)
    if i >= n:
        return i
    ch = text[i]
    # Line comment
    if ch == "/" and i + 1 < n and text[i + 1] == "/":
        j = text.find("\n", i + 2)
        return n if j == -1 else j
    # Nested block comment
    if ch == "/" and i + 1 < n and text[i + 1] == "*":
        depth = 1
        j = i + 2
        while j < n and depth > 0:
            if text.startswith("/*", j):
                depth += 1
                j += 2
            elif text.startswith("*/", j):
                depth -= 1
                j += 2
            else:
                j += 1
        return j
    # Raw string literal: r"...", r#"..."#, br"...", br#"..."#, cr"...", cr#"..."#
    is_ident_prev = i > 0 and (text[i - 1].isalnum() or text[i - 1] == "_")
    if not is_ident_prev and (
        ch == "r" or (ch in ("b", "c") and i + 1 < n and text[i + 1] == "r")
    ):
        j = i + (2 if ch in ("b", "c") else 1)
        hashes = 0
        while j < n and text[j] == "#":
            hashes += 1
            j += 1
        if j < n and text[j] == '"':
            close = '"' + ("#" * hashes)
            end = text.find(close, j + 1)
            return n if end == -1 else end + len(close)
    # Normal, byte, or C string literal
    if ch == '"' or (
        not is_ident_prev and ch in ("b", "c") and i + 1 < n and text[i + 1] == '"'
    ):
        j = i + (2 if ch in ("b", "c") else 1)
        while j < n:
            if text[j] == "\\":
                j += 2
                continue
            if text[j] == '"':
                return j + 1
            j += 1
        return n
    # Char or byte literal (ignoring Rust lifetimes like 'a / 'static)
    return _skip_rust_char_literal(text, i)


def _skip_rust_char_literal(text: str, i: int) -> int:
    n = len(text)
    if i >= n:
        return i
    ch = text[i]
    is_ident_prev = i > 0 and (text[i - 1].isalnum() or text[i - 1] == "_")
    if ch == "'" or (
        not is_ident_prev and ch == "b" and i + 1 < n and text[i + 1] == "'"
    ):
        j = i + (2 if ch == "b" else 1)
        if j < n and text[j] == "\\":
            k = j + 2
            while k < n and k <= j + 12 and text[k] != "\n":
                if text[k] == "'":
                    return k + 1
                k += 1
        elif j + 1 < n and text[j + 1] == "'" and text[j] != "\n":
            return j + 2
    return i


def strip_rust_cfg_test_blocks(text: str) -> str:
    out: list[str] = []
    i = 0
    n = len(text)
    while i < n:
        skipped = _skip_rust_string_or_comment(text, i)
        if skipped != i:
            out.append(text[i:skipped])
            i = skipped
            continue
        if text.startswith("#[cfg(test)]", i):
            j = i + len("#[cfg(test)]")
            while j < n:
                sk = _skip_rust_string_or_comment(text, j)
                if sk != j:
                    j = sk
                    continue
                if text[j] in "{;":
                    break
                j += 1
            if j < n and text[j] == ";":
                i = j + 1
                continue
            if j < n and text[j] == "{":
                depth = 1
                j += 1
                while j < n and depth > 0:
                    sk = _skip_rust_string_or_comment(text, j)
                    if sk != j:
                        j = sk
                        continue
                    ch = text[j]
                    if ch == "{":
                        depth += 1
                    elif ch == "}":
                        depth -= 1
                    j += 1
                i = j
                continue
        out.append(text[i])
        i += 1
    return "".join(out)
RUST_MOD_DECL_RE = re.compile(
    r"(?P<attrs>(?:#\s*\[(?:[^\[\]]|\[[^\[\]]*\])*\]\s*)*)"
    r"(?:pub(?:\s*\([^)]*\))?\s+)?mod\s+(?P<name>[A-Za-z_][A-Za-z0-9_]*)\s*;"
)
RUST_CFG_TEST_ATTR_RE = re.compile(r"#\s*\[\s*cfg\s*\(\s*test\s*\)\s*\]")
RUST_PATH_ATTR_RE = re.compile(r'#\s*\[\s*path\s*=\s*"([^"]+)"\s*\]')


def strip_rust_comments(text: str) -> str:
    """Remove Rust line/block comments while preserving string, raw string, and char literals."""
    out: list[str] = []
    i = 0
    n = len(text)
    while i < n:
        ch = text[i]
        if ch == "/" and i + 1 < n and text[i + 1] == "/":
            j = text.find("\n", i + 2)
            i = n if j == -1 else j
            continue
        if ch == "/" and i + 1 < n and text[i + 1] == "*":
            depth = 1
            j = i + 2
            while j < n and depth > 0:
                if text.startswith("/*", j):
                    depth += 1
                    j += 2
                elif text.startswith("*/", j):
                    depth -= 1
                    j += 2
                else:
                    j += 1
            out.append(" ")
            i = j
            continue
        skipped = _skip_rust_string_or_comment(text, i)
        if skipped != i:
            out.append(text[i:skipped])
            i = skipped
            continue
        out.append(ch)
        i += 1
    return "".join(out)


def rust_module_declarations(path: Path) -> list[tuple[str, bool, str | None]]:
    """Return (module_name, is_cfg_test, optional #[path]) for `mod name;` declarations."""
    text = strip_rust_comments(path.read_text(encoding="utf-8", errors="ignore"))
    declarations: list[tuple[str, bool, str | None]] = []
    for match in RUST_MOD_DECL_RE.finditer(text):
        attrs = match.group("attrs")
        path_match = RUST_PATH_ATTR_RE.search(attrs)
        declarations.append(
            (
                match.group("name"),
                bool(RUST_CFG_TEST_ATTR_RE.search(attrs)),
                path_match.group(1) if path_match else None,
            )
        )
    return declarations


def rust_module_child_files(
    parent: Path, name: str, path_attr: str | None
) -> list[Path]:
    if path_attr:
        return [(parent.parent / path_attr).resolve()]
    if parent.name in ("mod.rs", "lib.rs", "main.rs"):
        base = parent.parent
    else:
        base = parent.parent / parent.stem
    return [(base / f"{name}.rs").resolve(), (base / name / "mod.rs").resolve()]


def collect_rust_production_files(src_root: Path) -> list[Path]:
    """Collect Rust files under `src_root`, excluding modules mounted only by `#[cfg(test)]`."""
    files = sorted(src_root.rglob("*.rs"))
    known = {f.resolve() for f in files}
    incoming: dict[Path, list[tuple[Path, bool]]] = {}
    for f in files:
        parent = f.resolve()
        for name, is_test, path_attr in rust_module_declarations(f):
            for child in rust_module_child_files(f, name, path_attr):
                if child in known:
                    incoming.setdefault(child, []).append((parent, is_test))
    test_only: set[Path] = set()
    changed = True
    while changed:
        changed = False
        for f in files:
            resolved = f.resolve()
            if resolved in test_only:
                continue
            edges = incoming.get(resolved, [])
            if edges and all(
                is_test or parent in test_only for parent, is_test in edges
            ):
                test_only.add(resolved)
                changed = True
    return [f for f in files if f.resolve() not in test_only]


def scan_source_string_literals(path: Path, lang: str) -> list[tuple[int, str, str]]:
    """Return (line_no, literal_text, raw_line) for string literals outside comments/tests."""
    text = path.read_text(encoding="utf-8", errors="ignore")
    if lang == "rust":
        text = strip_rust_cfg_test_blocks(text)
    raw_lines = text.splitlines()
    results: list[tuple[int, str, str]] = []
    i = 0
    n = len(text)
    lineno = 1

    def raw_line_at(ln: int) -> str:
        return raw_lines[ln - 1] if 1 <= ln <= len(raw_lines) else ""

    while i < n:
        ch = text[i]
        if ch == "\n":
            lineno += 1
            i += 1
            continue
        # Line comment `//...`
        if ch == "/" and i + 1 < n and text[i + 1] == "/":
            j = text.find("\n", i + 2)
            if j == -1:
                break
            lineno += 1
            i = j + 1
            continue
        # Block comment `/* ... */` (nested for Rust/Swift/Kotlin safety)
        if ch == "/" and i + 1 < n and text[i + 1] == "*":
            depth = 1
            j = i + 2
            while j < n and depth > 0:
                if text[j] == "\n":
                    lineno += 1
                    j += 1
                elif text.startswith("/*", j):
                    depth += 1
                    j += 2
                elif text.startswith("*/", j):
                    depth -= 1
                    j += 2
                else:
                    j += 1
            i = j
            continue
        # Rust raw string literal: r"...", r#"..."#, br"...", br#"..."#, cr"...", cr#"..."#
        is_ident_prev = i > 0 and (text[i - 1].isalnum() or text[i - 1] == "_")
        if (
            lang == "rust"
            and not is_ident_prev
            and (ch == "r" or (ch in ("b", "c") and i + 1 < n and text[i + 1] == "r"))
        ):
            j = i + (2 if ch in ("b", "c") else 1)
            hashes = 0
            while j < n and text[j] == "#":
                hashes += 1
                j += 1
            if j < n and text[j] == '"':
                start_ln = lineno
                close = '"' + ("#" * hashes)
                end = text.find(close, j + 1)
                if end == -1:
                    break
                lit = text[j + 1 : end]
                results.append((start_ln, lit, raw_line_at(start_ln)))
                lineno += lit.count("\n")
                i = end + len(close)
                continue
        # Swift extended/raw and multiline string literals: #"..."#, #"""..."""#, """..."""
        if lang == "swift" and (ch == "#" or text.startswith('"""', i)):
            j = i
            hashes = 0
            while j < n and text[j] == "#":
                hashes += 1
                j += 1
            if text.startswith('"""', j):
                start_ln = lineno
                open_end = j + 3
                close = '"""' + ("#" * hashes)
                if hashes > 0:
                    end = text.find(close, open_end)
                    if end == -1:
                        break
                else:
                    k = open_end
                    end = -1
                    while k < n:
                        if text[k] == "\\":
                            if k + 1 < n and text[k + 1] == "\n":
                                lineno += 1
                            k += 2
                            continue
                        if text.startswith('"""', k):
                            end = k
                            break
                        if text[k] == "\n":
                            lineno += 1
                        k += 1
                    if end == -1:
                        break
                lit = text[open_end:end]
                results.append((start_ln, lit, raw_line_at(start_ln)))
                if hashes > 0:
                    lineno += lit.count("\n")
                i = end + len(close)
                continue
            if hashes > 0 and j < n and text[j] == '"':
                start_ln = lineno
                close = '"' + ("#" * hashes)
                end = text.find(close, j + 1)
                if end == -1:
                    break
                lit = text[j + 1 : end]
                results.append((start_ln, lit, raw_line_at(start_ln)))
                lineno += lit.count("\n")
                i = end + len(close)
                continue
        # Char or byte literal (ignoring Rust lifetimes like 'a / 'static)
        if lang == "rust":
            after_char = _skip_rust_char_literal(text, i)
            if after_char != i:
                lineno += text[i:after_char].count("\n")
                i = after_char
                continue
        elif ch == "'":
            j = i + 1
            if j < n and text[j] == "\\":
                k = j + 2
                while k < n and k <= j + 12 and text[k] != "\n":
                    if text[k] == "'":
                        i = k + 1
                        break
                    k += 1
                else:
                    i += 1
                continue
            if j + 1 < n and text[j + 1] == "'" and text[j] != "\n":
                i = j + 2
                continue
        # Normal, byte, or C double-quoted string literal
        if ch == '"' or (
            lang == "rust"
            and not is_ident_prev
            and ch in ("b", "c")
            and i + 1 < n
            and text[i + 1] == '"'
        ):
            start_ln = lineno
            prefix_len = 2 if (lang == "rust" and ch in ("b", "c")) else 1
            j = i + prefix_len
            while j < n:
                if text[j] == "\\":
                    if j + 1 < n and text[j + 1] == "\n":
                        lineno += 1
                    j += 2
                    continue
                if text[j] == "\n":
                    lineno += 1
                if text[j] == '"':
                    results.append((start_ln, text[i + prefix_len : j], raw_line_at(start_ln)))
                    i = j + 1
                    break
                j += 1
            else:
                break
            continue
        i += 1
    return results


def validate_glossary_schema(glossary: dict[str, Any], violations: list[dict[str, Any]]) -> None:
    required_keys = (
        "preferred",
        "forbidden",
        "single_point_label_patterns",
        "single_point_key_suffixes",
        "single_point_allowlist",
        "diagnostic_scope_prefixes",
        "diagnostic_terms",
        "platform_exceptions",
        "forbidden_directions",
        "key_allowlists",
    )
    for req in required_keys:
        if req not in glossary:
            add_violation(
                violations,
                "glossary_and_forbidden",
                "glossary",
                req,
                "schema.missing_field",
                f"tools/copy-glossary.json missing required field '{req}'",
                file="tools/copy-glossary.json",
            )
    for map_name in ("single_point_allowlist", "key_allowlists", "source_hardcoded_cn_allowlist"):
        mapping = glossary.get(map_name, {})
        if not isinstance(mapping, dict):
            add_violation(
                violations,
                "glossary_and_forbidden",
                "glossary",
                map_name,
                "schema.invalid_allowlist",
                f"{map_name} must be a JSON object mapping key -> reason string",
                file="tools/copy-glossary.json",
            )
            continue
        for k, reason in mapping.items():
            if not isinstance(reason, str) or not reason.strip():
                add_violation(
                    violations,
                    "glossary_and_forbidden",
                    "glossary",
                    k,
                    "schema.empty_allowlist_reason",
                    f"{map_name}['{k}'] must have a non-empty reason string",
                    file="tools/copy-glossary.json",
                )


def check_entry(
    platform: str,
    file_rel: str,
    key: str,
    en: str,
    zh: str,
    glossary: dict[str, Any],
    menu_keys: set[str],
    placeholder_kind: str,
    violations: list[dict[str, Any]],
) -> None:
    key_allowlists: dict[str, str] = glossary.get("key_allowlists", {})
    sp_allowlist: dict[str, str] = glossary.get("single_point_allowlist", {})
    diag_prefixes: list[str] = glossary.get("diagnostic_scope_prefixes", [])
    diag_terms: list[str] = glossary.get("diagnostic_terms", [])
    sp_patterns: list[str] = glossary.get("single_point_label_patterns", [])
    sp_suffixes: list[str] = glossary.get("single_point_key_suffixes", [])
    forbidden_dirs: list[str] = glossary.get("forbidden_directions", [])

    key_is_allowlisted = key in key_allowlists
    key_is_diag = is_diagnostic_key(key, diag_prefixes)

    # 5. Non-empty check (coverage_and_hygiene)
    if not en.strip():
        add_violation(
            violations,
            "coverage_and_hygiene",
            platform,
            key,
            "empty_translation",
            "Missing or empty English translation",
            file=file_rel,
            locale="en",
        )
    if not zh.strip():
        add_violation(
            violations,
            "coverage_and_hygiene",
            platform,
            key,
            "empty_translation",
            "Missing or empty zh-Hans translation",
            file=file_rel,
            locale="zh-Hans",
        )

    # 1. Glossary & forbidden terms
    preferred_zh: dict[str, list[str]] = {}
    for pref, bads in glossary.get("preferred", {}).items():
        preferred_zh.setdefault(pref, []).extend(bads)
    for pref, bads in glossary.get("ui_preferred_zh", {}).items():
        preferred_zh.setdefault(pref, []).extend(bads)

    for pref, bads in preferred_zh.items():
        for bad in dict.fromkeys(bads):
            if not key_is_allowlisted and term_matches(bad, zh):
                add_violation(
                    violations,
                    "glossary_and_forbidden",
                    platform,
                    key,
                    "preferred_term",
                    f"Deprecated term '{bad}' in zh-Hans ('{zh}'); use '{pref}'",
                    file=file_rel,
                    locale="zh-Hans",
                )

    forbidden_zh = list(dict.fromkeys(glossary.get("forbidden", []) + glossary.get("ui_forbidden_zh", [])))
    for word in forbidden_zh:
        if not key_is_allowlisted and term_matches(word, zh):
            add_violation(
                violations,
                "glossary_and_forbidden",
                platform,
                key,
                "forbidden_term",
                f"Forbidden term '{word}' in zh-Hans ('{zh}')",
                file=file_rel,
                locale="zh-Hans",
            )

    forbidden_en = list(dict.fromkeys(glossary.get("ui_forbidden_en", [])))
    for word in forbidden_en:
        if not key_is_allowlisted and term_matches(word, en):
            add_violation(
                violations,
                "glossary_and_forbidden",
                platform,
                key,
                "forbidden_term",
                f"Forbidden term '{word}' in en ('{en}')",
                file=file_rel,
                locale="en",
            )

    # Cross-platform exception exclusivity
    platform_exceptions: dict[str, list[str]] = glossary.get("platform_exceptions", {})
    if not key_is_allowlisted and isinstance(platform_exceptions, dict):
        for owner_plat, terms in platform_exceptions.items():
            if owner_plat == platform or not isinstance(terms, list):
                continue
            for pterm in terms:
                if not isinstance(pterm, str) or not pterm:
                    continue
                hit = (zh.strip() == pterm) if len(pterm) == 1 else term_matches(pterm, zh)
                if hit:
                    add_violation(
                        violations,
                        "glossary_and_forbidden",
                        platform,
                        key,
                        "platform_exception_leak",
                        f"Platform-exclusive term '{pterm}' (owned by {owner_plat}) used on {platform} ('{zh}')",
                        file=file_rel,
                        locale="zh-Hans",
                    )

    # Diagnostic terms strictly restricted to diagnostic scope or explicit key_allowlists
    if not key_is_diag and not key_is_allowlisted:
        for dterm in diag_terms:
            if term_matches(dterm, zh):
                add_violation(
                    violations,
                    "glossary_and_forbidden",
                    platform,
                    key,
                    "diagnostic_term_leak",
                    f"Diagnostic term '{dterm}' outside diagnostic scope in zh-Hans ('{zh}')",
                    file=file_rel,
                    locale="zh-Hans",
                )
            if ASCII_TERM_RE.match(dterm) and term_matches(dterm, en):
                add_violation(
                    violations,
                    "glossary_and_forbidden",
                    platform,
                    key,
                    "diagnostic_term_leak",
                    f"Diagnostic term '{dterm}' outside diagnostic scope in en ('{en}')",
                    file=file_rel,
                    locale="en",
                )

    # 2. Single-point labels
    if key not in sp_allowlist and is_single_point_candidate(key, zh, en, sp_suffixes, menu_keys):
        if zh not in LEXICALIZED_COMPOUNDS:
            for pat in sp_patterns:
                if pat in zh:
                    add_violation(
                        violations,
                        "single_point_labels",
                        platform,
                        key,
                        "compound_label",
                        f"Single-point label contains conjunction '{pat}' in zh-Hans ('{zh}')",
                        file=file_rel,
                        locale="zh-Hans",
                    )
                    break
        if len(en) <= 34 or key in menu_keys or key.startswith(("Menu", "SettingsPage", "SettingsGroup", "Tooltip")):
            for en_pat in (" & ", " / "):
                if en_pat in en and en_pat in sp_patterns:
                    add_violation(
                        violations,
                        "single_point_labels",
                        platform,
                        key,
                        "compound_label",
                        f"Single-point label contains conjunction '{en_pat}' in en ('{en}')",
                        file=file_rel,
                        locale="en",
                    )
                    break

    # 3. Punctuation, spacing, units, and placeholders
    if not key_is_allowlisted and CN_FULLWIDTH_PUNCT_RE.search(en):
        add_violation(
            violations,
            "punctuation_units_placeholders",
            platform,
            key,
            "en_fullwidth_punctuation",
            f"Chinese fullwidth punctuation found in en ('{en}')",
            file=file_rel,
            locale="en",
        )
    if "“" in zh or "”" in zh:
        add_violation(
            violations,
            "punctuation_units_placeholders",
            platform,
            key,
            "chinese_curly_quote",
            f"Chinese curly quotes found in zh-Hans ('{zh}'); use 「」",
            file=file_rel,
            locale="zh-Hans",
        )
    for loc, txt in (("en", en), ("zh-Hans", zh)):
        m_ell = ELLIPSIS_BAD_RE.search(txt)
        if m_ell:
            add_violation(
                violations,
                "punctuation_units_placeholders",
                platform,
                key,
                "bad_ellipsis",
                f"Non-standard ellipsis '{m_ell.group(0)}' in {loc} ('{txt}'); use '…'",
                file=file_rel,
                locale=loc,
            )
    if is_short_label_for_period(key, zh, sp_suffixes, menu_keys):
        add_violation(
            violations,
            "punctuation_units_placeholders",
            platform,
            key,
            "trailing_period",
            f"Short label or empty state must not end with '。' ('{zh}')",
            file=file_rel,
            locale="zh-Hans",
        )

    for unit in ("KiB", "MiB", "磅"):
        if term_matches(unit, zh):
            add_violation(
                violations,
                "punctuation_units_placeholders",
                platform,
                key,
                "forbidden_unit",
                f"Non-standard unit '{unit}' in zh-Hans ('{zh}')",
                file=file_rel,
                locale="zh-Hans",
            )
        if unit != "磅" and term_matches(unit, en):
            add_violation(
                violations,
                "punctuation_units_placeholders",
                platform,
                key,
                "forbidden_unit",
                f"Non-standard unit '{unit}' in en ('{en}')",
                file=file_rel,
                locale="en",
            )

    # CJK-Latin / CJK-digit spacing check
    zh_for_space = PLACEHOLDER_STRIP_RE.sub(" ", zh)
    zh_for_space = CODE_TOKEN_STRIP_RE.sub(" ", zh_for_space)
    m_space = CJK_LATIN_MISSING_SPACE_RE.search(zh_for_space)
    if m_space:
        add_violation(
            violations,
            "punctuation_units_placeholders",
            platform,
            key,
            "cjk_latin_spacing",
            f"Missing space between CJK and Latin/digit at '{m_space.group(0)}' in zh-Hans ('{zh}')",
            file=file_rel,
            locale="zh-Hans",
        )

    # Placeholder parity
    if placeholder_kind == "apple":
        pe, pz = extract_apple_placeholders(en), extract_apple_placeholders(zh)
    elif placeholder_kind == "linux":
        pe, pz = extract_linux_placeholders(en), extract_linux_placeholders(zh)
    elif placeholder_kind == "tui":
        pe, pz = extract_tui_placeholders(en), extract_tui_placeholders(zh)
    else:
        pe, pz = extract_android_placeholders(en), extract_android_placeholders(zh)
    if pe != pz:
        add_violation(
            violations,
            "punctuation_units_placeholders",
            platform,
            key,
            "placeholder_mismatch",
            f"Placeholder mismatch: en={pe} vs zh-Hans={pz}",
            file=file_rel,
            locale="en/zh-Hans",
        )

    # 4. Layout directions & native menu shortcuts
    for direction in forbidden_dirs:
        if direction in zh:
            add_violation(
                violations,
                "layout_and_shortcuts",
                platform,
                key,
                "forbidden_direction",
                f"Layout-coupled spatial direction '{direction}' in zh-Hans ('{zh}')",
                file=file_rel,
                locale="zh-Hans",
            )
    if key in menu_keys:
        for loc, txt in (("en", en), ("zh-Hans", zh)):
            if SHORTCUT_HINT_RE.search(txt):
                add_violation(
                    violations,
                    "layout_and_shortcuts",
                    platform,
                    key,
                    "menu_handwritten_shortcut",
                    f"Handwritten shortcut in native menu key ({loc}: '{txt}')",
                    file=file_rel,
                    locale=loc,
                )


def check_hardcoded_cn_in_sources(
    root: Path,
    platform: str,
    files: list[Path],
    lang: str,
    glossary: dict[str, Any],
    violations: list[dict[str, Any]],
) -> int:
    allowlist: dict[str, str] = glossary.get("source_hardcoded_cn_allowlist", {})
    scanned = 0
    for fpath in files:
        rel = fpath.relative_to(root).as_posix()
        if rel in allowlist:
            continue
        scanned += 1
        for lineno, literal, raw_line in scan_source_string_literals(fpath, lang):
            if not CN_CHAR_RE.search(literal):
                continue
            if LOG_OR_ASSERT_LINE_RE.search(raw_line):
                continue
            add_violation(
                violations,
                "coverage_and_hygiene",
                platform,
                f"{rel}:{lineno}",
                "hardcoded_cn_ui_string",
                f"Hardcoded Chinese string in production source: {literal!r}",
                file=rel,
                line=lineno,
                locale="zh-Hans",
            )
    return scanned


def extract_macos_menu_keys(app_swift: Path) -> set[str]:
    menu_keys: set[str] = set()
    if not app_swift.is_file():
        return menu_keys
    text = app_swift.read_text(encoding="utf-8")
    # Capture strings used inside CommandGroup / CommandMenu blocks in App.swift
    in_commands = False
    depth = 0
    for line in text.splitlines():
        if "CommandGroup(" in line or "CommandMenu(" in line:
            in_commands = True
        if in_commands:
            depth += line.count("{") - line.count("}")
            for m in re.finditer(r'(?:Button|Menu|CommandMenu)\(\s*(?:L10n\.string\()?"((?:[^"\\]|\\.)*)"', line):
                menu_keys.add(m.group(1))
            if depth <= 0:
                in_commands = False
                depth = 0
    return menu_keys


def check_macos(
    root: Path, glossary: dict[str, Any], violations: list[dict[str, Any]]
) -> dict[str, Any]:
    xc_path = root / "apps/macos/Localizable.xcstrings"
    data = json.loads(xc_path.read_text(encoding="utf-8"))
    strings: dict[str, Any] = data.get("strings", {})
    menu_keys = extract_macos_menu_keys(root / "apps/macos/Sources/Hortus/App.swift")

    # Build reference corpus across macOS prod and shared HortusApple
    ref_dirs = [
        root / "apps/macos/Sources",
        root / "apps/apple/Sources",
    ]
    ref_corpus_parts: list[str] = []
    for d in ref_dirs:
        if d.is_dir():
            for f in sorted(d.rglob("*.swift")):
                ref_corpus_parts.append(f.read_text(encoding="utf-8", errors="ignore"))
    ref_corpus = "\n".join(ref_corpus_parts)

    key_allowlists: dict[str, str] = glossary.get("key_allowlists", {})
    rel_xc = "apps/macos/Localizable.xcstrings"

    for key, meta in sorted(strings.items()):
        locs = meta.get("localizations", {})
        en = locs.get("en", {}).get("stringUnit", {}).get("value", key)
        zh = locs.get("zh-Hans", {}).get("stringUnit", {}).get("value", "")
        check_entry(
            "macos", rel_xc, key, en, zh, glossary, menu_keys, "apple", violations
        )
        escaped = key.replace("\\", "\\\\").replace('"', '\\"').replace("\n", "\\n")
        if key not in key_allowlists and f'"{escaped}"' not in ref_corpus and f'"{key}"' not in ref_corpus:
            add_violation(
                violations,
                "coverage_and_hygiene",
                "macos",
                key,
                "dead_l10n_key",
                f"Unreferenced macOS localization key: {key!r}",
                file=rel_xc,
            )

    mac_prod_files = [
        f
        for f in sorted((root / "apps/macos/Sources").rglob("*.swift"))
        if not f.name.endswith("Inspection.swift")
    ]
    scanned_sources = check_hardcoded_cn_in_sources(
        root, "macos", mac_prod_files, "swift", glossary, violations
    )
    return {
        "l10n_keys_checked": len(strings),
        "menu_keys_detected": len(menu_keys),
        "source_files_scanned": scanned_sources,
    }


def parse_linux_i18n(i18n_path: Path) -> tuple[list[str], list[tuple[str, str, str]], list[str]]:
    text = i18n_path.read_text(encoding="utf-8")
    enum_match = re.search(r"pub enum Key \{(.*?)\n\}", text, re.S)
    if not enum_match:
        raise ValueError(f"Could not find `pub enum Key` in {i18n_path}")
    enum_body = enum_match.group(1)
    all_keys: list[str] = []
    excluded_automation: list[str] = []
    prev_is_auto = False
    for line in enum_body.splitlines():
        stripped = line.strip()
        if '#[cfg(feature = "automation")]' in stripped:
            prev_is_auto = True
            continue
        m = re.match(r"^([A-Z][A-Za-z0-9_]+)\s*,", stripped)
        if m:
            if prev_is_auto:
                excluded_automation.append(m.group(1))
                prev_is_auto = False
            else:
                all_keys.append(m.group(1))
        elif stripped and not stripped.startswith("//"):
            prev_is_auto = False

    pair_start = text.index("fn pair(key: Key)")
    pair_end = text.index("pub fn localize_core_error_for", pair_start)
    pair_body = text[pair_start:pair_end]

    entry_re = re.compile(
        r'(?:#\[cfg\(feature\s*=\s*"automation"\)\]\s*)?'
        r'Key::([A-Za-z0-9_]+)\s*=>\s*(?:\{\s*)?\(\s*'
        r'"((?:[^"\\]|\\.)*)"\s*,\s*"((?:[^"\\]|\\.)*)"\s*,?\s*\)',
        re.S,
    )
    entries: list[tuple[str, str, str]] = []
    auto_set = set(excluded_automation)
    for m in entry_re.finditer(pair_body):
        k, en_raw, zh_raw = m.group(1), m.group(2), m.group(3)
        if k in auto_set:
            continue
        en = en_raw.replace("\\n", "\n").replace('\\"', '"')
        zh = zh_raw.replace("\\n", "\n").replace('\\"', '"')
        entries.append((k, en, zh))
    return all_keys, entries, excluded_automation


def check_linux(
    root: Path, glossary: dict[str, Any], violations: list[dict[str, Any]]
) -> dict[str, Any]:
    i18n_path = root / "apps/linux/src/i18n.rs"
    rel_i18n = "apps/linux/src/i18n.rs"
    all_keys, entries, excluded_auto = parse_linux_i18n(i18n_path)
    menu_keys = {k for k, _, _ in entries if k.startswith("Menu")}

    for key, en, zh in entries:
        check_entry(
            "linux", rel_i18n, key, en, zh, glossary, menu_keys, "linux", violations
        )

    # Dead key check across production Rust source files
    prod_parts: list[str] = []
    prod_files: list[Path] = []
    for f in collect_rust_production_files(root / "apps/linux/src"):
        rel_parts = f.relative_to(root / "apps/linux/src").parts
        if rel_parts[0] == "automation":
            continue
        txt = f.read_text(encoding="utf-8", errors="ignore")
        if f.name == "i18n.rs":
            m = re.search(r"pub fn localize_core_error_for.*?(?=#\[cfg\(test\)\])", txt, re.S)
            if m:
                prod_parts.append(m.group(0))
            continue
        prod_parts.append(strip_rust_cfg_test_blocks(txt))
        prod_files.append(f)

    prod_corpus = "\n".join(prod_parts)
    key_allowlists: dict[str, str] = glossary.get("key_allowlists", {})
    for key in all_keys:
        if key not in key_allowlists and not re.search(rf"\bKey::{re.escape(key)}\b", prod_corpus):
            add_violation(
                violations,
                "coverage_and_hygiene",
                "linux",
                key,
                "dead_l10n_key",
                f"Unreferenced Linux i18n Key::{key}",
                file=rel_i18n,
            )

    scanned_sources = check_hardcoded_cn_in_sources(
        root, "linux", prod_files, "rust", glossary, violations
    )
    return {
        "l10n_keys_checked": len(entries),
        "excluded_automation_keys": excluded_auto,
        "source_files_scanned": scanned_sources,
    }


def parse_android_strings(xml_path: Path) -> dict[str, str]:
    tree = ET.parse(xml_path)
    result: dict[str, str] = {}
    for el in tree.getroot().findall("string"):
        name = el.attrib.get("name", "")
        if name:
            result[name] = (el.text or "").replace("\\'", "'").replace('\\"', '"')
    return result


def check_android(
    root: Path, glossary: dict[str, Any], violations: list[dict[str, Any]]
) -> dict[str, Any]:
    en_path = root / "apps/android/app/src/main/res/values/strings.xml"
    zh_path = root / "apps/android/app/src/main/res/values-zh-rCN/strings.xml"
    rel_zh = "apps/android/app/src/main/res/values-zh-rCN/strings.xml"

    en_map = parse_android_strings(en_path)
    zh_map = parse_android_strings(zh_path)

    for missing in sorted(set(en_map) - set(zh_map)):
        add_violation(
            violations,
            "coverage_and_hygiene",
            "android",
            missing,
            "missing_locale_key",
            f"Key '{missing}' present in values/strings.xml but missing from values-zh-rCN/strings.xml",
            file=rel_zh,
            locale="zh-Hans",
        )
    for extra in sorted(set(zh_map) - set(en_map)):
        add_violation(
            violations,
            "coverage_and_hygiene",
            "android",
            extra,
            "extra_locale_key",
            f"Key '{extra}' present in values-zh-rCN/strings.xml but missing from values/strings.xml",
            file=rel_zh,
            locale="zh-Hans",
        )

    for key in sorted(set(en_map) & set(zh_map)):
        check_entry(
            "android", rel_zh, key, en_map[key], zh_map[key], glossary, set(), "android", violations
        )

    main_dir = root / "apps/android/app/src/main"
    ref_parts: list[str] = []
    source_files: list[Path] = []
    for f in sorted(main_dir.rglob("*")):
        if not f.is_file():
            continue
        if f.suffix in (".kt", ".java"):
            source_files.append(f)
            ref_parts.append(f.read_text(encoding="utf-8", errors="ignore"))
        elif f.suffix == ".xml" and f.name != "strings.xml":
            ref_parts.append(f.read_text(encoding="utf-8", errors="ignore"))
    ref_corpus = "\n".join(ref_parts)

    key_allowlists: dict[str, str] = glossary.get("key_allowlists", {})
    for key in sorted(en_map):
        if key in key_allowlists:
            continue
        pat_r = rf"\bR\.string\.{re.escape(key)}\b"
        pat_xml = rf"@string/{re.escape(key)}(?![A-Za-z0-9_])"
        if not re.search(pat_r, ref_corpus) and not re.search(pat_xml, ref_corpus):
            add_violation(
                violations,
                "coverage_and_hygiene",
                "android",
                key,
                "dead_l10n_key",
                f"Unreferenced Android string resource '{key}'",
                file="apps/android/app/src/main/res/values/strings.xml",
            )

    scanned_sources = check_hardcoded_cn_in_sources(
        root, "android", source_files, "kotlin", glossary, violations
    )
    return {
        "l10n_keys_checked": len(en_map),
        "source_files_scanned": scanned_sources,
    }


def parse_tui_i18n(i18n_path: Path) -> tuple[list[str], list[tuple[str, str, str]]]:
    text = i18n_path.read_text(encoding="utf-8")
    enum_match = re.search(r"pub enum Key \{(.*?)\n\}", text, re.S)
    if not enum_match:
        raise ValueError(f"Could not find `pub enum Key` in {i18n_path}")
    all_keys = re.findall(r"^\s*([A-Z][A-Za-z0-9_]+)\s*,", enum_match.group(1), re.M)

    tr_start = text.index("pub fn tr(")
    tr_end = text.index("\n}", tr_start) + 2
    tr_body = text[tr_start:tr_end]

    arm_re = re.compile(
        r"\(\s*Lang::(En|Zh)\s*,\s*Key::([A-Za-z0-9_]+)\s*\)\s*=>\s*(?:\{\s*)?\"((?:[^\"\\]|\\.)*)\"",
        re.S,
    )
    en_map: dict[str, str] = {}
    zh_map: dict[str, str] = {}
    for m in arm_re.finditer(tr_body):
        lang, key, raw = m.group(1), m.group(2), m.group(3)
        val = raw.replace("\\n", "\n").replace('\\"', '"')
        if lang == "En":
            en_map[key] = val
        else:
            zh_map[key] = val

    entries: list[tuple[str, str, str]] = []
    for key in all_keys:
        entries.append((key, en_map.get(key, ""), zh_map.get(key, "")))
    return all_keys, entries


def check_tui(
    root: Path, glossary: dict[str, Any], violations: list[dict[str, Any]]
) -> dict[str, Any]:
    i18n_path = root / "crates/hortus-tui/src/i18n.rs"
    rel_i18n = "crates/hortus-tui/src/i18n.rs"
    all_keys, entries = parse_tui_i18n(i18n_path)

    for key, en, zh in entries:
        check_entry(
            "tui", rel_i18n, key, en, zh, glossary, set(), "tui", violations
        )

    prod_parts: list[str] = []
    prod_files: list[Path] = []
    helper_sources: list[tuple[str, str, int, str]] = []
    for f in collect_rust_production_files(root / "crates/hortus-tui/src"):
        if f.name == "dump.rs":
            continue
        txt = f.read_text(encoding="utf-8", errors="ignore")
        rel_f = f.relative_to(root).as_posix()
        if f.name == "i18n.rs":
            stripped = strip_rust_cfg_test_blocks(txt)
            tr_start = stripped.find("pub fn tr(")
            if tr_start != -1:
                tr_end = stripped.find("\n}", tr_start)
                if tr_end != -1:
                    tail = stripped[tr_end + 2 :]
                    prod_parts.append(tail)
                    helper_sources.append((rel_f, tail, tr_end + 2, stripped))
            continue
        if f.name == "i18n_format.rs":
            stripped = strip_rust_cfg_test_blocks(txt)
            prod_parts.append(stripped)
            helper_sources.append((rel_f, stripped, 0, stripped))
            continue
        prod_parts.append(strip_rust_cfg_test_blocks(txt))
        prod_files.append(f)

    prod_corpus = "\n".join(prod_parts)
    other_corpus_parts: list[str] = []
    for f in collect_rust_production_files(root / "crates/hortus-tui/src"):
        if f.name in ("i18n.rs", "i18n_format.rs", "dump.rs"):
            continue
        other_corpus_parts.append(
            strip_rust_cfg_test_blocks(f.read_text(encoding="utf-8", errors="ignore"))
        )
    other_corpus = "\n".join(other_corpus_parts)

    for rel_f, tail, tail_offset, full_stripped in helper_sources:
        check_tui_i18n_helpers(
            rel_f,
            tail,
            tail_offset,
            full_stripped,
            glossary,
            other_corpus + "\n" + prod_corpus,
            violations,
        )

    key_allowlists: dict[str, str] = glossary.get("key_allowlists", {})
    for key in all_keys:
        if key not in key_allowlists and not re.search(rf"\bKey::{re.escape(key)}\b", prod_corpus):
            add_violation(
                violations,
                "coverage_and_hygiene",
                "tui",
                key,
                "dead_l10n_key",
                f"Unreferenced TUI i18n Key::{key}",
                file=rel_i18n,
            )

    scanned_sources = check_hardcoded_cn_in_sources(
        root, "tui", prod_files, "rust", glossary, violations
    )
    return {
        "l10n_keys_checked": len(entries),
        "source_files_scanned": scanned_sources,
    }


def _extract_rust_format_placeholders(lit: str) -> list[str]:
    named = NAMED_PLACEHOLDER_RE.findall(lit)
    empty_count = len(EMPTY_PLACEHOLDER_RE.findall(lit))
    return sorted(named + ["{}"] * empty_count)


def _iter_rust_string_literals(code: str) -> list[str]:
    """Extract double-quoted string literal contents from comment-stripped Rust code."""
    lits: list[str] = []
    i = 0
    n = len(code)
    while i < n:
        ch = code[i]
        is_ident_prev = i > 0 and (code[i - 1].isalnum() or code[i - 1] == "_")
        if not is_ident_prev and (
            ch == "r" or (ch in ("b", "c") and i + 1 < n and code[i + 1] == "r")
        ):
            j = i + (2 if ch in ("b", "c") else 1)
            hashes = 0
            while j < n and code[j] == "#":
                hashes += 1
                j += 1
            if j < n and code[j] == '"':
                close = '"' + ("#" * hashes)
                end = code.find(close, j + 1)
                if end != -1:
                    lits.append(code[j + 1 : end])
                    i = end + len(close)
                    continue
        after_char = _skip_rust_char_literal(code, i)
        if after_char != i:
            i = after_char
            continue
        if ch == '"' or (
            not is_ident_prev and ch in ("b", "c") and i + 1 < n and code[i + 1] == '"'
        ):
            prefix_len = 2 if ch in ("b", "c") else 1
            j = i + prefix_len
            while j < n:
                if code[j] == "\\":
                    j += 2
                    continue
                if code[j] == '"':
                    lits.append(code[i + prefix_len : j])
                    i = j + 1
                    break
                j += 1
            else:
                break
            continue
        i += 1
    return lits


def _check_helper_literal(
    rel_file: str,
    lineno: int,
    fn_name: str,
    lit: str,
    in_zh_arm: bool,
    glossary: dict[str, Any],
    violations: list[dict[str, Any]],
) -> None:
    key = f"{fn_name}:{lineno}"
    key_allowlists: dict[str, str] = glossary.get("key_allowlists", {})
    if fn_name in key_allowlists:
        return
    diag_prefixes: list[str] = glossary.get("diagnostic_scope_prefixes", [])
    diag_terms: list[str] = glossary.get("diagnostic_terms", [])
    forbidden_dirs: list[str] = glossary.get("forbidden_directions", [])
    is_diag = is_diagnostic_key(fn_name, diag_prefixes)

    m_ell = ELLIPSIS_BAD_RE.search(lit)
    if m_ell:
        add_violation(
            violations,
            "punctuation_units_placeholders",
            "tui",
            key,
            "bad_ellipsis",
            f"Non-standard ellipsis '{m_ell.group(0)}' in {fn_name} ({lit!r}); use '…'",
            file=rel_file,
            line=lineno,
            locale="zh-Hans" if in_zh_arm else "en",
        )

    if not in_zh_arm:
        if CN_FULLWIDTH_PUNCT_RE.search(lit):
            add_violation(
                violations,
                "punctuation_units_placeholders",
                "tui",
                key,
                "en_fullwidth_punctuation",
                f"Chinese fullwidth punctuation in i18n helper outside Lang::Zh: {lit!r}",
                file=rel_file,
                line=lineno,
                locale="en",
            )
        elif CN_CHAR_RE.search(lit):
            add_violation(
                violations,
                "coverage_and_hygiene",
                "tui",
                key,
                "hardcoded_cn_ui_string",
                f"Hardcoded Chinese string in i18n helper outside Lang::Zh: {lit!r}",
                file=rel_file,
                line=lineno,
                locale="zh-Hans",
            )
        for word in dict.fromkeys(glossary.get("ui_forbidden_en", [])):
            if term_matches(word, lit):
                add_violation(
                    violations,
                    "glossary_and_forbidden",
                    "tui",
                    key,
                    "forbidden_term",
                    f"Forbidden term '{word}' in en helper {fn_name} ({lit!r})",
                    file=rel_file,
                    line=lineno,
                    locale="en",
                )
        for unit in ("KiB", "MiB"):
            if term_matches(unit, lit):
                add_violation(
                    violations,
                    "punctuation_units_placeholders",
                    "tui",
                    key,
                    "forbidden_unit",
                    f"Non-standard unit '{unit}' in en helper {fn_name} ({lit!r})",
                    file=rel_file,
                    line=lineno,
                    locale="en",
                )
        if not is_diag:
            for dterm in diag_terms:
                if ASCII_TERM_RE.match(dterm) and term_matches(dterm, lit):
                    add_violation(
                        violations,
                        "glossary_and_forbidden",
                        "tui",
                        key,
                        "diagnostic_term_leak",
                        f"Diagnostic term '{dterm}' outside diagnostic scope in {fn_name} ({lit!r})",
                        file=rel_file,
                        line=lineno,
                        locale="en",
                    )
        return

    # `Lang::Zh` arm checks
    preferred_zh: dict[str, list[str]] = {}
    for pref, bads in glossary.get("preferred", {}).items():
        preferred_zh.setdefault(pref, []).extend(bads)
    for pref, bads in glossary.get("ui_preferred_zh", {}).items():
        preferred_zh.setdefault(pref, []).extend(bads)
    for pref, bads in preferred_zh.items():
        for bad in dict.fromkeys(bads):
            if term_matches(bad, lit):
                add_violation(
                    violations,
                    "glossary_and_forbidden",
                    "tui",
                    key,
                    "preferred_term",
                    f"Deprecated term '{bad}' in zh-Hans helper {fn_name} ({lit!r}); use '{pref}'",
                    file=rel_file,
                    line=lineno,
                    locale="zh-Hans",
                )
    for word in dict.fromkeys(glossary.get("forbidden", []) + glossary.get("ui_forbidden_zh", [])):
        if term_matches(word, lit):
            add_violation(
                violations,
                "glossary_and_forbidden",
                "tui",
                key,
                "forbidden_term",
                f"Forbidden term '{word}' in zh-Hans helper {fn_name} ({lit!r})",
                file=rel_file,
                line=lineno,
                locale="zh-Hans",
            )
    if not is_diag:
        for dterm in diag_terms:
            if term_matches(dterm, lit):
                add_violation(
                    violations,
                    "glossary_and_forbidden",
                    "tui",
                    key,
                    "diagnostic_term_leak",
                    f"Diagnostic term '{dterm}' outside diagnostic scope in {fn_name} ({lit!r})",
                    file=rel_file,
                    line=lineno,
                    locale="zh-Hans",
                )
    if "“" in lit or "”" in lit:
        add_violation(
            violations,
            "punctuation_units_placeholders",
            "tui",
            key,
            "chinese_curly_quote",
            f"Chinese curly quotes found in zh-Hans helper {fn_name} ({lit!r}); use 「」",
            file=rel_file,
            line=lineno,
            locale="zh-Hans",
        )
    for unit in ("KiB", "MiB", "磅"):
        if term_matches(unit, lit):
            add_violation(
                violations,
                "punctuation_units_placeholders",
                "tui",
                key,
                "forbidden_unit",
                f"Non-standard unit '{unit}' in zh-Hans helper {fn_name} ({lit!r})",
                file=rel_file,
                line=lineno,
                locale="zh-Hans",
            )
    zh_for_space = PLACEHOLDER_STRIP_RE.sub(" ", lit)
    zh_for_space = CODE_TOKEN_STRIP_RE.sub(" ", zh_for_space)
    m_space = CJK_LATIN_MISSING_SPACE_RE.search(zh_for_space)
    if m_space:
        add_violation(
            violations,
            "punctuation_units_placeholders",
            "tui",
            key,
            "cjk_latin_spacing",
            f"Missing space between CJK and Latin/digit at '{m_space.group(0)}' in {fn_name} ({lit!r})",
            file=rel_file,
            line=lineno,
            locale="zh-Hans",
        )
    for direction in forbidden_dirs:
        if direction in lit:
            add_violation(
                violations,
                "layout_and_shortcuts",
                "tui",
                key,
                "forbidden_direction",
                f"Layout-coupled spatial direction '{direction}' in zh-Hans helper {fn_name} ({lit!r})",
                file=rel_file,
                line=lineno,
                locale="zh-Hans",
            )


def _find_rust_fn_bodies(text: str) -> list[tuple[str, int, int, str]]:
    """Return `(fn_name, start_char, end_char, body)` for `format_*` functions (any visibility)."""
    results: list[tuple[str, int, int, str]] = []
    for m in re.finditer(
        r"\b(?:pub(?:\s*\([^)]*\))?\s+)?fn\s+(format_[A-Za-z0-9_]+)\s*\(", text
    ):
        fn_name = m.group(1)
        brace = text.find("{", m.end())
        if brace == -1:
            continue
        depth = 1
        j = brace + 1
        n = len(text)
        while j < n and depth > 0:
            sk = _skip_rust_string_or_comment(text, j)
            if sk != j:
                j = sk
                continue
            if text[j] == "{":
                depth += 1
            elif text[j] == "}":
                depth -= 1
            j += 1
        results.append((fn_name, m.start(), j, text[brace:j]))
    return results


def _check_match_lang_placeholders(
    rel_file: str,
    fn_name: str,
    fn_body: str,
    fn_base_line: int,
    violations: list[dict[str, Any]],
) -> None:
    """Compare `{named}` and `{}` placeholder sets between paired `Lang::En` / `Lang::Zh` arms."""
    for mm in re.finditer(r"\bmatch\s+lang\s*\{", fn_body):
        open_idx = mm.end() - 1
        depth = 1
        j = open_idx + 1
        n = len(fn_body)
        while j < n and depth > 0:
            sk = _skip_rust_string_or_comment(fn_body, j)
            if sk != j:
                j = sk
                continue
            if fn_body[j] == "{":
                depth += 1
            elif fn_body[j] == "}":
                depth -= 1
            j += 1
        block = fn_body[open_idx + 1 : j - 1]
        block_line = fn_base_line + fn_body[:open_idx].count("\n")
        pairs: dict[str, dict[str, list[str]]] = {}
        for arm in re.finditer(
            r"Lang::(En|Zh)((?:\s+if\s+(?:(?!=>).)*?)?)\s*=>\s*",
            block,
            flags=re.DOTALL,
        ):
            loc = arm.group(1)
            cond = re.sub(r"\s+", " ", arm.group(2).strip())
            pos = arm.end()
            if pos >= len(block):
                continue
            if block[pos] == "{":
                d = 1
                k = pos + 1
                while k < len(block) and d > 0:
                    sk = _skip_rust_string_or_comment(block, k)
                    if sk != k:
                        k = sk
                        continue
                    if block[k] == "{":
                        d += 1
                    elif block[k] == "}":
                        d -= 1
                    k += 1
                rhs = block[pos + 1 : k - 1]
            else:
                d = 0
                k = pos
                while k < len(block):
                    sk = _skip_rust_string_or_comment(block, k)
                    if sk != k:
                        k = sk
                        continue
                    c = block[k]
                    if c in "([{":
                        d += 1
                    elif c in ")]}":
                        d = max(0, d - 1)
                    elif c == "," and d == 0:
                        break
                    k += 1
                rhs = block[pos:k]
            lits = _iter_rust_string_literals(rhs)
            if not lits:
                continue
            ph: list[str] = []
            for lit in lits:
                ph.extend(_extract_rust_format_placeholders(lit))
            pairs.setdefault(cond, {})[loc] = sorted(ph)
        for cond, by_loc in pairs.items():
            if "En" in by_loc and "Zh" in by_loc and by_loc["En"] != by_loc["Zh"]:
                label = f"{fn_name} ({cond})" if cond else fn_name
                add_violation(
                    violations,
                    "punctuation_units_placeholders",
                    "tui",
                    label,
                    "placeholder_mismatch",
                    f"Placeholder mismatch in {label}: en={by_loc['En']} vs zh-Hans={by_loc['Zh']}",
                    file=rel_file,
                    line=block_line,
                    locale="en/zh-Hans",
                )


def check_tui_i18n_helpers(
    rel_i18n: str,
    tail: str,
    tail_offset: int,
    full_stripped: str,
    glossary: dict[str, Any],
    ref_corpus: str,
    violations: list[dict[str, Any]],
) -> None:
    """Scan `i18n.rs` / `i18n_format.rs` helper functions (`format_*`, etc.) for glossary,
    punctuation, unit, direction, `{named}` placeholder parity, and dead helper violations."""
    base_line = full_stripped[:tail_offset].count("\n")
    key_allowlists: dict[str, str] = glossary.get("key_allowlists", {})
    clean_tail = strip_rust_comments(tail)

    # Dead `format_*` helper check (must have at least one call/reference outside its own `fn` def)
    fn_spans = _find_rust_fn_bodies(tail)
    for fn_name, start_off, end_off, fn_body in fn_spans:
        fn_base_line = base_line + tail[:start_off].count("\n")
        _check_match_lang_placeholders(rel_i18n, fn_name, strip_rust_comments(fn_body), fn_base_line, violations)
        total_refs = len(re.findall(rf"\b{re.escape(fn_name)}\b", ref_corpus))
        def_self = len(re.findall(rf"\b{re.escape(fn_name)}\b", tail[start_off:end_off]))
        if fn_name not in key_allowlists and total_refs <= def_self:
            add_violation(
                violations,
                "coverage_and_hygiene",
                "tui",
                fn_name,
                "dead_format_helper",
                f"Unreferenced TUI i18n helper {fn_name}",
                file=rel_i18n,
                line=fn_base_line + 1,
            )

    # Line-by-line scan preserving string literals (including `https://...`) and resetting `in_zh_arm`.
    # Map line numbers to owning `pub fn` name when inside one.
    fn_line_map: list[tuple[int, int, str]] = [
        (tail[:s].count("\n") + 1, tail[:e].count("\n") + 1, name)
        for name, s, e, _ in fn_spans
    ]
    in_zh_arm = False
    for offset, raw_line in enumerate(clean_tail.splitlines(), 1):
        lineno = base_line + offset
        fn_name = next(
            (name for s_ln, e_ln, name in fn_line_map if s_ln <= offset <= e_ln),
            rel_i18n,
        )
        stripped_line = raw_line.strip()
        if stripped_line.startswith(("pub fn ", "fn ")) or stripped_line == "}":
            in_zh_arm = False
        code_no_lits = re.sub(r'"(?:[^"\\]|\\.)*"', '""', raw_line)
        line_has_zh = bool(re.search(r"\bLang::Zh\b", code_no_lits))
        line_has_en = bool(re.search(r"\bLang::En\b", code_no_lits))
        if line_has_zh:
            in_zh_arm = True
        elif line_has_en:
            in_zh_arm = False

        for lit in _iter_rust_string_literals(raw_line):
            _check_helper_literal(rel_i18n, lineno, fn_name, lit, in_zh_arm, glossary, violations)

        # Single-line match arm (`Lang::Zh => "...",`) ends immediately after this line.
        if (line_has_zh or line_has_en) and code_no_lits.rstrip().endswith(","):
            in_zh_arm = False


def run_check(root: Path, glossary_path: Path) -> dict[str, Any]:
    glossary = load_glossary(glossary_path)
    violations: list[dict[str, Any]] = []

    validate_glossary_schema(glossary, violations)
    platforms = {
        "macos": check_macos(root, glossary, violations),
        "linux": check_linux(root, glossary, violations),
        "android": check_android(root, glossary, violations),
        "tui": check_tui(root, glossary, violations),
    }

    by_category = {cat: 0 for cat in GATE_CATEGORIES}
    by_platform = {"glossary": 0, "macos": 0, "linux": 0, "android": 0, "tui": 0}
    for v in violations:
        by_category[v["category"]] = by_category.get(v["category"], 0) + 1
        by_platform[v["platform"]] = by_platform.get(v["platform"], 0) + 1

    return {
        "glossary": str(glossary_path.relative_to(root)) if glossary_path.is_relative_to(root) else str(glossary_path),
        "glossary_version": glossary.get("version", ""),
        "passed": len(violations) == 0,
        "total_violations": len(violations),
        "violations_by_category": by_category,
        "violations_by_platform": by_platform,
        "platforms": platforms,
        "violations": violations,
    }


def format_summary(report: dict[str, Any]) -> str:
    lines = [
        f"Hortus UI Copy Gate — {'PASS' if report['passed'] else 'FAIL'}",
        f"Glossary: {report['glossary']} (v{report['glossary_version']})",
        f"Total violations: {report['total_violations']}",
        "",
        "Platforms:",
    ]
    for pname, stats in report["platforms"].items():
        vcount = report["violations_by_platform"].get(pname, 0)
        detail = ", ".join(f"{k}={v}" for k, v in stats.items())
        lines.append(f"  - {pname}: {vcount} violation(s) ({detail})")
    lines.append("")
    lines.append("Gate categories:")
    for cat in GATE_CATEGORIES:
        lines.append(f"  - {cat}: {report['violations_by_category'].get(cat, 0)} violation(s)")
    if report["violations"]:
        lines.append("")
        lines.append("Violations:")
        for v in report["violations"]:
            loc = f"{v['file']}:{v['line']}" if v["line"] else v["file"]
            lines.append(
                f"  [{v['platform']}][{v['category']}/{v['rule']}] {v['key']} ({loc}): {v['message']}"
            )
    return "\n".join(lines) + "\n"


def main(argv: list[str] | None = None) -> int:
    default_root = Path(__file__).resolve().parents[1]
    parser = argparse.ArgumentParser(
        description="Cross-platform UI copy lint gate for Hortus."
    )
    parser.add_argument(
        "--root",
        type=Path,
        default=default_root,
        help="Repository root directory (default: repo root).",
    )
    parser.add_argument(
        "--glossary",
        type=Path,
        default=None,
        help="Path to copy-glossary.json (default: <root>/tools/copy-glossary.json).",
    )
    parser.add_argument(
        "--output",
        type=Path,
        default=None,
        help="Directory to write ui-copy-report.json and summary.txt (default: <root>/target/reports/ui-copy).",
    )
    parser.add_argument(
        "--json",
        action="store_true",
        help="Print structured JSON report to stdout.",
    )
    parser.add_argument(
        "--no-write",
        action="store_true",
        help="Skip writing report files to disk.",
    )
    args = parser.parse_args(argv)

    root = args.root.expanduser().resolve()
    glossary_path = (
        args.glossary.expanduser().resolve()
        if args.glossary
        else (root / "tools/copy-glossary.json")
    )
    output_dir = (
        args.output.expanduser().resolve()
        if args.output
        else (root / "target/reports/ui-copy")
    )

    report = run_check(root, glossary_path)
    summary = format_summary(report)

    if not args.no_write:
        output_dir.mkdir(parents=True, exist_ok=True)
        (output_dir / "ui-copy-report.json").write_text(
            json.dumps(report, ensure_ascii=False, indent=2) + "\n",
            encoding="utf-8",
        )
        (output_dir / "summary.txt").write_text(summary, encoding="utf-8")

    if args.json:
        print(json.dumps(report, ensure_ascii=False, indent=2))
    else:
        print(summary, end="")

    return 0 if report["passed"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
