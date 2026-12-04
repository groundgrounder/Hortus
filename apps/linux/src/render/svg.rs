// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! SVG 安全清洗与 knowledge-vault 路径边界校验。

use std::fmt::Write as _;
use std::path::PathBuf;

/// 校验路径是否经过符号链接还原并严格处于目标知识库根目录之内。
pub fn checked_within_vault(path: &str, vault_root: &str) -> Option<PathBuf> {
    if path.is_empty() || vault_root.is_empty() {
        return None;
    }
    let root = std::fs::canonicalize(vault_root).ok()?;
    let target = std::fs::canonicalize(path).ok()?;
    target.starts_with(&root).then_some(target)
}

#[derive(Debug)]
pub struct SvgSanitizeOutcome {
    pub bytes: Vec<u8>,
    pub stripped_external_refs: usize,
    pub stripped_scripts: usize,
}

fn is_allowed_svg_uri(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return true;
    }
    if trimmed.starts_with('#') && trimmed.len() > 1 && !trimmed.contains(['\n', '\r']) {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    lower.starts_with("data:image/png;base64,")
        || lower.starts_with("data:image/jpeg;base64,")
        || lower.starts_with("data:image/jpg;base64,")
        || lower.starts_with("data:image/gif;base64,")
        || lower.starts_with("data:image/webp;base64,")
}

