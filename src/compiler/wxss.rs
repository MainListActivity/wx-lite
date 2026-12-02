use std::fs;
use std::path::Path;

use glass_easel_stylesheet_compiler::error::ParseErrorLevel;
use glass_easel_stylesheet_compiler::{StyleSheetOptions, StyleSheetTransformer};

use super::project::resolve_rel_path;
use super::Diagnostic;

pub fn compile_wxss_file(
    dist_dir: &Path,
    rel_path: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> String {
    let mut stack = Vec::new();
    let expanded = expand_imports_recursive(dist_dir, rel_path, &mut stack, diagnostics);
    validate_wxss(rel_path, &expanded, diagnostics);
    transform_wxss(&expanded)
}

pub fn compile_wxss_source(
    rel_path: &str,
    source: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> String {
    validate_wxss(rel_path, source, diagnostics);
    transform_wxss(source)
}

fn validate_wxss(rel_path: &str, css: &str, diagnostics: &mut Vec<Diagnostic>) {
    let transformer = StyleSheetTransformer::from_css(rel_path, css, StyleSheetOptions::default());
    for err in transformer.warnings() {
        let level = match err.level() {
            ParseErrorLevel::Error | ParseErrorLevel::Fatal => Some("error"),
            ParseErrorLevel::Warn => Some("warning"),
            ParseErrorLevel::Note => None,
        };
        if let Some(level) = level {
            diagnostics.push(Diagnostic {
                level: level.to_string(),
                file: rel_path.to_string(),
                line: err.location.start.line + 1,
                column: err.location.start.utf16_col + 1,
                message: err.kind.to_string(),
            });
        }
    }
}

fn expand_imports_recursive(
    dist_dir: &Path,
    rel_path: &str,
    stack: &mut Vec<String>,
    diagnostics: &mut Vec<Diagnostic>,
) -> String {
    if stack.iter().any(|p| p == rel_path) {
        diagnostics.push(Diagnostic::warning(
            rel_path,
            1,
            1,
            format!("Circular @import detected: {}", rel_path),
        ));
        return String::new();
    }

    let full_path = dist_dir.join(rel_path);
    let source = match fs::read_to_string(&full_path) {
        Ok(s) => s,
        Err(err) => {
            diagnostics.push(Diagnostic::error(
                rel_path,
                1,
                1,
                format!("Failed to read WXSS file {}: {}", rel_path, err),
            ));
            return String::new();
        }
    };

    stack.push(rel_path.to_string());
    let mut out = String::with_capacity(source.len());
    let bytes = source.as_bytes();
    let mut i = 0usize;
    let mut line = 1u32;
    let mut col = 1u32;

    while i < bytes.len() {
        // Comments
        if bytes[i] == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            let start = i;
            i += 2;
            col += 2;
            while i < bytes.len() {
                if bytes[i] == b'*' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
                    i += 2;
                    col += 2;
                    break;
                }
                advance_pos(&source[i..], &mut i, &mut line, &mut col);
            }
            out.push_str(&source[start..i]);
            continue;
        }

        // Quoted strings
        if bytes[i] == b'"' || bytes[i] == b'\'' {
            let start = i;
            let quote = bytes[i];
            i += 1;
            col += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    i += 1;
                    col += 1;
                    advance_pos(&source[i..], &mut i, &mut line, &mut col);
                    continue;
                }
                if bytes[i] == quote {
                    i += 1;
                    col += 1;
                    break;
                }
                advance_pos(&source[i..], &mut i, &mut line, &mut col);
            }
            out.push_str(&source[start..i]);
            continue;
        }

        // @import "..." or @import '...'
        if bytes[i] == b'@' && source[i..].starts_with("@import") {
            let after_kw = i + "@import".len();
            let kw_ok = after_kw >= bytes.len()
                || !(bytes[after_kw].is_ascii_alphanumeric()
                    || bytes[after_kw] == b'-'
                    || bytes[after_kw] == b'_');
            if kw_ok {
                if let Some((target, end_idx)) = parse_import_statement(&source, after_kw) {
                    let resolved = resolve_rel_path(rel_path, &target);
                    let target_rel = if dist_dir.join(&resolved).is_file() {
                        resolved
                    } else if !resolved.ends_with(".wxss") {
                        format!("{}.wxss", resolved)
                    } else {
                        resolved
                    };

                    if !dist_dir.join(&target_rel).is_file() {
                        diagnostics.push(Diagnostic::error(
                            rel_path,
                            line,
                            col,
                            format!("Missing @import WXSS file: {}", target_rel),
                        ));
                    } else {
                        let imported_css =
                            expand_imports_recursive(dist_dir, &target_rel, stack, diagnostics);
                        out.push_str(&imported_css);
                        if !imported_css.ends_with('\n') && !imported_css.is_empty() {
                            out.push('\n');
                        }
                    }
                    // Advance line/col across consumed @import statement
                    while i < end_idx {
                        advance_pos(&source[i..], &mut i, &mut line, &mut col);
                    }
                    continue;
                }
            }
        }

        let start = i;
        advance_pos(&source[i..], &mut i, &mut line, &mut col);
        out.push_str(&source[start..i]);
    }

    stack.pop();
    out
}

