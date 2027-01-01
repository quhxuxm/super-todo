//! Markdown rendering for AI results and Markdown-authored notes.
//!
//! `pulldown-cmark` produces HTML, which is then passed through the notes
//! sanitizer so raw HTML and unsafe link protocols can never reach
//! `dangerous_inner_html`.

use pulldown_cmark::{html, Options, Parser};

fn is_table_separator(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.contains('|')
        && trimmed.contains('-')
        && trimmed
            .chars()
            .all(|ch| matches!(ch, '|' | '-' | ':' | ' ' | '\t'))
}

fn has_emphasis(text: &str, delim: char) -> bool {
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '\\' {
            i += 2;
            continue;
        }
        if chars[i] == delim
            && chars
                .get(i + 1)
                .is_some_and(|next| !next.is_whitespace() && *next != delim)
        {
            let mut j = i + 2;
            while j < chars.len() {
                if chars[j] == '\\' {
                    j += 2;
                    continue;
                }
                if chars[j] == delim && !chars[j - 1].is_whitespace() {
                    let boundary = delim != '_'
                        || ((i == 0 || !chars[i - 1].is_alphanumeric())
                            && (j + 1 >= chars.len() || !chars[j + 1].is_alphanumeric()));
                    if boundary {
                        return true;
                    }
                }
                j += 1;
            }
        }
        i += 1;
    }
    false
}

fn has_inline_markdown(text: &str) -> bool {
    text.matches("**").count() >= 2
        || text.matches("__").count() >= 2
        || text.matches("~~").count() >= 2
        || text.matches('`').count() >= 2
        || has_emphasis(text, '*')
        || has_emphasis(text, '_')
        || {
            let lowered = text.to_ascii_lowercase();
            lowered.contains("](")
                && (lowered.contains('[') || lowered.contains("!["))
        }
        || text.contains("<http://")
        || text.contains("<https://")
        || text.contains("<mailto:")
}

/// Heuristically checks whether plain text uses Markdown syntax. Rich-text
/// notes are already HTML and bypass this, so ordinary prose stays on the
/// legacy line-preserving path.
pub fn is_markdown(text: &str) -> bool {
    let lines: Vec<&str> = text.lines().collect();
    for (index, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            return true;
        }
        if trimmed.starts_with('#') {
            let hashes = trimmed.bytes().take_while(|byte| *byte == b'#').count();
            if (1..=6).contains(&hashes) && trimmed[hashes..].starts_with(' ') {
                return true;
            }
        }
        if trimmed == ">" || trimmed.starts_with("> ") {
            return true;
        }
        if (trimmed.starts_with("- ") || trimmed.starts_with("* ") || trimmed.starts_with("+ "))
            && trimmed.chars().count() > 2
        {
            return true;
        }
        let digits = trimmed.bytes().take_while(|byte| byte.is_ascii_digit()).count();
        if digits > 0 && digits <= 9 {
            let rest = &trimmed[digits..];
            if rest.starts_with(". ") || rest.starts_with(") ") {
                return true;
            }
        }
        if matches!(trimmed, "---" | "***" | "___") {
            return true;
        }
        if index > 0 && lines[index - 1].contains('|') && is_table_separator(line) {
            return true;
        }
    }
    has_inline_markdown(text)
}

/// Renders Markdown (including tables, strikethrough and task lists) into
/// sanitized HTML safe for `dangerous_inner_html`.
pub fn to_html(markdown: &str) -> String {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TASKLISTS);
    let mut raw = String::new();
    html::push_html(&mut raw, Parser::new_ext(markdown, options));
    crate::richtext::sanitize(&raw)
}

/// Truncates Markdown for the inline preview, preferring a line boundary so
/// tables, lists and fenced blocks are not cut mid-line. Returns the excerpt
/// and whether the original text was longer.
pub fn preview(markdown: &str, max_chars: usize) -> (String, bool) {
    if markdown.chars().count() <= max_chars {
        return (markdown.to_string(), false);
    }
    let mut excerpt: String = markdown.chars().take(max_chars).collect();
    if let Some(pos) = excerpt.rfind('\n') {
        if pos >= max_chars / 2 {
            excerpt.truncate(pos);
        }
    }
    (excerpt.trim_end().to_string(), true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_tables_bold_and_code_safely() {
        let html = to_html("**bold**\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n<script>alert(1)</script>");
        assert!(html.contains("<strong>bold</strong>"));
        assert!(html.contains("<table>"));
        assert!(html.contains("<td>1</td>"));
        assert!(!html.contains("<script"));
    }

    #[test]
    fn renders_inline_color_markup_safely() {
        let html = to_html("**粗体** <span style=\"color: #ff0000\">红</span> 和 <font color=\"blue\">蓝</font>");
        assert!(html.contains("<strong>粗体</strong>"));
        assert!(html.contains(r#"<span style="color: #ff0000">红</span>"#));
        assert!(html.contains(r#"<font style="color: blue">蓝</font>"#));
        let cleaned = to_html(r#"<span style="color: red; position: fixed">x</span>"#);
        assert!(cleaned.contains(r#"<span style="color: red">x</span>"#));
        assert!(!cleaned.contains("position"));
    }

    #[test]
    fn detects_common_markdown_without_flagging_plain_prose() {
        assert!(is_markdown("# 标题"));
        assert!(is_markdown("- 第一项\n- 第二项"));
        assert!(is_markdown("1. 第一项"));
        assert!(is_markdown("> 引用"));
        assert!(is_markdown("**加粗**与`代码`"));
        assert!(is_markdown("[链接](https://example.com)"));
        assert!(is_markdown("```\ncode\n```"));
        assert!(!is_markdown("第一行\n第二行"));
        assert!(!is_markdown("2 * 3 = 6，共 a_b 项"));
        assert!(!is_markdown("普通备注，没有格式"));
    }

    #[test]
    fn preview_cuts_at_line_boundary() {
        let text = "first line\nsecond line\nthird line\nfourth line";
        let (excerpt, truncated) = preview(text, 32);
        assert!(truncated);
        assert!(excerpt.ends_with("second line"));
        let (full, truncated) = preview("short", 32);
        assert_eq!(full, "short");
        assert!(!truncated);
    }
}
