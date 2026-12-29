//! Markdown rendering for AI execution results.
//!
//! `pulldown-cmark` produces HTML, which is then passed through the notes
//! sanitizer so raw HTML and unsafe link protocols from agent output can never
//! reach `dangerous_inner_html`.

use pulldown_cmark::{html, Options, Parser};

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