fn strip_css_comments(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        if let Some(q) = quote {
            if bytes[i] == b'\\' && i + 1 < bytes.len() {
                let ch = input[i..].chars().next().unwrap();
                out.push(ch);
                i += ch.len_utf8();
                if i < bytes.len() {
                    let next = input[i..].chars().next().unwrap();
                    out.push(next);
                    i += next.len_utf8();
                }
                continue;
            }
            if bytes[i] == q {
                quote = None;
            }
            let ch = input[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }
        if bytes[i] == b'\'' || bytes[i] == b'"' {
            quote = Some(bytes[i]);
            out.push(bytes[i] as char);
            i += 1;
            continue;
        }
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            if i + 1 < bytes.len() {
                i += 2;
            } else {
                i = bytes.len();
            }
            continue;
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// 跨行扫描 CSS/表现属性：剥离全部 `@import` 与非 `#fragment` 的 `url(...)`。
fn sanitize_css_and_urls(input: &str) -> (String, usize) {
    let cleaned = strip_css_comments(input);
    let bytes = cleaned.as_bytes();
    let mut out = String::with_capacity(cleaned.len());
    let mut stripped = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        // 识别 @import（忽略大小写，跨行直到 ';' 或 '}'）
        if bytes[i] == b'@'
            && cleaned[i..].len() >= 7
            && cleaned[i..i + 7].eq_ignore_ascii_case("@import")
            && (i + 7 == bytes.len()
                || !bytes[i + 7].is_ascii_alphanumeric() && bytes[i + 7] != b'-')
        {
            stripped += 1;
            i += 7;
            let mut quote: Option<u8> = None;
            let mut paren_depth = 0usize;
            while i < bytes.len() {
                let b = bytes[i];
                if let Some(q) = quote {
                    if b == b'\\' && i + 1 < bytes.len() {
                        i += 2;
                        continue;
                    }
                    if b == q {
                        quote = None;
                    }
                    i += 1;
                    continue;
                }
                match b {
                    b'\'' | b'"' => {
                        quote = Some(b);
                        i += 1;
                    }
                    b'(' => {
                        paren_depth += 1;
                        i += 1;
                    }
                    b')' => {
                        paren_depth = paren_depth.saturating_sub(1);
                        i += 1;
                    }
                    b';' if paren_depth == 0 => {
                        i += 1;
                        break;
                    }
                    b'}' if paren_depth == 0 => {
                        break;
                    }
                    _ => i += 1,
                }
            }
            continue;
        }

        // 识别 url(...)（忽略大小写，支持跨行与引号）
        let prev_is_ident = i > 0
            && (bytes[i - 1].is_ascii_alphanumeric()
                || bytes[i - 1] == b'-'
                || bytes[i - 1] == b'_');
        if !prev_is_ident
            && cleaned[i..].len() >= 4
            && cleaned[i..i + 3].eq_ignore_ascii_case("url")
        {
            let mut j = i + 3;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'(' {
                let inner_start = j + 1;
                let mut k = inner_start;
                let mut quote: Option<u8> = None;
                while k < bytes.len() {
                    let b = bytes[k];
                    if let Some(q) = quote {
                        if b == b'\\' && k + 1 < bytes.len() {
                            k += 2;
                            continue;
                        }
                        if b == q {
                            quote = None;
                        }
                        k += 1;
                        continue;
                    }
                    if b == b'\'' || b == b'"' {
                        quote = Some(b);
                        k += 1;
                        continue;
                    }
                    if b == b')' {
                        break;
                    }
                    k += 1;
                }
                let raw_inner = cleaned[inner_start..k].trim();
                let unquoted = if (raw_inner.starts_with('"') && raw_inner.ends_with('"')
                    || raw_inner.starts_with('\'') && raw_inner.ends_with('\''))
                    && raw_inner.len() >= 2
                {
                    raw_inner[1..raw_inner.len() - 1].trim()
                } else {
                    raw_inner
                };
                if unquoted.starts_with('#')
                    && unquoted.len() > 1
                    && !unquoted.contains(['\n', '\r'])
                {
                    out.push_str("url(");
                    out.push_str(unquoted);
                    out.push(')');
                } else {
                    stripped += 1;
                    out.push_str("none");
                }
                i = if k < bytes.len() && bytes[k] == b')' {
                    k + 1
                } else {
                    k
                };
                continue;
            }
        }

        let ch = cleaned[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    (out, stripped)
}

fn escape_xml_text(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn escape_xml_attr(s: &str) -> String {
    escape_xml_text(s)
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

const MAX_SVG_DEPTH: usize = 256;

/// 在内存中解析并清洗本地 SVG：删除脚本、事件处理器与外部 URL，确保零联网加载。
pub fn sanitize_svg_bytes(raw: &[u8]) -> Result<SvgSanitizeOutcome, String> {
    let text = std::str::from_utf8(raw)
        .map_err(|_| crate::i18n::tr(crate::i18n::Key::SvgInvalidUtf8).to_string())?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let doc = roxmltree::Document::parse(text)
        .map_err(|e| crate::i18n::fmt1(crate::i18n::Key::SvgXmlParseFailed, e))?;
    let root = doc.root_element();
    if !root.tag_name().name().eq_ignore_ascii_case("svg") {
        return Err(crate::i18n::tr(crate::i18n::Key::SvgMissingRoot).into());
    }

    let mut stripped_external_refs = 0usize;
    let mut stripped_scripts = 0usize;
    let mut out = String::with_capacity(text.len());

    fn emit_node(
        node: roxmltree::Node<'_, '_>,
        depth: usize,
        in_scope_ns: &[(String, String)],
        out: &mut String,
        stripped_ext: &mut usize,
        stripped_scripts: &mut usize,
    ) -> Result<(), String> {
        if depth > MAX_SVG_DEPTH {
            return Err("SVG nesting depth exceeds limit".into());
        }
        match node.node_type() {
            roxmltree::NodeType::Element => {
                let tag = node.tag_name().name();
                if matches!(
                    tag.to_ascii_lowercase().as_str(),
                    "script" | "foreignobject" | "iframe" | "embed" | "object" | "audio" | "video"
                ) {
                    *stripped_scripts += 1;
                    return Ok(());
                }
                let mut local_scope = in_scope_ns.to_vec();
                let tag_qname = match node.tag_name().namespace() {
                    Some("http://www.w3.org/2000/svg") | None => tag.to_string(),
                    Some(uri) => node
                        .namespaces()
                        .find(|ns| ns.uri() == uri)
                        .and_then(|ns| ns.name())
                        .filter(|p| !p.is_empty())
                        .map(|p| format!("{p}:{tag}"))
                        .unwrap_or_else(|| tag.to_string()),
                };
                let _ = write!(out, "<{tag_qname}");
                let mut emitted_xmlns = false;
                let mut emitted_xlink = local_scope.iter().any(|(p, _)| p == "xlink");
                if let Some(ns) = node.tag_name().namespace()
                    && (node.is_root() || tag == "svg")
                {
                    let _ = write!(out, " xmlns=\"{}\"", escape_xml_attr(ns));
                    emitted_xmlns = true;
                } else if tag == "svg" {
                    out.push_str(" xmlns=\"http://www.w3.org/2000/svg\"");
                    emitted_xmlns = true;
                }

                for ns in node.namespaces() {
                    match ns.name() {
                        Some("xml") | Some("xmlns") => {}
                        Some(prefix) => {
                            let already = local_scope
                                .iter()
                                .any(|(p, u)| p == prefix && u == ns.uri());
                            if !already {
                                if prefix == "xlink" {
                                    emitted_xlink = true;
                                }
                                let _ = write!(
                                    out,
                                    " xmlns:{prefix}=\"{}\"",
                                    escape_xml_attr(ns.uri())
                                );
                                local_scope.push((prefix.to_string(), ns.uri().to_string()));
                            }
                        }
                        None if (tag == "svg" || node.is_root()) && !emitted_xmlns => {
                            emitted_xmlns = true;
                            let _ = write!(out, " xmlns=\"{}\"", escape_xml_attr(ns.uri()));
                        }
                        None => {}
                    }
                }

                for attr in node.attributes() {
                    let local = attr.name();
                    let local_lower = local.to_ascii_lowercase();
                    if local_lower.starts_with("on") {
                        *stripped_scripts += 1;
                        continue;
                    }
                    let qname = match attr.namespace() {
                        Some("http://www.w3.org/1999/xlink") => {
                            if !emitted_xlink {
                                emitted_xlink = true;
                                out.push_str(" xmlns:xlink=\"http://www.w3.org/1999/xlink\"");
                                local_scope.push((
                                    "xlink".to_string(),
                                    "http://www.w3.org/1999/xlink".to_string(),
                                ));
                            }
                            format!("xlink:{local}")
                        }
                        Some("http://www.w3.org/XML/1998/namespace") => format!("xml:{local}"),
                        Some(uri) => {
                            if let Some((prefix, _)) =
                                local_scope.iter().rev().find(|(_, u)| u == uri)
                            {
                                format!("{prefix}:{local}")
                            } else {
                                local.to_string()
                            }
                        }
                        None => local.to_string(),
                    };
                    let lower = qname.to_ascii_lowercase();
                    let val = attr.value();
                    if matches!(
                        lower.as_str(),
                        "href" | "xlink:href" | "src" | "action" | "formaction"
                    ) {
                        if !is_allowed_svg_uri(val) {
                            *stripped_ext += 1;
                            continue;
                        }
                        let _ = write!(out, " {qname}=\"{}\"", escape_xml_attr(val));
                        continue;
                    }
                    if lower == "style" {
                        let (cleaned, n) = sanitize_css_and_urls(val);
                        *stripped_ext += n;
                        if !cleaned.trim().is_empty() {
                            let _ = write!(out, " style=\"{}\"", escape_xml_attr(&cleaned));
                        }
                        continue;
                    }
                    let val_lower = val.to_ascii_lowercase();
                    if val_lower.contains("url(")
                        || val_lower.contains("url ")
                        || val_lower.contains("@import")
                    {
                        let (cleaned, n) = sanitize_css_and_urls(val);
                        *stripped_ext += n;
                        if n > 0 {
                            continue;
                        }
                        let _ = write!(out, " {qname}=\"{}\"", escape_xml_attr(&cleaned));
                        continue;
                    }
                    let _ = write!(out, " {qname}=\"{}\"", escape_xml_attr(val));
                }
                if tag == "svg" && !emitted_xlink && text_uses_xlink(node) {
                    out.push_str(" xmlns:xlink=\"http://www.w3.org/1999/xlink\"");
                    local_scope.push((
                        "xlink".to_string(),
                        "http://www.w3.org/1999/xlink".to_string(),
                    ));
                }
                out.push('>');
                for child in node.children() {
                    if tag.eq_ignore_ascii_case("style") && child.is_text() {
                        let raw_css = child.text().unwrap_or("");
                        let (cleaned, n) = sanitize_css_and_urls(raw_css);
                        *stripped_ext += n;
                        out.push_str(&escape_xml_text(&cleaned));
                    } else {
                        emit_node(
                            child,
                            depth + 1,
                            &local_scope,
                            out,
                            stripped_ext,
                            stripped_scripts,
                        )?;
                    }
                }
                let _ = write!(out, "</{tag_qname}>");
            }
            roxmltree::NodeType::Text => {
                if let Some(txt) = node.text() {
                    out.push_str(&escape_xml_text(txt));
                }
            }
            _ => {}
        }
        Ok(())
    }

    emit_node(
        root,
        0,
        &[],
        &mut out,
        &mut stripped_external_refs,
        &mut stripped_scripts,
    )?;
    roxmltree::Document::parse(&out)
        .map_err(|e| crate::i18n::fmt1(crate::i18n::Key::SvgXmlParseFailed, e))?;
    Ok(SvgSanitizeOutcome {
        bytes: out.into_bytes(),
        stripped_external_refs,
        stripped_scripts,
    })
}

fn text_uses_xlink(node: roxmltree::Node<'_, '_>) -> bool {
    node.descendants().any(|d| {
        d.attributes()
            .any(|a| a.namespace() == Some("http://www.w3.org/1999/xlink"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_svg_strips_scripts_event_handlers_and_external_urls() {
        let raw = br##"<svg xmlns="http://www.w3.org/2000/svg" onload="alert(1)" width="64" height="64">
  <script>fetch("https://evil.example/")</script>
  <style>@import url("https://evil.example/a.css"); rect { fill: #3b82f6; }</style>
  <a href="https://evil.example/click"><rect x="4" y="4" width="56" height="56" onclick="evil()"/></a>
  <image href="https://evil.example/tracker.png" width="10" height="10"/>
</svg>"##;
        let out = sanitize_svg_bytes(raw).expect("valid SVG parses cleanly");
        let text = String::from_utf8(out.bytes).unwrap();
        assert!(!text.contains("<script"));
        assert!(!text.contains("onload="));
        assert!(!text.contains("onclick="));
        assert!(!text.contains("https://evil.example"));
        assert!(out.stripped_scripts >= 3);
        assert!(out.stripped_external_refs >= 3);
        assert!(text.contains("<rect"));
    }

    #[test]
    fn checked_within_vault_blocks_escape() {
        let dir = tempfile::tempdir().unwrap();
        let inside = dir.path().join("ok.png");
        std::fs::write(&inside, b"png").unwrap();
        let outside = tempfile::NamedTempFile::new().unwrap();
        assert!(
            checked_within_vault(inside.to_str().unwrap(), dir.path().to_str().unwrap()).is_some()
        );
        assert!(
            checked_within_vault(
                outside.path().to_str().unwrap(),
                dir.path().to_str().unwrap()
            )
            .is_none()
        );
    }

    #[test]
    fn sanitize_svg_rejects_excessive_nesting_depth() {
        let mut raw = String::from(r#"<svg xmlns="http://www.w3.org/2000/svg">"#);
        for _ in 0..300 {
            raw.push_str("<g>");
        }
        raw.push_str("<rect width=\"1\" height=\"1\"/>");
        for _ in 0..300 {
            raw.push_str("</g>");
        }
        raw.push_str("</svg>");
        assert!(sanitize_svg_bytes(raw.as_bytes()).is_err());
    }

    #[test]
    fn sanitize_svg_preserves_xlink_prefix_and_strips_external_xlink_href() {
        let raw = br##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="40" height="40">
  <defs><rect id="box" width="10" height="10"/></defs>
  <use xlink:href="#box"/>
  <a xlink:href="https://evil.example/jump"><rect width="5" height="5"/></a>
</svg>"##;
        let out = sanitize_svg_bytes(raw).expect("valid SVG with xlink prefix");
        let text = String::from_utf8(out.bytes).unwrap();
        assert!(text.contains(r#"xmlns:xlink="http://www.w3.org/1999/xlink""#));
        assert!(text.contains(r##"xlink:href="#box""##));
        assert!(!text.contains("https://evil.example"));
        assert!(out.stripped_external_refs >= 1);
        roxmltree::Document::parse(&text).expect("sanitized SVG stays well-formed XML");
    }

    #[test]
    fn l17b_f21_svg_sanitizes_multiline_style_presentation_attrs_data_svg_and_local_xmlns() {
        let raw = br##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="80" height="80">
  <defs>
    <linearGradient id="localGrad"><stop offset="0%" stop-color="#111"/></linearGradient>
  </defs>
  <style>
    rect {
      fill: url(
        "https://evil.example/multiline.svg#g"
      );
      stroke: url(#localGrad);
    }
    @import
      url("https://evil.example/ext.css");
  </style>
  <rect x="0" y="0" width="20" height="20" fill="url(https://evil.example/attr.svg#a)" filter="url(file:///etc/passwd)" stroke="url(#localGrad)"/>
  <image href="data:image/svg+xml;base64,PHN2Zz48L3N2Zz4=" width="10" height="10"/>
  <image xlink:href="smb://evil.example/share/a.png" width="10" height="10"/>
  <image href="data:image/png;base64,iVBORw0KGgo=" width="10" height="10"/>
  <g xmlns:custom="urn:hortus:test" custom:role="badge"><rect width="5" height="5"/></g>
</svg>"##;
        let out = sanitize_svg_bytes(raw).expect("local xmlns SVG should remain valid XML");
        let text = String::from_utf8(out.bytes).unwrap();
        assert!(!text.contains("https://evil.example"));
        assert!(!text.contains("file:///etc/passwd"));
        assert!(!text.contains("data:image/svg+xml"));
        assert!(!text.contains("smb://"));
        assert!(!text.contains("@import"));
        assert!(text.contains("url(#localGrad)"), "合法内部锚点应保留");
        assert!(
            text.contains("data:image/png;base64,iVBORw0KGgo="),
            "合法非 SVG 光栅 data URI 应保留"
        );
        assert!(
            text.contains(r#"xmlns:custom="urn:hortus:test""#)
                && text.contains(r#"custom:role="badge""#),
            "子元素局部 xmlns:prefix 声明应保留"
        );
        assert!(out.stripped_external_refs >= 5);
        roxmltree::Document::parse(&text).expect("sanitized SVG must be well-formed XML");
        eprintln!(
            "PASS [non-skipped]: l17b_f21_svg_sanitizes_multiline_style_presentation_attrs_data_svg_and_local_xmlns"
        );
    }
}