fn advance_pos(rest: &str, idx: &mut usize, line: &mut u32, col: &mut u32) {
    if let Some(ch) = rest.chars().next() {
        *idx += ch.len_utf8();
        if ch == '\n' {
            *line += 1;
            *col = 1;
        } else {
            *col += 1;
        }
    }
}

fn parse_import_statement(source: &str, mut idx: usize) -> Option<(String, usize)> {
    let bytes = source.as_bytes();
    while idx < bytes.len() && bytes[idx].is_ascii_whitespace() {
        idx += 1;
    }
    if idx >= bytes.len() {
        return None;
    }
    let quote = bytes[idx];
    if quote != b'"' && quote != b'\'' {
        return None;
    }
    idx += 1;
    let str_start = idx;
    while idx < bytes.len() {
        if bytes[idx] == b'\\' && idx + 1 < bytes.len() {
            idx += 2;
            continue;
        }
        if bytes[idx] == quote {
            break;
        }
        idx += 1;
    }
    if idx >= bytes.len() {
        return None;
    }
    let target = source[str_start..idx].to_string();
    idx += 1; // closing quote
    while idx < bytes.len() && bytes[idx].is_ascii_whitespace() {
        idx += 1;
    }
    if idx < bytes.len() && bytes[idx] == b';' {
        idx += 1;
    }
    Some((target, idx))
}

pub fn transform_wxss(css: &str) -> String {
    let mapped = map_page_selectors(css);
    convert_rpx_units(&mapped)
}

fn map_page_selectors(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    transform_rule_list(css, 0, css.len(), &mut out);
    out
}

fn skip_comment(s: &str, mut i: usize) -> usize {
    let bytes = s.as_bytes();
    i += 2;
    while i < bytes.len() {
        if bytes[i] == b'*' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            return i + 2;
        }
        i += 1;
    }
    bytes.len()
}

fn skip_string(s: &str, mut i: usize) -> usize {
    let bytes = s.as_bytes();
    let quote = bytes[i];
    i += 1;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if bytes[i] == quote {
            return i + 1;
        }
        i += 1;
    }
    bytes.len()
}

fn find_matching_brace(s: &str, open_brace_idx: usize, limit: usize) -> usize {
    let bytes = s.as_bytes();
    let mut i = open_brace_idx + 1;
    let mut depth = 1usize;
    while i < limit {
        if bytes[i] == b'/' && i + 1 < limit && bytes[i + 1] == b'*' {
            i = skip_comment(s, i);
        } else if bytes[i] == b'"' || bytes[i] == b'\'' {
            i = skip_string(s, i);
        } else if bytes[i] == b'{' {
            depth += 1;
            i += 1;
        } else if bytes[i] == b'}' {
            depth -= 1;
            i += 1;
            if depth == 0 {
                return i;
            }
        } else {
            i += 1;
        }
    }
    limit
}

