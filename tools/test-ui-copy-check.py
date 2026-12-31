#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Unit tests (positive and negative cases) for tools/check-ui-copy.py."""

from __future__ import annotations

import importlib.util
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[1]
CHECKER_PATH = REPO_ROOT / "tools/check-ui-copy.py"
GLOSSARY_PATH = REPO_ROOT / "tools/copy-glossary.json"


def load_checker():
    spec = importlib.util.spec_from_file_location("check_ui_copy", CHECKER_PATH)
    assert spec and spec.loader
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


CHECKER = load_checker()


def write_clean_fixture(root: Path) -> Path:
    glossary = json.loads(GLOSSARY_PATH.read_text(encoding="utf-8"))
    (root / "tools").mkdir(parents=True, exist_ok=True)
    glossary_file = root / "tools/copy-glossary.json"
    glossary_file.write_text(
        json.dumps(glossary, ensure_ascii=False, indent=2), encoding="utf-8"
    )

    # macOS
    (root / "apps/macos/Sources/Hortus").mkdir(parents=True, exist_ok=True)
    xcstrings = {
        "sourceLanguage": "en",
        "version": "1.0",
        "strings": {
            "New Note": {
                "localizations": {
                    "en": {"stringUnit": {"state": "translated", "value": "New Note"}},
                    "zh-Hans": {"stringUnit": {"state": "translated", "value": "新建笔记"}},
                }
            },
            "Refresh Note": {
                "localizations": {
                    "en": {"stringUnit": {"state": "translated", "value": "Refresh Note"}},
                    "zh-Hans": {"stringUnit": {"state": "translated", "value": "刷新笔记"}},
                }
            },
            "No difference": {
                "localizations": {
                    "en": {"stringUnit": {"state": "translated", "value": "No difference"}},
                    "zh-Hans": {"stringUnit": {"state": "translated", "value": "没有差异"}},
                }
            },
            "Open %@": {
                "localizations": {
                    "en": {"stringUnit": {"state": "translated", "value": "Open %@"}},
                    "zh-Hans": {"stringUnit": {"state": "translated", "value": "打开「%@」"}},
                }
            },
            "Find Replace": {
                "localizations": {
                    "en": {"stringUnit": {"state": "translated", "value": "Find Replace"}},
                    "zh-Hans": {"stringUnit": {"state": "translated", "value": "查找替换"}},
                }
            },
        },
    }
    (root / "apps/macos/Localizable.xcstrings").write_text(
        json.dumps(xcstrings, ensure_ascii=False, indent=2), encoding="utf-8"
    )
    (root / "apps/macos/Sources/Hortus/App.swift").write_text(
        """
import SwiftUI
// 中文注释应被忽略
struct DemoApp {
    func build() {
        _ = L10n.string("New Note")
        _ = L10n.string("Refresh Note")
        _ = L10n.string("No difference")
        _ = L10n.string("Open %@", "a.md")
        _ = L10n.string("Find Replace")
        assert(true, "调试断言中文应被忽略")
    }
}
""",
        encoding="utf-8",
    )

    # Linux
    (root / "apps/linux/src").mkdir(parents=True, exist_ok=True)
    (root / "apps/linux/src/i18n.rs").write_text(
        """
pub enum Key {
    MenuSaveNote,
    SettingsPageAppearance,
    #[cfg(feature = "automation")]
    CliUsageAutoSuffix,
}

fn pair(key: Key) -> (&'static str, &'static str) {
    match key {
        Key::MenuSaveNote => ("Save Note", "保存笔记"),
        Key::SettingsPageAppearance => ("Appearance", "外观"),
        #[cfg(feature = "automation")]
        Key::CliUsageAutoSuffix => ("auto", "自动化 --vault"),
    }
}

pub fn localize_core_error_for() {}
""",
        encoding="utf-8",
    )
    (root / "apps/linux/src/main.rs").write_text(
        """
// 生产注释中的中文不报错
fn main() {
    let _ = Key::MenuSaveNote;
    let _ = Key::SettingsPageAppearance;
}
#[cfg(test)]
mod tests {
    #[test]
    fn sample() {
        let _ = "测试中的中文不报错";
    }
}
""",
        encoding="utf-8",
    )

    # Android
    (root / "apps/android/app/src/main/res/values").mkdir(parents=True, exist_ok=True)
    (root / "apps/android/app/src/main/res/values-zh-rCN").mkdir(parents=True, exist_ok=True)
    (root / "apps/android/app/src/main/java/demo").mkdir(parents=True, exist_ok=True)
    (root / "apps/android/app/src/main/res/values/strings.xml").write_text(
        """<?xml version="1.0" encoding="utf-8"?>
<resources>
    <string name="knowledge_empty_outline">No headings</string>
    <string name="check_atomic_save">Atomic save</string>
    <string name="font_difference">%1$.2f px max</string>
</resources>
""",
        encoding="utf-8",
    )
    (root / "apps/android/app/src/main/res/values-zh-rCN/strings.xml").write_text(
        """<?xml version="1.0" encoding="utf-8"?>
<resources>
    <string name="knowledge_empty_outline">暂无标题</string>
    <string name="check_atomic_save">原子保存</string>
    <string name="font_difference">最大 %1$.2f px</string>
</resources>
""",
        encoding="utf-8",
    )
    (root / "apps/android/app/src/main/java/demo/Screen.kt").write_text(
        """
// 注释中文忽略
val a = R.string.knowledge_empty_outline
val b = R.string.check_atomic_save
val c = R.string.font_difference
""",
        encoding="utf-8",
    )

    # TUI
    (root / "crates/hortus-tui/src").mkdir(parents=True, exist_ok=True)
    (root / "crates/hortus-tui/src/i18n.rs").write_text(
        """
pub enum Key {
    ModeRead,
    AgentOpenSettingsAction,
}

pub fn tr(lang: Lang, key: Key) -> &'static str {
    match (lang, key) {
        (Lang::En, Key::ModeRead) => "Read",
        (Lang::Zh, Key::ModeRead) => "阅读",

        (Lang::En, Key::AgentOpenSettingsAction) => "Open settings",
        (Lang::Zh, Key::AgentOpenSettingsAction) => "打开设置",
    }
}

#[cfg(test)]
mod tests {}
""",
        encoding="utf-8",
    )
    (root / "crates/hortus-tui/src/render.rs").write_text(
        """
// 终端渲染注释中文忽略
pub fn draw() {
    let _ = (Key::ModeRead, Key::AgentOpenSettingsAction);
}
#[cfg(test)]
mod tests {
    #[test]
    fn sample() {
        let _ = "测试中的中文不报错";
    }
}
""",
        encoding="utf-8",
    )
    return glossary_file


