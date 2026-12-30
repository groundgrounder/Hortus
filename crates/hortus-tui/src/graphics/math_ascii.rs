// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Clean Unicode math fallback for terminals without inline image support.

const MAX_MATH_INPUT_BYTES: usize = 16 * 1024;
const MAX_MATH_RECURSION_DEPTH: usize = 64;

pub fn latex_to_unicode(input: &str) -> String {
    let bounded = truncate_utf8(input.trim(), MAX_MATH_INPUT_BYTES);
    let raw = latex_to_unicode_depth(bounded, 0);
    raw.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace('\u{001F}', "  ")
}

fn truncate_utf8(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn latex_to_unicode_depth(input: &str, depth: usize) -> String {
    if depth >= MAX_MATH_RECURSION_DEPTH {
        return String::new();
    }
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    let mut out = String::new();
    while i < chars.len() {
        match chars[i] {
            '\\' => {
                i += 1;
                if i >= chars.len() {
                    break;
                }
                if !chars[i].is_ascii_alphabetic() {
                    match chars[i] {
                        ',' | ';' | '!' => out.push(' '),
                        '|' => out.push('‖'),
                        '{' | '}' | '\\' => out.push(chars[i]),
                        other => out.push(other),
                    }
                    i += 1;
                    continue;
                }
                let start = i;
                while i < chars.len() && chars[i].is_ascii_alphabetic() {
                    i += 1;
                }
                let cmd: String = chars[start..i].iter().collect();
                match cmd.as_str() {
                    "text" | "operatorname" => {
                        if let Some((group, next)) = take_brace_group(&chars, i) {
                            out.push_str(&group);
                            i = next;
                        }
                    }
                    "mathrm" | "mathbf" | "mathit" | "mathcal" | "mathbb" => {
                        if let Some((group, next)) = take_brace_group(&chars, i) {
                            out.push_str(&latex_to_unicode_depth(&group, depth + 1));
                            i = next;
                        }
                    }
                    "left" | "right" | "big" | "Big" | "bigg" | "Bigg" => {}
                    "frac" | "dfrac" | "tfrac" => {
                        if let Some((num, n1)) = take_brace_group(&chars, i)
                            && let Some((den, n2)) = take_brace_group(&chars, n1)
                        {
                            out.push_str(&latex_to_unicode_depth(&num, depth + 1));
                            out.push('/');
                            out.push_str(&latex_to_unicode_depth(&den, depth + 1));
                            i = n2;
                        }
                    }
                    "sqrt" => {
                        out.push('√');
                        if let Some((inner, next)) = take_brace_group(&chars, i) {
                            out.push('(');
                            out.push_str(&latex_to_unicode_depth(&inner, depth + 1));
                            out.push(')');
                            i = next;
                        }
                    }
                    "sum" => out.push('∑'),
                    "prod" => out.push('∏'),
                    "int" => out.push('∫'),
                    "iint" => out.push('∬'),
                    "oint" => out.push('∮'),
                    "infty" => out.push('∞'),
                    "nabla" => out.push('∇'),
                    "partial" => out.push('∂'),
                    "cdot" => out.push('·'),
                    "times" => out.push('×'),
                    "div" => out.push('÷'),
                    "pm" => out.push('±'),
                    "mp" => out.push('∓'),
                    "le" | "leq" => out.push('≤'),
                    "ge" | "geq" => out.push('≥'),
                    "ne" | "neq" => out.push('≠'),
                    "approx" => out.push('≈'),
                    "equiv" => out.push('≡'),
                    "sim" => out.push('∼'),
                    "to" | "rightarrow" => out.push('→'),
                    "leftarrow" => out.push('←'),
                    "Rightarrow" => out.push('⇒'),
                    "in" => out.push('∈'),
                    "notin" => out.push('∉'),
                    "subset" => out.push('⊂'),
                    "subseteq" => out.push('⊆'),
                    "cup" => out.push('∪'),
                    "cap" => out.push('∩'),
                    "forall" => out.push('∀'),
                    "exists" => out.push('∃'),
                    "alpha" => out.push('α'),
                    "beta" => out.push('β'),
                    "gamma" => out.push('γ'),
                    "delta" => out.push('δ'),
                    "epsilon" | "varepsilon" => out.push('ε'),
                    "zeta" => out.push('ζ'),
                    "eta" => out.push('η'),
                    "theta" | "vartheta" => out.push('θ'),
                    "iota" => out.push('ι'),
                    "kappa" => out.push('κ'),
                    "lambda" => out.push('λ'),
                    "mu" => out.push('μ'),
                    "nu" => out.push('ν'),
                    "xi" => out.push('ξ'),
                    "pi" => out.push('π'),
                    "rho" => out.push('ρ'),
                    "sigma" => out.push('σ'),
                    "tau" => out.push('τ'),
                    "upsilon" => out.push('υ'),
                    "phi" | "varphi" => out.push('φ'),
                    "chi" => out.push('χ'),
                    "psi" => out.push('ψ'),
                    "omega" => out.push('ω'),
                    "Gamma" => out.push('Γ'),
                    "Delta" => out.push('Δ'),
                    "Theta" => out.push('Θ'),
                    "Lambda" => out.push('Λ'),
                    "Xi" => out.push('Ξ'),
                    "Pi" => out.push('Π'),
                    "Sigma" => out.push('Σ'),
                    "Phi" => out.push('Φ'),
                    "Psi" => out.push('Ψ'),
                    "Omega" => out.push('Ω'),
                    "quad" => out.push('\u{001F}'),
                    "qquad" => out.push_str("\u{001F}\u{001F}"),
                    other => out.push_str(other),
                }
                if matches!(
                    cmd.as_str(),
                    "nabla"
                        | "partial"
                        | "alpha"
                        | "beta"
                        | "gamma"
                        | "delta"
                        | "epsilon"
                        | "varepsilon"
                        | "zeta"
                        | "eta"
                        | "theta"
                        | "vartheta"
                        | "iota"
                        | "kappa"
                        | "lambda"
                        | "mu"
                        | "nu"
                        | "xi"
                        | "pi"
                        | "rho"
                        | "sigma"
                        | "tau"
                        | "upsilon"
                        | "phi"
                        | "varphi"
                        | "chi"
                        | "psi"
                        | "omega"
                        | "Gamma"
                        | "Delta"
                        | "Theta"
                        | "Lambda"
                        | "Xi"
                        | "Pi"
                        | "Sigma"
                        | "Phi"
                        | "Psi"
                        | "Omega"
                ) {
                    while i < chars.len() && chars[i] == ' ' {
                        i += 1;
                    }
                }
            }
            '^' => {
                i += 1;
                if let Some((arg, next)) = take_script_arg(&chars, i) {
                    let converted = latex_to_unicode_depth(&arg, depth + 1);
                    for ch in converted.chars() {
                        out.push(to_superscript(ch).unwrap_or(ch));
                    }
                    i = next;
                }
            }
            '_' => {
                i += 1;
                if let Some((arg, next)) = take_script_arg(&chars, i) {
                    let converted = latex_to_unicode_depth(&arg, depth + 1);
                    for ch in converted.chars() {
                        out.push(to_subscript(ch).unwrap_or(ch));
                    }
                    i = next;
                }
            }
            '{' | '}' => {
                i += 1;
            }
            other => {
                out.push(other);
                i += 1;
            }
        }
    }
    out
}

fn take_brace_group(chars: &[char], mut i: usize) -> Option<(String, usize)> {
    while i < chars.len() && chars[i].is_whitespace() {
        i += 1;
    }
    if chars.get(i) != Some(&'{') {
        return None;
    }
    i += 1;
    let mut depth = 1usize;
    let mut buf = String::new();
    while i < chars.len() && depth > 0 {
        if chars[i] == '\\' && matches!(chars.get(i + 1), Some('{' | '}' | '\\')) {
            buf.push('\\');
            buf.push(chars[i + 1]);
            i += 2;
            continue;
        }
        match chars[i] {
            '{' => {
                depth += 1;
                buf.push('{');
            }
            '}' => {
                depth -= 1;
                if depth > 0 {
                    buf.push('}');
                }
            }
            ch => buf.push(ch),
        }
        i += 1;
    }
    Some((buf, i))
}

fn take_script_arg(chars: &[char], mut i: usize) -> Option<(String, usize)> {
    while i < chars.len() && chars[i].is_whitespace() {
        i += 1;
    }
    if chars.get(i) == Some(&'{') {
        return take_brace_group(chars, i);
    }
    if chars.get(i) == Some(&'\\') {
        let start = i;
        i += 1;
        if i < chars.len() && chars[i].is_ascii_alphabetic() {
            while i < chars.len() && chars[i].is_ascii_alphabetic() {
                i += 1;
            }
            return Some((chars[start..i].iter().collect(), i));
        } else if i < chars.len() {
            i += 1;
            return Some((chars[start..i].iter().collect(), i));
        }
    }
    let ch = *chars.get(i)?;
    Some((ch.to_string(), i + 1))
}

fn to_superscript(ch: char) -> Option<char> {
    Some(match ch {
        '0' => '⁰',
        '1' => '¹',
        '2' => '²',
        '3' => '³',
        '4' => '⁴',
        '5' => '⁵',
        '6' => '⁶',
        '7' => '⁷',
        '8' => '⁸',
        '9' => '⁹',
        '+' => '⁺',
        '-' => '⁻',
        '=' => '⁼',
        '(' => '⁽',
        ')' => '⁾',
        'n' => 'ⁿ',
        'i' => 'ⁱ',
        'T' => 'ᵀ',
        _ => return None,
    })
}

fn to_subscript(ch: char) -> Option<char> {
    Some(match ch {
        '0' => '₀',
        '1' => '₁',
        '2' => '₂',
        '3' => '₃',
        '4' => '₄',
        '5' => '₅',
        '6' => '₆',
        '7' => '₇',
        '8' => '₈',
        '9' => '₉',
        '+' => '₊',
        '-' => '₋',
        '=' => '₌',
        '(' => '₍',
        ')' => '₎',
        'a' => 'ₐ',
        'e' => 'ₑ',
        'i' => 'ᵢ',
        'j' => 'ⱼ',
        'k' => 'ₖ',
        'm' => 'ₘ',
        'n' => 'ₙ',
        'o' => 'ₒ',
        'p' => 'ₚ',
        'r' => 'ᵣ',
        's' => 'ₛ',
        't' => 'ₜ',
        'u' => 'ᵤ',
        'v' => 'ᵥ',
        'x' => 'ₓ',
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_common_latex_formulas_to_unicode() {
        assert_eq!(latex_to_unicode(r"\Delta t \le 16\text{ ms}"), "Δt ≤ 16 ms");
        assert!(latex_to_unicode(r"\sum_{i=1}^{n} w_i \cdot \nabla f_i(\theta)").contains("∑ᵢ₌₁ⁿ"));
        assert!(latex_to_unicode(r"\int_0^1 x^2\,dx").contains("∫₀¹"));
    }
}