fn transform_rule_list(css: &str, mut i: usize, limit: usize, out: &mut String) {
    let bytes = css.as_bytes();
    while i < limit {
        // Whitespace
        if bytes[i].is_ascii_whitespace() {
            let start = i;
            while i < limit && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            out.push_str(&css[start..i]);
            continue;
        }
        // Comment
        if bytes[i] == b'/' && i + 1 < limit && bytes[i + 1] == b'*' {
            let end = skip_comment(css, i).min(limit);
            out.push_str(&css[i..end]);
            i = end;
            continue;
        }
        // Stray closing brace
        if bytes[i] == b'}' {
            out.push('}');
            i += 1;
            continue;
        }
        // At-rule
        if bytes[i] == b'@' {
            let start = i;
            i += 1;
            let kw_start = i;
            while i < limit && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'-') {
                i += 1;
            }
            let kw = css[kw_start..i].to_ascii_lowercase();
            let mut paren = 0usize;
            let mut bracket = 0usize;
            while i < limit {
                if bytes[i] == b'/' && i + 1 < limit && bytes[i + 1] == b'*' {
                    i = skip_comment(css, i).min(limit);
                } else if bytes[i] == b'"' || bytes[i] == b'\'' {
                    i = skip_string(css, i).min(limit);
                } else if bytes[i] == b'(' {
                    paren += 1;
                    i += 1;
                } else if bytes[i] == b')' {
                    paren = paren.saturating_sub(1);
                    i += 1;
                } else if bytes[i] == b'[' {
                    bracket += 1;
                    i += 1;
                } else if bytes[i] == b']' {
                    bracket = bracket.saturating_sub(1);
                    i += 1;
                } else if paren == 0 && bracket == 0 && (bytes[i] == b';' || bytes[i] == b'{') {
                    break;
                } else {
                    i += 1;
                }
            }
            if i < limit && bytes[i] == b'{' {
                out.push_str(&css[start..=i]);
                let close_end = find_matching_brace(css, i, limit);
                let inner_start = i + 1;
                let inner_end = if close_end > inner_start && bytes[close_end - 1] == b'}' {
                    close_end - 1
                } else {
                    close_end
                };
                if matches!(
                    kw.as_str(),
                    "media" | "supports" | "layer" | "document" | "container" | "scope"
                ) {
                    transform_rule_list(css, inner_start, inner_end, out);
                } else {
                    out.push_str(&css[inner_start..inner_end]);
                }
                if close_end > inner_end {
                    out.push('}');
                }
                i = close_end;
            } else {
                let end = if i < limit && bytes[i] == b';' {
                    i + 1
                } else {
                    i
                };
                out.push_str(&css[start..end]);
                i = end;
            }
            continue;
        }

        // Qualified rule: read selector list up to '{'
        let sel_start = i;
        let mut paren = 0usize;
        let mut bracket = 0usize;
        while i < limit {
            if bytes[i] == b'/' && i + 1 < limit && bytes[i + 1] == b'*' {
                i = skip_comment(css, i).min(limit);
            } else if bytes[i] == b'"' || bytes[i] == b'\'' {
                i = skip_string(css, i).min(limit);
            } else if bytes[i] == b'(' {
                paren += 1;
                i += 1;
            } else if bytes[i] == b')' {
                paren = paren.saturating_sub(1);
                i += 1;
            } else if bytes[i] == b'[' {
                bracket += 1;
                i += 1;
            } else if bytes[i] == b']' {
                bracket = bracket.saturating_sub(1);
                i += 1;
            } else if paren == 0 && bracket == 0 && (bytes[i] == b'{' || bytes[i] == b';') {
                break;
            } else {
                i += 1;
            }
        }

        if i < limit && bytes[i] == b'{' {
            let raw_selector = &css[sel_start..i];
            out.push_str(&rewrite_selector_list(raw_selector));
            let close_end = find_matching_brace(css, i, limit);
            out.push_str(&css[i..close_end]);
            i = close_end;
        } else {
            let end = if i < limit && bytes[i] == b';' {
                i + 1
            } else {
                i
            };
            out.push_str(&css[sel_start..end]);
            i = end;
        }
    }
}

fn rewrite_selector_list(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut parts: Vec<&str> = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    let mut paren = 0usize;
    let mut bracket = 0usize;

    while i < bytes.len() {
        if bytes[i] == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i = skip_comment(raw, i);
        } else if bytes[i] == b'"' || bytes[i] == b'\'' {
            i = skip_string(raw, i);
        } else if bytes[i] == b'(' {
            paren += 1;
            i += 1;
        } else if bytes[i] == b')' {
            paren = paren.saturating_sub(1);
            i += 1;
        } else if bytes[i] == b'[' {
            bracket += 1;
            i += 1;
        } else if bytes[i] == b']' {
            bracket = bracket.saturating_sub(1);
            i += 1;
        } else if paren == 0 && bracket == 0 && bytes[i] == b',' {
            parts.push(&raw[start..i]);
            i += 1;
            start = i;
        } else {
            i += 1;
        }
    }
    parts.push(&raw[start..]);

    let mut out = String::with_capacity(raw.len());
    for (idx, part) in parts.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        out.push_str(&rewrite_single_selector(part));
    }
    out
}