class TestUICopyCheck(unittest.TestCase):
    def test_clean_fixture_passes_zero_violations(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            glossary = write_clean_fixture(root)
            report = CHECKER.run_check(root, glossary)
            self.assertTrue(report["passed"], report["violations"])
            self.assertEqual(report["total_violations"], 0)
            self.assertEqual(
                report["platforms"]["linux"]["excluded_automation_keys"],
                ["CliUsageAutoSuffix"],
            )
            self.assertIn("tui", report["platforms"])
            self.assertEqual(report["platforms"]["tui"]["l10n_keys_checked"], 2)
            self.assertNotIn("ios", report["platforms"])
            self.assertNotIn("ios", report["violations_by_platform"])

    def test_negative_1_glossary_forbidden_and_diagnostic_leak(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            glossary = write_clean_fixture(root)
            xc_path = root / "apps/macos/Localizable.xcstrings"
            data = json.loads(xc_path.read_text(encoding="utf-8"))
            data["strings"]["New Note"]["localizations"]["zh-Hans"]["stringUnit"]["value"] = "回滚安全快照元数据"
            data["strings"]["Open %@"]["localizations"]["zh-Hans"]["stringUnit"]["value"] = "打开 %@，最大 12 px"
            xc_path.write_text(json.dumps(data, ensure_ascii=False), encoding="utf-8")

            report = CHECKER.run_check(root, glossary)
            self.assertFalse(report["passed"])
            rules = {(v["category"], v["rule"], v["key"]) for v in report["violations"]}
            self.assertIn(("glossary_and_forbidden", "preferred_term", "New Note"), rules)
            self.assertIn(("glossary_and_forbidden", "forbidden_term", "New Note"), rules)
            self.assertIn(("glossary_and_forbidden", "diagnostic_term_leak", "Open %@"), rules)

    def test_negative_2_single_point_compound_labels(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            glossary = write_clean_fixture(root)
            i18n = root / "apps/linux/src/i18n.rs"
            text = i18n.read_text(encoding="utf-8").replace(
                'Key::SettingsPageAppearance => ("Appearance", "外观"),',
                'Key::SettingsPageAppearance => ("Reading & Typography", "外观与阅读"),',
            )
            i18n.write_text(text, encoding="utf-8")

            report = CHECKER.run_check(root, glossary)
            self.assertFalse(report["passed"])
            cats = [v for v in report["violations"] if v["category"] == "single_point_labels"]
            self.assertGreaterEqual(len(cats), 2)

    def test_negative_3_punctuation_units_spacing_and_placeholders(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            glossary = write_clean_fixture(root)
            # macOS: curly quotes + placeholder mismatch + 磅 + missing CJK-Latin space
            xc_path = root / "apps/macos/Localizable.xcstrings"
            data = json.loads(xc_path.read_text(encoding="utf-8"))
            data["strings"]["Open %@"]["localizations"]["zh-Hans"]["stringUnit"]["value"] = "打开“%d”文件12磅……"
            xc_path.write_text(json.dumps(data, ensure_ascii=False), encoding="utf-8")

            # Android: empty state trailing period + MiB
            zh_xml = root / "apps/android/app/src/main/res/values-zh-rCN/strings.xml"
            zh_xml.write_text(
                zh_xml.read_text(encoding="utf-8").replace(
                    "<string name=\"knowledge_empty_outline\">暂无标题</string>",
                    "<string name=\"knowledge_empty_outline\">暂无标题，超过 4 MiB。</string>",
                ),
                encoding="utf-8",
            )

            report = CHECKER.run_check(root, glossary)
            self.assertFalse(report["passed"])
            rules = {v["rule"] for v in report["violations"] if v["category"] == "punctuation_units_placeholders"}
            self.assertIn("chinese_curly_quote", rules)
            self.assertIn("bad_ellipsis", rules)
            self.assertIn("forbidden_unit", rules)
            self.assertIn("placeholder_mismatch", rules)
            self.assertIn("cjk_latin_spacing", rules)
            self.assertIn("trailing_period", rules)

    def test_negative_4_layout_directions_and_menu_shortcuts(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            glossary = write_clean_fixture(root)
            i18n = root / "apps/linux/src/i18n.rs"
            text = i18n.read_text(encoding="utf-8").replace(
                'Key::MenuSaveNote => ("Save Note", "保存笔记"),',
                'Key::MenuSaveNote => ("Save Note (Ctrl+S)", "在右上角保存 (Ctrl+S)"),',
            )
            i18n.write_text(text, encoding="utf-8")

            report = CHECKER.run_check(root, glossary)
            self.assertFalse(report["passed"])
            rules = {v["rule"] for v in report["violations"] if v["category"] == "layout_and_shortcuts"}
            self.assertIn("forbidden_direction", rules)
            self.assertIn("menu_handwritten_shortcut", rules)

    def test_negative_5_dead_keys_and_hardcoded_cn(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            glossary = write_clean_fixture(root)
            # Dead key in macOS
            xc_path = root / "apps/macos/Localizable.xcstrings"
            data = json.loads(xc_path.read_text(encoding="utf-8"))
            data["strings"]["Orphan Key"] = {
                "localizations": {
                    "en": {"stringUnit": {"state": "translated", "value": "Orphan Key"}},
                    "zh-Hans": {"stringUnit": {"state": "translated", "value": "孤立键"}},
                }
            }
            xc_path.write_text(json.dumps(data, ensure_ascii=False), encoding="utf-8")

            # Hardcoded CN in macOS prod source
            mac_app = root / "apps/macos/Sources/Hortus/App.swift"
            mac_app.write_text(
                mac_app.read_text(encoding="utf-8") + '\nlet hardcodedLabel = "硬编码中文"\n',
                encoding="utf-8",
            )

            # Hardcoded CN in Linux prod source
            linux_main = root / "apps/linux/src/main.rs"
            linux_main.write_text(
                linux_main.read_text(encoding="utf-8") + '\nfn ui() { let _ = "硬编码界面文案"; }\n',
                encoding="utf-8",
            )

            report = CHECKER.run_check(root, glossary)
            self.assertFalse(report["passed"])
            cov = [v for v in report["violations"] if v["category"] == "coverage_and_hygiene"]
            rules = {v["rule"] for v in cov}
            self.assertIn("dead_l10n_key", rules)
            self.assertIn("hardcoded_cn_ui_string", rules)
            hardcoded_platforms = {
                v["platform"] for v in cov if v["rule"] == "hardcoded_cn_ui_string"
            }
            self.assertEqual(hardcoded_platforms, {"macos", "linux"})

    def test_negative_6_cli_exit_code_and_schema_empty_allowlist_reason(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            glossary_file = write_clean_fixture(root)
            g = json.loads(glossary_file.read_text(encoding="utf-8"))
            g["single_point_allowlist"]["BadEntry"] = "   "
            glossary_file.write_text(json.dumps(g, ensure_ascii=False), encoding="utf-8")

            out_dir = root / "out"
            proc = subprocess.run(
                [
                    sys.executable,
                    "-B",
                    str(CHECKER_PATH),
                    "--root",
                    str(root),
                    "--glossary",
                    str(glossary_file),
                    "--output",
                    str(out_dir),
                    "--json",
                ],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc.returncode, 1)
            payload = json.loads(proc.stdout)
            self.assertFalse(payload["passed"])
            self.assertTrue((out_dir / "ui-copy-report.json").is_file())
            self.assertTrue((out_dir / "summary.txt").is_file())
            self.assertIn(
                "schema.empty_allowlist_reason",
                {v["rule"] for v in payload["violations"]},
            )

    def test_negative_7_tui_copy_violations_dead_keys_and_hardcoded_cn(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            glossary = write_clean_fixture(root)
            i18n = root / "crates/hortus-tui/src/i18n.rs"
            i18n.write_text(
                """
pub enum Key {
    ModeRead,
    AgentOpenSettingsAction,
    OrphanTuiKey,
}

pub fn tr(lang: Lang, key: Key) -> &'static str {
    match (lang, key) {
        (Lang::En, Key::ModeRead) => "Read & Edit",
        (Lang::Zh, Key::ModeRead) => "回滚右上角阅读……",

        (Lang::En, Key::AgentOpenSettingsAction) => "Open settings",
        (Lang::Zh, Key::AgentOpenSettingsAction) => "打开设置12磅",

        (Lang::En, Key::OrphanTuiKey) => "Orphan",
        (Lang::Zh, Key::OrphanTuiKey) => "孤立项",
    }
}

#[cfg(test)]
mod tests {}
""",
                encoding="utf-8",
            )
            render = root / "crates/hortus-tui/src/render.rs"
            render.write_text(
                render.read_text(encoding="utf-8") + '\npub fn bad() { let _ = "硬编码终端中文"; }\n',
                encoding="utf-8",
            )
            report = CHECKER.run_check(root, glossary)
            self.assertFalse(report["passed"])
            tui_rules = {
                (v["category"], v["rule"])
                for v in report["violations"]
                if v["platform"] == "tui"
            }
            self.assertIn(("glossary_and_forbidden", "preferred_term"), tui_rules)
            self.assertIn(("single_point_labels", "compound_label"), tui_rules)
            self.assertIn(("punctuation_units_placeholders", "bad_ellipsis"), tui_rules)
            self.assertIn(("punctuation_units_placeholders", "forbidden_unit"), tui_rules)
            self.assertIn(("punctuation_units_placeholders", "cjk_latin_spacing"), tui_rules)
            self.assertIn(("layout_and_shortcuts", "forbidden_direction"), tui_rules)
            self.assertIn(("coverage_and_hygiene", "dead_l10n_key"), tui_rules)
            self.assertIn(("coverage_and_hygiene", "hardcoded_cn_ui_string"), tui_rules)

    def test_negative_8_en_fullwidth_punctuation_and_tui_format_helpers(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            glossary = write_clean_fixture(root)
            i18n = root / "crates/hortus-tui/src/i18n.rs"
            i18n.write_text(
                """
pub enum Key {
    ModeRead,
    AgentOpenSettingsAction,
}

pub fn tr(lang: Lang, key: Key) -> &'static str {
    match (lang, key) {
        (Lang::En, Key::ModeRead) => "Read：View",
        (Lang::Zh, Key::ModeRead) => "阅读",

        (Lang::En, Key::AgentOpenSettingsAction) => "Open settings",
        (Lang::Zh, Key::AgentOpenSettingsAction) => "打开设置",
    }
}

pub fn format_effort_bad(lang: Lang, label: &str) -> String {
    match lang {
        Lang::En => format!("Effort：{label}"),
        Lang::Zh => format!("思考：{label}"),
    }
}

pub fn format_unlocalized_cn(value: &str) -> String {
    format!("硬编码 {value}")
}

#[cfg(test)]
mod tests {}
""",
                encoding="utf-8",
            )
            report = CHECKER.run_check(root, glossary)
            self.assertFalse(report["passed"])
            en_punct = [
                v for v in report["violations"] if v["rule"] == "en_fullwidth_punctuation"
            ]
            self.assertEqual(len(en_punct), 2, report["violations"])
            cn_helper = [
                v
                for v in report["violations"]
                if v["rule"] == "hardcoded_cn_ui_string" and v["file"].endswith("i18n.rs")
            ]
            self.assertEqual(len(cn_helper), 1, report["violations"])


    def test_cfg_test_external_submodule_excluded_but_production_submodule_scanned(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            glossary = write_clean_fixture(root)
            doc_dir = root / "crates/hortus-tui/src/doc"
            doc_dir.mkdir(parents=True, exist_ok=True)
            (doc_dir / "mod.rs").write_text(
                "mod layout;\npub mod prod;\n#[cfg(test)]\nmod tests;\n"
                '#[cfg(test)]\n#[path = "spec_tests.rs"]\nmod spec;\n',
                encoding="utf-8",
            )
            (doc_dir / "layout.rs").write_text(
                'pub fn layout() -> &\'static str { "layout" }\n', encoding="utf-8"
            )
            (doc_dir / "tests.rs").write_text(
                '// 外部测试子模块中的中文样本\nconst SAMPLE: &str = "**加粗重点** 与 [[目标文档]]";\n',
                encoding="utf-8",
            )
            (doc_dir / "spec_tests.rs").write_text(
                '// 路径属性测试模块中的中文样本\nconst SAMPLE: &str = "测试中的中文";\n',
                encoding="utf-8",
            )
            (doc_dir / "prod.rs").write_text(
                'pub fn bad() { let _ = "硬编码生产中文"; }\n', encoding="utf-8"
            )

            report = CHECKER.run_check(root, glossary)
            self.assertFalse(report["passed"])
            hits = [
                v
                for v in report["violations"]
                if v["rule"] == "hardcoded_cn_ui_string"
            ]
            self.assertEqual(
                {v["file"] for v in hits},
                {"crates/hortus-tui/src/doc/prod.rs"},
                report["violations"],
            )
            self.assertEqual(len(hits), 1)

    def test_production_module_named_tests_is_still_scanned(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            glossary = write_clean_fixture(root)
            lib_dir = root / "crates/hortus-tui/src/lib"
            lib_dir.mkdir(parents=True, exist_ok=True)
            (lib_dir / "mod.rs").write_text("mod tests;\n", encoding="utf-8")
            (lib_dir / "tests.rs").write_text(
                'pub fn bad() { let _ = "生产模块中文"; }\n', encoding="utf-8"
            )

            report = CHECKER.run_check(root, glossary)
            self.assertFalse(report["passed"])
            hits = [
                v
                for v in report["violations"]
                if v["rule"] == "hardcoded_cn_ui_string"
            ]
            self.assertEqual(
                {v["file"] for v in hits},
                {"crates/hortus-tui/src/lib/tests.rs"},
                report["violations"],
            )

    def test_tui_format_helpers_https_placeholders_dead_and_glossary(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            glossary = write_clean_fixture(root)
            i18n = root / "crates/hortus-tui/src/i18n.rs"
            i18n.write_text(
                """
pub enum Key {
    ModeRead,
    AgentOpenSettingsAction,
}

pub fn tr(lang: Lang, key: Key) -> &'static str {
    match (lang, key) {
        (Lang::En, Key::ModeRead) => "Read",
        (Lang::Zh, Key::ModeRead) => "阅读",

        (Lang::En, Key::AgentOpenSettingsAction) => "Open settings",
        (Lang::Zh, Key::AgentOpenSettingsAction) => "打开设置",
    }
}

pub fn format_https_ok(lang: Lang, host: &str) -> String {
    match lang {
        Lang::En => format!("Open https://example.com/{host}"),
        Lang::Zh => format!("打开 https://example.com/{host}"),
    }
}

pub fn format_bad_helper(lang: Lang, item: &str, count: usize) -> String {
    match lang {
        Lang::En => format!("Saved {item} ({count} KiB)"),
        Lang::Zh => format!("右上角回滚“{item}”{count}磅……"),
    }
}

pub fn format_mismatch(lang: Lang, item: &str, extra: &str) -> String {
    match lang {
        Lang::En => format!("Updated {item} for {extra}"),
        Lang::Zh => format!("已更新 {item}"),
    }
}

pub fn format_dead_helper(lang: Lang) -> &'static str {
    match lang {
        Lang::En => "Unused",
        Lang::Zh => "未使用",
    }
}

pub fn format_zh_reset(lang: Lang) -> &'static str {
    match lang {
        Lang::Zh => "单行中文",
        _ => "Fallback：bad",
    }
}
""",
                encoding="utf-8",
            )
            render = root / "crates/hortus-tui/src/render.rs"
            render.write_text(
                """
pub fn draw(lang: Lang) {
    let _ = (Key::ModeRead, Key::AgentOpenSettingsAction);
    let _ = format_https_ok(lang, "a");
    let _ = format_bad_helper(lang, "b", 1);
    let _ = format_mismatch(lang, "c", "d");
    let _ = format_zh_reset(lang);
}
""",
                encoding="utf-8",
            )
            report = CHECKER.run_check(root, glossary)
            self.assertFalse(report["passed"])
            rules = {(v["rule"], v["key"].split(":")[0]) for v in report["violations"]}
            self.assertIn(("forbidden_unit", "format_bad_helper"), rules)
            self.assertIn(("forbidden_direction", "format_bad_helper"), rules)
            self.assertIn(("preferred_term", "format_bad_helper"), rules)
            self.assertIn(("chinese_curly_quote", "format_bad_helper"), rules)
            self.assertIn(("bad_ellipsis", "format_bad_helper"), rules)
            self.assertIn(("placeholder_mismatch", "format_mismatch"), rules)
            self.assertIn(("dead_format_helper", "format_dead_helper"), rules)
            self.assertIn(("en_fullwidth_punctuation", "format_zh_reset"), rules)
            https_hits = [v for v in report["violations"] if "format_https_ok" in v["key"]]
            self.assertEqual(https_hits, [], https_hits)

    def test_strip_rust_cfg_test_handles_braces_in_strings_comments_and_raw_strings(self):
        src = (
            '#[cfg(test)]\n'
            'mod tests {\n'
            '    // comment with unbalanced }\n'
            '    /* nested /* } */ } */\n'
            '    const S: &str = "}}";\n'
            '    const C: char = \'}\';\n'
            '    const R: &str = r#"}"#;\n'
            '}\n'
            'pub fn prod() -> &\'static str { "中文生产" }\n'
        )
        stripped = CHECKER.strip_rust_cfg_test_blocks(src)
        self.assertNotIn("comment with unbalanced", stripped)
        self.assertNotIn("const R", stripped)
        self.assertIn("pub fn prod()", stripped)

    def test_negative_9_lexer_strings_platform_exceptions_braced_match_named_placeholders_and_dump(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            glossary = write_clean_fixture(root)

            # 1. String literal containing `/*` and Rust raw string `r#"..."#`
            render = root / "crates/hortus-tui/src/render.rs"
            render.write_text(
                render.read_text(encoding="utf-8")
                + '\npub fn tricky() {\n'
                + '    let pat = "/*";\n'
                + '    let bad = "硬编码中文";\n'
                + '    let raw = r#"https://x "原始硬编码""#;\n'
                + '    let _ = (pat, bad, raw);\n'
                + '}\n',
                encoding="utf-8",
            )

            # 2. Cross-platform exception leak: macOS-exclusive "废纸篓" used on Linux
            linux_i18n = root / "apps/linux/src/i18n.rs"
            linux_i18n.write_text(
                linux_i18n.read_text(encoding="utf-8").replace(
                    'Key::SettingsPageAppearance => ("Appearance", "外观"),',
                    'Key::SettingsPageAppearance => ("Trash", "废纸篓"),',
                ),
                encoding="utf-8",
            )

            # 3. TUI {named} placeholder mismatch, braced match lang, pub(crate)/private fn, and dump.rs exclusion
            tui_i18n = root / "crates/hortus-tui/src/i18n.rs"
            tui_i18n.write_text(
                """
pub enum Key {
    ModeRead,
    AgentOpenSettingsAction,
    DumpOnlyKey,
}

pub fn tr(lang: Lang, key: Key) -> &'static str {
    match (lang, key) {
        (Lang::En, Key::ModeRead) => "Open {name}",
        (Lang::Zh, Key::ModeRead) => "打开 {other}",

        (Lang::En, Key::AgentOpenSettingsAction) => "Open settings",
        (Lang::Zh, Key::AgentOpenSettingsAction) => "打开设置",

        (Lang::En, Key::DumpOnlyKey) => "Dump",
        (Lang::Zh, Key::DumpOnlyKey) => "导出",
    }
}

pub(crate) fn format_braced_mismatch(lang: Lang, a: &str, b: &str) -> String {
    match lang {
        Lang::En => {
            format!("{a}")
        }
        Lang::Zh => {
            format!("{b}")
        }
    }
}

fn format_private_mismatch(lang: Lang, a: &str, b: &str) -> String {
    match lang {
        Lang::En => { format!("En {a}") }
        Lang::Zh => { format!("中 {b}") }
    }
}

#[cfg(test)]
mod tests {}
""",
                encoding="utf-8",
            )
            (root / "crates/hortus-tui/src/dump.rs").write_text(
                "pub fn dump() { let _ = Key::DumpOnlyKey; }\n",
                encoding="utf-8",
            )
            render.write_text(
                render.read_text(encoding="utf-8")
                + '\npub fn call_helpers(lang: Lang) { let _ = (format_braced_mismatch(lang, "1", "2"), format_private_mismatch(lang, "1", "2")); }\n',
                encoding="utf-8",
            )

            report = CHECKER.run_check(root, glossary)
            self.assertFalse(report["passed"])
            tuples = {(v["platform"], v["rule"], v["key"]) for v in report["violations"]}
            self.assertIn(("linux", "platform_exception_leak", "SettingsPageAppearance"), tuples)
            self.assertIn(("tui", "placeholder_mismatch", "ModeRead"), tuples)
            self.assertIn(("tui", "placeholder_mismatch", "format_braced_mismatch"), tuples)
            self.assertIn(("tui", "placeholder_mismatch", "format_private_mismatch"), tuples)
            self.assertIn(("tui", "dead_l10n_key", "DumpOnlyKey"), tuples)
            hardcoded = [
                v["message"]
                for v in report["violations"]
                if v["platform"] == "tui" and v["rule"] == "hardcoded_cn_ui_string"
            ]
            self.assertTrue(any("硬编码中文" in m for m in hardcoded), hardcoded)
            self.assertTrue(any("原始硬编码" in m for m in hardcoded), hardcoded)

    def test_negative_guard_eq_rust_char_cr_and_swift_raw_multiline(self):
        # 1. `_check_match_lang_placeholders` detects mismatch when guard uses `==`, `!=`, `<=`, `>=`.
        body = """
        match lang {
            Lang::En if count == 0 => format!("No {a}"),
            Lang::Zh if count == 0 => format!("无 {b}"),
            Lang::En if count != 1 && count >= 2 && count <= 9 => format!("{x}"),
            Lang::Zh if count != 1 && count >= 2 && count <= 9 => format!("{y}"),
            _ => String::new(),
        }
        """
        violations: list[dict] = []
        CHECKER._check_match_lang_placeholders(
            "crates/hortus-tui/src/i18n_format.rs",
            "format_guarded",
            body,
            1,
            violations,
        )
        rules = {(v["rule"], v["key"]) for v in violations}
        self.assertIn(("placeholder_mismatch", "format_guarded (if count == 0)"), rules)
        self.assertIn(
            ("placeholder_mismatch", "format_guarded (if count != 1 && count >= 2 && count <= 9)"),
            rules,
        )

        # 2. `_iter_rust_string_literals` skips `'"'` / `'\"'` and reads `br#"..."#` / `cr#"..."#`.
        rust_snippet = r'''
        let q = '"';
        let esc = '\"';
        let msg = format!("硬编码 {a}");
        let raw_b = br#"inner "硬编码2""#;
        let raw_c = cr#"C原始 "中文""#;
        '''
        lits = CHECKER._iter_rust_string_literals(rust_snippet)
        self.assertIn("硬编码 {a}", lits)
        self.assertIn('inner "硬编码2"', lits)
        self.assertIn('C原始 "中文"', lits)

        # 3. `scan_source_string_literals` handles Rust `cr#"..."#` and Swift `#"..."#` / `"""..."""`.
        with tempfile.TemporaryDirectory() as tmp:
            rs_file = Path(tmp) / "sample.rs"
            rs_file.write_text(rust_snippet, encoding="utf-8")
            rs_lits = [lit for _, lit, _ in CHECKER.scan_source_string_literals(rs_file, "rust")]
            self.assertIn('C原始 "中文"', rs_lits)
            self.assertIn("硬编码 {a}", rs_lits)
            self.assertIn('inner "硬编码2"', rs_lits)

            sw_file = Path(tmp) / "sample.swift"
            sw_file.write_text(
                'let a = #"say "硬编码Swift""#\n'
                'let b = """\n多行 "Swift多行"\n"""\n'
                'let c = #"""\n原始多行 "Swift原始多行"\n"""#\n',
                encoding="utf-8",
            )
            sw_lits = [lit for _, lit, _ in CHECKER.scan_source_string_literals(sw_file, "swift")]
            self.assertTrue(any('say "硬编码Swift"' in lit for lit in sw_lits), sw_lits)
            self.assertTrue(any('多行 "Swift多行"' in lit for lit in sw_lits), sw_lits)
            self.assertTrue(any('原始多行 "Swift原始多行"' in lit for lit in sw_lits), sw_lits)


if __name__ == "__main__":
    unittest.main(verbosity=2)
