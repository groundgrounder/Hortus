//! 纯 Rust 完整 Unicode 大小写折叠（Unicode Standard CaseFolding C + F）。
//!
//! 用于历史会话标题与对话正文检索，覆盖 `char::to_lowercase()` 基础折叠，以及
//! 德语 `ß`/`ẞ` ↔ `ss`、希腊语终态 `ς` ↔ `σ`、连字（`ﬁ`/`ﬃ` 等）和常见等价大小写映射。

/// 将单个 Unicode 标量值按完整 CaseFolding（C + F）折叠并追加到 `out`。
pub(crate) fn fold_char_into(ch: char, out: &mut String) {
    if ch.is_ascii() {
        out.push(ch.to_ascii_lowercase());
        return;
    }

    match ch {
        // Cherokee: CaseFolding maps both uppercase and lowercase blocks to U+13A0..=U+13F5.
        '\u{13A0}'..='\u{13F5}' => out.push(ch),
        '\u{13F8}'..='\u{13FD}' => {
            if let Some(folded) = char::from_u32(ch as u32 - 8) {
                out.push(folded);
            }
        }
        '\u{AB70}'..='\u{ABBF}' => {
            if let Some(folded) = char::from_u32(ch as u32 - 0xAB70 + 0x13A0) {
                out.push(folded);
            }
        }
        '\u{00B5}' => out.push('\u{03BC}'),
        '\u{00DF}' | '\u{1E9E}' => out.push_str("ss"),
        '\u{0149}' => out.push_str("\u{02BC}n"),
        '\u{017F}' => out.push('s'),
        '\u{01F0}' => out.push_str("j\u{030C}"),
        '\u{0345}' | '\u{1FBE}' => out.push('\u{03B9}'),
        '\u{0390}' | '\u{1FD3}' => out.push_str("\u{03B9}\u{0308}\u{0301}"),
        '\u{03B0}' | '\u{1FE3}' => out.push_str("\u{03C5}\u{0308}\u{0301}"),
        '\u{03C2}' => out.push('\u{03C3}'),
        '\u{03D0}' => out.push('\u{03B2}'),
        '\u{03D1}' => out.push('\u{03B8}'),
        '\u{03D5}' => out.push('\u{03C6}'),
        '\u{03D6}' => out.push('\u{03C0}'),
        '\u{03F0}' => out.push('\u{03BA}'),
        '\u{03F1}' => out.push('\u{03C1}'),
        '\u{03F5}' => out.push('\u{03B5}'),
        '\u{0587}' => out.push_str("\u{0565}\u{0582}"),
        '\u{1C80}' => out.push('\u{0432}'),
        '\u{1C81}' => out.push('\u{0434}'),
        '\u{1C82}' => out.push('\u{043E}'),
        '\u{1C83}' => out.push('\u{0441}'),
        '\u{1C84}' | '\u{1C85}' => out.push('\u{0442}'),
        '\u{1C86}' => out.push('\u{044A}'),
        '\u{1C87}' => out.push('\u{0463}'),
        '\u{1C88}' => out.push('\u{A64B}'),
        '\u{1E96}' => out.push_str("h\u{0331}"),
        '\u{1E97}' => out.push_str("t\u{0308}"),
        '\u{1E98}' => out.push_str("w\u{030A}"),
        '\u{1E99}' => out.push_str("y\u{030A}"),
        '\u{1E9A}' => out.push_str("a\u{02BE}"),
        '\u{1E9B}' => out.push('\u{1E61}'),
        '\u{1F50}' => out.push_str("\u{03C5}\u{0313}"),
        '\u{1F52}' => out.push_str("\u{03C5}\u{0313}\u{0300}"),
        '\u{1F54}' => out.push_str("\u{03C5}\u{0313}\u{0301}"),
        '\u{1F56}' => out.push_str("\u{03C5}\u{0313}\u{0342}"),
        '\u{1F80}' | '\u{1F88}' => out.push_str("\u{1F00}\u{03B9}"),
        '\u{1F81}' | '\u{1F89}' => out.push_str("\u{1F01}\u{03B9}"),
        '\u{1F82}' | '\u{1F8A}' => out.push_str("\u{1F02}\u{03B9}"),
        '\u{1F83}' | '\u{1F8B}' => out.push_str("\u{1F03}\u{03B9}"),
        '\u{1F84}' | '\u{1F8C}' => out.push_str("\u{1F04}\u{03B9}"),
        '\u{1F85}' | '\u{1F8D}' => out.push_str("\u{1F05}\u{03B9}"),
        '\u{1F86}' | '\u{1F8E}' => out.push_str("\u{1F06}\u{03B9}"),
        '\u{1F87}' | '\u{1F8F}' => out.push_str("\u{1F07}\u{03B9}"),
        '\u{1F90}' | '\u{1F98}' => out.push_str("\u{1F20}\u{03B9}"),
        '\u{1F91}' | '\u{1F99}' => out.push_str("\u{1F21}\u{03B9}"),
        '\u{1F92}' | '\u{1F9A}' => out.push_str("\u{1F22}\u{03B9}"),
        '\u{1F93}' | '\u{1F9B}' => out.push_str("\u{1F23}\u{03B9}"),
        '\u{1F94}' | '\u{1F9C}' => out.push_str("\u{1F24}\u{03B9}"),
        '\u{1F95}' | '\u{1F9D}' => out.push_str("\u{1F25}\u{03B9}"),
        '\u{1F96}' | '\u{1F9E}' => out.push_str("\u{1F26}\u{03B9}"),
        '\u{1F97}' | '\u{1F9F}' => out.push_str("\u{1F27}\u{03B9}"),
        '\u{1FA0}' | '\u{1FA8}' => out.push_str("\u{1F60}\u{03B9}"),
        '\u{1FA1}' | '\u{1FA9}' => out.push_str("\u{1F61}\u{03B9}"),
        '\u{1FA2}' | '\u{1FAA}' => out.push_str("\u{1F62}\u{03B9}"),
        '\u{1FA3}' | '\u{1FAB}' => out.push_str("\u{1F63}\u{03B9}"),
        '\u{1FA4}' | '\u{1FAC}' => out.push_str("\u{1F64}\u{03B9}"),
        '\u{1FA5}' | '\u{1FAD}' => out.push_str("\u{1F65}\u{03B9}"),
        '\u{1FA6}' | '\u{1FAE}' => out.push_str("\u{1F66}\u{03B9}"),
        '\u{1FA7}' | '\u{1FAF}' => out.push_str("\u{1F67}\u{03B9}"),
        '\u{1FB2}' => out.push_str("\u{1F70}\u{03B9}"),
        '\u{1FB3}' | '\u{1FBC}' => out.push_str("\u{03B1}\u{03B9}"),
        '\u{1FB4}' => out.push_str("\u{03AC}\u{03B9}"),
        '\u{1FB6}' => out.push_str("\u{03B1}\u{0342}"),
        '\u{1FB7}' => out.push_str("\u{03B1}\u{0342}\u{03B9}"),
        '\u{1FC2}' => out.push_str("\u{1F74}\u{03B9}"),
        '\u{1FC3}' | '\u{1FCC}' => out.push_str("\u{03B7}\u{03B9}"),
        '\u{1FC4}' => out.push_str("\u{03AE}\u{03B9}"),
        '\u{1FC6}' => out.push_str("\u{03B7}\u{0342}"),
        '\u{1FC7}' => out.push_str("\u{03B7}\u{0342}\u{03B9}"),
        '\u{1FD2}' => out.push_str("\u{03B9}\u{0308}\u{0300}"),
        '\u{1FD6}' => out.push_str("\u{03B9}\u{0342}"),
        '\u{1FD7}' => out.push_str("\u{03B9}\u{0308}\u{0342}"),
        '\u{1FE2}' => out.push_str("\u{03C5}\u{0308}\u{0300}"),
        '\u{1FE4}' => out.push_str("\u{03C1}\u{0313}"),
        '\u{1FE6}' => out.push_str("\u{03C5}\u{0342}"),
        '\u{1FE7}' => out.push_str("\u{03C5}\u{0308}\u{0342}"),
        '\u{1FF2}' => out.push_str("\u{1F7C}\u{03B9}"),
        '\u{1FF3}' | '\u{1FFC}' => out.push_str("\u{03C9}\u{03B9}"),
        '\u{1FF4}' => out.push_str("\u{03CE}\u{03B9}"),
        '\u{1FF6}' => out.push_str("\u{03C9}\u{0342}"),
        '\u{1FF7}' => out.push_str("\u{03C9}\u{0342}\u{03B9}"),
        '\u{FB00}' => out.push_str("ff"),
        '\u{FB01}' => out.push_str("fi"),
        '\u{FB02}' => out.push_str("fl"),
        '\u{FB03}' => out.push_str("ffi"),
        '\u{FB04}' => out.push_str("ffl"),
        '\u{FB05}' | '\u{FB06}' => out.push_str("st"),
        '\u{FB13}' => out.push_str("\u{0574}\u{0576}"),
        '\u{FB14}' => out.push_str("\u{0574}\u{0565}"),
        '\u{FB15}' => out.push_str("\u{0574}\u{056B}"),
        '\u{FB16}' => out.push_str("\u{057E}\u{0576}"),
        '\u{FB17}' => out.push_str("\u{0574}\u{056D}"),
        _ => {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
        }
    }
}

/// 将字符串按完整 Unicode CaseFolding（C + F）折叠为检索规整串。
pub(crate) fn fold_case(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        fold_char_into(ch, &mut out);
    }
    out
}