fn rewrite_single_selector(sel: &str) -> String {
    let positions = find_page_tag_positions(sel);
    if positions.is_empty() {
        return sel.to_string();
    }

    // Preserve leading/trailing whitespace cleanly
    let trimmed = sel.trim();
    if trimmed == "page" {
        let leading_ws_len = sel.find(|c: char| !c.is_whitespace()).unwrap_or(0);
        let trailing_ws_start = sel
            .rfind(|c: char| !c.is_whitespace())
            .map(|p| p + sel[p..].chars().next().unwrap().len_utf8())
            .unwrap_or(sel.len());
        return format!(
            "{}.wx-page-root, page{}",
            &sel[..leading_ws_len],
            &sel[trailing_ws_start..]
        );
    }

    let mut replaced = String::with_capacity(sel.len() + 16);
    let mut last = 0usize;
    for pos in positions {
        replaced.push_str(&sel[last..pos]);
        replaced.push_str(".wx-page-root");
        last = pos + 4;
    }
    replaced.push_str(&sel[last..]);

    let trailing_ws_start = sel
        .rfind(|c: char| !c.is_whitespace())
        .map(|p| p + sel[p..].chars().next().unwrap().len_utf8())
        .unwrap_or(sel.len());
    let replaced_trimmed_end = replaced.trim_end();
    let original_trimmed = sel.trim();
    format!(
        "{}, {}{}",
        replaced_trimmed_end,
        original_trimmed,
        &sel[trailing_ws_start..]
    )
}

fn is_css_ident_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b >= 0x80
}

fn find_page_tag_positions(sel: &str) -> Vec<usize> {
    let bytes = sel.as_bytes();
    let mut positions = Vec::new();
    let mut i = 0usize;
    let mut paren = 0usize;
    let mut bracket = 0usize;

    while i < bytes.len() {
        if bytes[i] == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i = skip_comment(sel, i);
        } else if bytes[i] == b'"' || bytes[i] == b'\'' {
            i = skip_string(sel, i);
        } else if bytes[i] == b'(' {
            paren += 1;
            i += 1;
        } else if bytes[i] == b')' {
            paren = paren.saturating_sub(1);
            i += 1;
        } else if bytes[i] == b'[' {
            bracket += 1;
            i += 1;
        } else if bytes[i] == b']' {
            bracket = bracket.saturating_sub(1);
            i += 1;
        } else if paren == 0 && bracket == 0 && sel[i..].starts_with("page") {
            let prev_ok = if i == 0 {
                true
            } else {
                let p = bytes[i - 1];
                p != b'.' && p != b'#' && p != b':' && !is_css_ident_char(p)
            };
            let next_ok = if i + 4 >= bytes.len() {
                true
            } else {
                !is_css_ident_char(bytes[i + 4])
            };
            if prev_ok && next_ok {
                positions.push(i);
                i += 4;
            } else {
                i += 1;
            }
        } else {
            i += 1;
        }
    }
    positions
}

fn convert_rpx_units(css: &str) -> String {
    let bytes = css.as_bytes();
    let mut out = String::with_capacity(css.len());
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            let end = skip_comment(css, i);
            out.push_str(&css[i..end]);
            i = end;
            continue;
        }
        if bytes[i] == b'"' || bytes[i] == b'\'' {
            let end = skip_string(css, i);
            out.push_str(&css[i..end]);
            i = end;
            continue;
        }
        if bytes[i].eq_ignore_ascii_case(&b'u')
            && css[i..].len() >= 4
            && css[i..i + 4].eq_ignore_ascii_case("url(")
        {
            let start = i;
            i += 4;
            let mut depth = 1usize;
            while i < bytes.len() && depth > 0 {
                if bytes[i] == b'"' || bytes[i] == b'\'' {
                    i = skip_string(css, i);
                } else if bytes[i] == b'(' {
                    depth += 1;
                    i += 1;
                } else if bytes[i] == b')' {
                    depth -= 1;
                    i += 1;
                } else {
                    i += 1;
                }
            }
            out.push_str(&css[start..i]);
            continue;
        }

        if let Some((num_str, end_idx)) = try_match_rpx(css, i) {
            out.push_str("calc(var(--wx-rpx, 0.5px) * ");
            out.push_str(&num_str);
            out.push(')');
            i = end_idx;
            continue;
        }

        let ch = css[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn try_match_rpx(css: &str, start: usize) -> Option<(String, usize)> {
    let bytes = css.as_bytes();
    if start > 0 {
        let prev = bytes[start - 1];
        if prev.is_ascii_alphanumeric() || prev == b'_' || prev == b'-' || prev == b'#' || prev == b'.'
        {
            return None;
        }
    }

    let mut i = start;
    let mut sign = "";
    if bytes[i] == b'-' || bytes[i] == b'+' {
        if bytes[i] == b'-' {
            sign = "-";
        }
        i += 1;
    }
    if i >= bytes.len() {
        return None;
    }

    let num_start = i;
    let mut has_digits = false;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        has_digits = true;
        i += 1;
    }
    if i < bytes.len() && bytes[i] == b'.' {
        let dot_pos = i;
        i += 1;
        let mut frac_digits = false;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            frac_digits = true;
            has_digits = true;
            i += 1;
        }
        if !frac_digits && dot_pos == num_start {
            return None;
        }
    }
    if !has_digits {
        return None;
    }
    let num_raw = &css[num_start..i];
    if i + 3 > bytes.len() {
        return None;
    }
    if !css[i..i + 3].eq_ignore_ascii_case("rpx") {
        return None;
    }
    let after_unit = i + 3;
    if after_unit < bytes.len() && (is_css_ident_char(bytes[after_unit]) || bytes[after_unit] == b'.')
    {
        return None;
    }

    let normalized_num = if num_raw.starts_with('.') {
        format!("{}0{}", sign, num_raw)
    } else {
        format!("{}{}", sign, num_raw)
    };
    Some((normalized_num, after_unit))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn test_rpx_and_page_selector_transform() {
        let css = r#"
            page { background: #fff; padding: 24rpx -10rpx .5rpx; }
            page .title, .page { font-size: calc(100% - 12.5rpx); content: "20rpx page"; }
            .item-10rpx { width: 100%; /* 30rpx page */ background: url(20rpx.png); }
            @media (min-width: 400px) { page { color: #000; } }
        "#;
        let out = transform_wxss(css);
        assert!(out.contains(".wx-page-root, page {"));
        assert!(out.contains(".wx-page-root .title, page .title, .page {"));
        assert!(out.contains("calc(var(--wx-rpx, 0.5px) * 24)"));
        assert!(out.contains("calc(var(--wx-rpx, 0.5px) * -10)"));
        assert!(out.contains("calc(var(--wx-rpx, 0.5px) * 0.5)"));
        assert!(out.contains("calc(100% - calc(var(--wx-rpx, 0.5px) * 12.5))"));
        assert!(out.contains("content: \"20rpx page\""));
        assert!(out.contains(".item-10rpx {"));
        assert!(out.contains("/* 30rpx page */"));
        assert!(out.contains("url(20rpx.png)"));
    }

    #[test]
    fn test_recursive_import_expansion_and_missing_diag() {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("wx_lite_wxss_imp_{}", nanos));
        fs::create_dir_all(dir.join("styles")).unwrap();
        fs::write(dir.join("styles/base.wxss"), ".base { margin: 16rpx; }").unwrap();
        fs::write(
            dir.join("app.wxss"),
            "@import './styles/base.wxss';\n@import './missing.wxss';\npage { padding: 8rpx; }",
        )
        .unwrap();

        let mut diags = Vec::new();
        let css = compile_wxss_file(&dir, "app.wxss", &mut diags);
        assert!(css.contains(".base { margin: calc(var(--wx-rpx, 0.5px) * 16); }"));
        assert!(css.contains(".wx-page-root, page { padding: calc(var(--wx-rpx, 0.5px) * 8); }"));
        assert!(diags.iter().any(|d| d.level == "error" && d.message.contains("missing.wxss")));
        let _ = fs::remove_dir_all(&dir);
    }
}
