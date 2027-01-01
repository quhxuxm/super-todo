//! Helpers for rich-text notes.
//!
//! Notes are stored as a compact HTML fragment, but nothing that leaves the
//! editor should be trusted blindly: notes can arrive from a GitHub sync or be
//! pasted into the editor. `sanitize` keeps a small set of formatting tags and
//! drops everything else, and `plain_text` gives an unformatted representation
//! for emptiness checks, searching and accessibility labels.

  const ALLOWED_TAGS: [&str; 35] = [
    "p",
    "div",
    "span",
    "br",
    "hr",
    "strong",
    "b",
    "em",
    "i",
    "u",
    "s",
    "strike",
    "del",
    "ul",
    "ol",
    "li",
    "blockquote",
    "code",
    "pre",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "table",
    "thead",
    "tbody",
    "tfoot",
    "tr",
    "th",
    "td",
    "caption",
    "font",
    "mark",
];

// WebKit and Chromium use this fixed blockquote style for native indentation.
const INDENT_ATTR: &str = r#"style="margin: 0 0 0 40px; border: none; padding: 0px;""#;

fn allowed_tag(name: &str) -> bool {
    ALLOWED_TAGS.contains(&name)
}

fn safe_href(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:")
}

fn safe_img_src(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return true;
    }
    const PREFIXES: [&str; 6] = [
        "data:image/png;base64,",
        "data:image/jpeg;base64,",
        "data:image/jpg;base64,",
        "data:image/gif;base64,",
        "data:image/webp;base64,",
        "data:image/bmp;base64,",
    ];
    let Some(prefix) = PREFIXES.iter().find(|prefix| lower.starts_with(**prefix)) else {
        return false;
    };
    let payload = &lower[prefix.len()..];
    !payload.is_empty()
        && payload
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'='))
}

fn escape_attr(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Returns the value of a quoted attribute, e.g. `src="..."`, from the raw
/// contents of a tag (the tag name included).
fn extract_attr(raw: &str, attr: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    let name = attr.as_bytes();
    let mut i = 0;
    while i + name.len() <= bytes.len() {
        let boundary = i == 0 || bytes[i - 1].is_ascii_whitespace();
        if boundary && bytes[i..i + name.len()].eq_ignore_ascii_case(name) {
            let mut j = i + name.len();
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'=' {
                j += 1;
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j < bytes.len() && matches!(bytes[j], b'"' | b'\'') {
                    let quote = bytes[j];
                    let start = j + 1;
                    let end = start + raw[start..].find(quote as char)?;
                    return Some(raw[start..end].to_string());
                }
            }
        }
        i += 1;
    }
    None
}

fn safe_hex_color(body: &str) -> bool {
    matches!(body.len(), 3 | 4 | 6 | 8) && body.chars().all(|ch| ch.is_ascii_hexdigit())
}

fn safe_css_color(value: &str) -> bool {
    let value = value.trim();
    if value.is_empty() || value.len() > 48 {
        return false;
    }
    let lower = value.to_ascii_lowercase();
    if lower.contains("url") || lower.contains("expression") || lower.contains("var(") {
        return false;
    }
    if let Some(hex) = lower.strip_prefix('#') {
        return safe_hex_color(hex);
    }
    for fn_name in ["rgb", "rgba", "hsl", "hsla"] {
        let prefix = format!("{fn_name}(");
        if let Some(rest) = lower.strip_prefix(&prefix) {
            if !rest.ends_with(')') {
                return false;
            }
            let inner = &rest[..rest.len() - 1];
            return !inner.is_empty()
                && inner
                    .chars()
                    .all(|ch| ch.is_ascii_digit() || matches!(ch, '.' | ',' | ' ' | '%' | '/'));
        }
    }
    (value == "transparent" || value.chars().all(|ch| ch.is_ascii_alphabetic()))
        && value.chars().count() <= 32
}

fn safe_style(raw: &str, font_color: Option<&str>) -> Option<String> {
    let mut out: Vec<String> = Vec::new();
    for declaration in raw.split(';') {
        let Some((name, value)) = declaration.split_once(':') else { continue };
        let name = name.trim().to_ascii_lowercase();
        let value = value.trim();
        if (name == "color" || name == "background-color") && safe_css_color(value) {
            out.push(format!("{name}: {value}"));
        }
    }
    if let Some(color) = font_color.map(str::trim).filter(|value| safe_css_color(value)) {
        if !out.iter().any(|entry| entry.starts_with("color:")) {
            out.push(format!("color: {color}"));
        }
    }
    (!out.is_empty()).then(|| out.join("; "))
}

fn is_named_entity(entity: &str) -> bool {
    matches!(
        entity,
        "&amp;" | "&lt;" | "&gt;" | "&quot;" | "&apos;" | "&nbsp;"
    )
}

fn is_numeric_entity(entity: &str) -> bool {
    let Some(body) = entity.strip_prefix("&#").and_then(|v| v.strip_suffix(';')) else {
        return false;
    };
    let digits = body.strip_prefix('x').unwrap_or(body);
    !digits.is_empty() && digits.len() <= 8 && digits.chars().all(|c| c.is_ascii_hexdigit())
}

fn skip_content_tag(name: &str) -> bool {
    matches!(
        name,
        "script"
            | "style"
            | "iframe"
            | "object"
            | "embed"
            | "svg"
            | "math"
            | "template"
            | "form"
            | "button"
            | "textarea"
            | "select"
    )
}

/// Recover escaped table tags from notes that were imported or edited by an
/// older build, so they render as a table instead of literal `<td>` / `<tr>`
/// text. Code blocks are left untouched.
fn decode_escaped_table_tags(input: &str) -> String {
    const TABLE_TAGS: [&str; 8] = [
        "table", "thead", "tbody", "tfoot", "tr", "th", "td", "caption",
    ];
    if !input.to_ascii_lowercase().contains("&lt;table") {
        return input.to_string();
    }
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut code_depth = 0usize;
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '<' {
            let mut j = i + 1;
            let closing = chars.get(j) == Some(&'/');
            if closing {
                j += 1;
            }
            let start = j;
            while j < chars.len() && chars[j].is_ascii_alphanumeric() {
                j += 1;
            }
            let name: String = chars[start..j].iter().collect();
            if name.eq_ignore_ascii_case("pre") || name.eq_ignore_ascii_case("code") {
                if closing {
                    code_depth = code_depth.saturating_sub(1);
                } else {
                    code_depth += 1;
                }
            }
        }
        if code_depth == 0
            && chars.get(i..i + 4) == Some(&['&', 'l', 't', ';'][..])
        {
            let mut j = i + 4;
            let closing = chars.get(j) == Some(&'/');
            if closing {
                j += 1;
            }
            let start = j;
            while j < chars.len() && chars[j].is_ascii_alphabetic() {
                j += 1;
            }
            let name: String = chars[start..j].iter().collect();
            if TABLE_TAGS.contains(&name.to_ascii_lowercase().as_str())
                && chars.get(j..j + 4) == Some(&['&', 'g', 't', ';'][..])
            {
                out.push('<');
                if closing {
                    out.push('/');
                }
                out.push_str(&name.to_ascii_lowercase());
                out.push('>');
                i = j + 4;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// Removes markup that the notes editor never produces. The result is safe to
/// hand to `dangerous_inner_html` and to re-insert into the contenteditable.
pub fn sanitize(input: &str) -> String {
    let chars: Vec<char> = decode_escaped_table_tags(input).chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    let mut skip_link_close = false;

    while i < chars.len() {
        match chars[i] {
            '<' => {
                let mut j = i + 1;
                let closing = j < chars.len() && chars[j] == '/';
                if closing {
                    j += 1;
                }
                let name_start = j;
                while j < chars.len() && chars[j] != '>' && chars[j] != '<' {
                    j += 1;
                }
                if j >= chars.len() || chars[j] != '>' {
                    out.push_str("&lt;");
                    i += 1;
                    continue;
                }
                let raw: String = chars[name_start..j].iter().collect();
                let name = raw
                    .split(|c: char| c.is_whitespace() || c == '/')
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase();

                if skip_content_tag(&name) && !closing {
                    // Drop the element together with its contents.
                    let end_tag = format!("</{name}");
                    let mut k = i + 1;
                    let mut found = None;
                    while k + end_tag.len() <= chars.len() {
                        let slice: String = chars[k..k + end_tag.len()].iter().collect();
                        if slice.eq_ignore_ascii_case(&end_tag) {
                            found = Some(k);
                            break;
                        }
                        k += 1;
                    }
                    i = match found {
                        Some(start) => {
                            let mut end = start + end_tag.len();
                            while end < chars.len() && chars[end] != '>' {
                                end += 1;
                            }
                            (end + 1).min(chars.len())
                        }
                        None => chars.len(),
                    };
                    continue;
                }

                if closing {
                    if name == "a" {
                        if skip_link_close {
                            skip_link_close = false;
                        } else {
                            out.push_str("</a>");
                        }
                    } else if name != "img" && allowed_tag(&name) {
                        out.push_str("</");
                        out.push_str(&name);
                        out.push('>');
                    }
                } else if name == "img" {
                    let src = extract_attr(&raw, "src").filter(|url| safe_img_src(url));
                    if let Some(src) = src {
                        out.push_str("<img src=\"");
                        out.push_str(&escape_attr(src.trim()));
                        out.push('"');
                        if let Some(alt) = extract_attr(&raw, "alt") {
                            out.push_str(" alt=\"");
                            out.push_str(&escape_attr(&alt));
                            out.push('"');
                        }
                        out.push('>');
                    }
                } else if name == "a" {
                    let href = extract_attr(&raw, "href").filter(|url| safe_href(url));
                    if let Some(href) = href {
                        out.push_str("<a href=\"");
                        out.push_str(&escape_attr(&href));
                        out.push_str("\" target=\"_blank\" rel=\"noopener noreferrer\">");
                    } else {
                        skip_link_close = true;
                    }
                } else if allowed_tag(&name) {
                    out.push('<');
                    out.push_str(&name);
                    if name == "blockquote" && raw[name.len()..].trim() == INDENT_ATTR {
                        out.push(' ');
                        out.push_str(INDENT_ATTR);
                    } else {
                        if name == "td" || name == "th" {
                            for attr in ["colspan", "rowspan"] {
                                let span = extract_attr(&raw, attr)
                                    .and_then(|value| value.trim().parse::<u32>().ok())
                                    .filter(|value| (1..=100).contains(value));
                                if let Some(span) = span.filter(|&value| value > 1) {
                                    out.push(' ');
                                    out.push_str(attr);
                                    out.push_str("=\"");
                                    out.push_str(&span.to_string());
                                    out.push('"');
                                }
                            }
                        }
                        let font_color = if name == "font" {
                            extract_attr(&raw, "color")
                        } else {
                            None
                        };
                        let style = extract_attr(&raw, "style").unwrap_or_default();
                        let style = safe_style(&style, font_color.as_deref());
                        if let Some(style) = style {
                            out.push_str(" style=\"");
                            out.push_str(&escape_attr(&style));
                            out.push('"');
                        }
                    }
                    out.push('>');
                }
                i = j + 1;
            }
            '&' => {
                let mut j = i + 1;
                while j < chars.len() && j - i < 12 && chars[j].is_ascii_alphanumeric() {
                    j += 1;
                }
                if j < chars.len() && chars[j] == ';' && j > i + 1 {
                    let entity: String = chars[i..=j].iter().collect();
                    if is_named_entity(&entity) || is_numeric_entity(&entity) {
                        out.push_str(&entity);
                        i = j + 1;
                        continue;
                    }
                }
                out.push_str("&amp;");
                i += 1;
            }
            ch => {
                out.push(ch);
                i += 1;
            }
        }
    }
    out
}

fn decode_entity(entity: &str) -> Option<char> {
    match entity {
        "&amp;" => Some('&'),
        "&lt;" => Some('<'),
        "&gt;" => Some('>'),
        "&quot;" => Some('"'),
        "&apos;" => Some('\''),
        "&nbsp;" => Some(' '),
        _ => {
            let body = entity.strip_prefix("&#")?.strip_suffix(';')?;
            let value = if let Some(hex) = body.strip_prefix('x') {
                u32::from_str_radix(hex, 16).ok()?
            } else {
                body.parse::<u32>().ok()?
            };
            char::from_u32(value)
        }
    }
}

fn has_rich_markup(clean: &str) -> bool {
    const OPENERS: [&str; 34] = [
        "<p>",
        "<div>",
        "<span>",
        "<br>",
        "<hr>",
        "<strong>",
        "<b>",
        "<em>",
        "<i>",
        "<u>",
        "<s>",
        "<strike>",
        "<del>",
        "<ul>",
        "<ol>",
        "<li>",
        "<blockquote>",
        "<code>",
        "<pre>",
        "<h1>",
        "<h2>",
        "<h3>",
        "<img ",
        "<a ",
        "<table",
        "<thead",
        "<tbody",
        "<tfoot",
        "<tr",
        "<th",
        "<td",
        "<caption",
        "<font",
        "<mark",
    ];
    OPENERS.iter().any(|tag| clean.contains(tag))
}

/// Returns notes as safe HTML ready for `dangerous_inner_html`. Rich HTML is
/// sanitized in place, Markdown-authored notes are rendered as Markdown, and
/// legacy plain text is wrapped into paragraphs so line breaks survive.
pub fn to_html(input: &str) -> String {
    let raw = input.trim();
    let clean = sanitize(raw);
    if clean.trim().is_empty() {
        return String::new();
    }
    if has_rich_markup(&clean) {
        return clean;
    }
    if crate::markdown::is_markdown(raw) {
        return crate::markdown::to_html(raw);
    }
    let mut out = String::with_capacity(clean.len() + 16);
    for line in clean.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.trim().is_empty() {
            out.push_str("<p><br></p>");
        } else {
            out.push_str("<p>");
            out.push_str(line);
            out.push_str("</p>");
        }
    }
    out
}

/// Flattens a note to plain text, e.g. to check whether it has visible
/// content. Markdown syntax is rendered first so markers are not counted.
pub fn plain_text(input: &str) -> String {
    html_plain_text(&to_html(input))
}

fn html_plain_text(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;

    while i < chars.len() {
        match chars[i] {
            '<' => {
                let mut j = i + 1;
                while j < chars.len() && chars[j] != '>' {
                    j += 1;
                }
                if j >= chars.len() {
                    out.push('<');
                    i += 1;
                    continue;
                }
                let tag: String = chars[i..=j].iter().collect();
                let lower = tag.to_ascii_lowercase();
                let block_end = lower.starts_with("</p")
                    || lower.starts_with("</div")
                    || lower.starts_with("</li")
                    || lower.starts_with("</h")
                    || lower.starts_with("</blockquote")
                    || lower.starts_with("<br")
                    || lower.starts_with("</ul")
                    || lower.starts_with("</ol")
                    || lower.starts_with("</td")
                    || lower.starts_with("</th")
                    || lower.starts_with("</tr")
                    || lower.starts_with("</table")
                    || lower.starts_with("</caption");
                if block_end && !out.ends_with(' ') {
                    out.push(' ');
                }
                i = j + 1;
            }
            '&' => {
                let mut j = i + 1;
                while j < chars.len() && j - i < 12 && chars[j].is_ascii_alphanumeric() {
                    j += 1;
                }
                if j < chars.len() && chars[j] == ';' && j > i + 1 {
                    let entity: String = chars[i..=j].iter().collect();
                    if let Some(ch) = decode_entity(&entity) {
                        out.push(ch);
                        i = j + 1;
                        continue;
                    }
                }
                out.push('&');
                i += 1;
            }
            ch => {
                out.push(ch);
                i += 1;
            }
        }
    }

    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_keeps_formatting_and_drops_scripts() {
        let html = "<p>Hello <strong>world</strong><script>alert(1)</script><img src=x onerror=alert(2)></p>";
        assert_eq!(sanitize(html), "<p>Hello <strong>world</strong></p>");
    }

    #[test]
    fn sanitize_preserves_native_indent_across_saves() {
        let html = format!(
            "<blockquote {INDENT_ATTR}><blockquote {INDENT_ATTR}><p>Indented</p></blockquote>\
             </blockquote><blockquote>Quote</blockquote>"
        );
        let saved = sanitize(&html);
        assert_eq!(saved, html);
        assert_eq!(sanitize(&saved), saved);
        assert_eq!(plain_text(&saved), "Indented Quote");
        assert_eq!(
            sanitize(&format!(
                "<blockquote {INDENT_ATTR} onclick=\"alert(1)\">Quote</blockquote>"
            )),
            "<blockquote>Quote</blockquote>"
        );
        assert_eq!(
            sanitize(r#"<blockquote style="position: fixed;">Quote</blockquote>"#),
            "<blockquote>Quote</blockquote>"
        );
    }

    #[test]
    fn sanitize_keeps_safe_text_colors() {
        assert_eq!(
            sanitize(r#"<p><span style="color: #c94b2f; position: fixed">Red</span> <font color="rgb(1, 2, 3)">F</font> <mark style="background-color: yellow">Hi</mark></p>"#),
            r#"<p><span style="color: #c94b2f">Red</span> <font style="color: rgb(1, 2, 3)">F</font> <mark style="background-color: yellow">Hi</mark></p>"#
        );
        assert_eq!(
            sanitize(r#"<span style="color: red; background-image: url(https://x/y.png)">x</span>"#),
            r#"<span style="color: red">x</span>"#
        );
        assert_eq!(
            sanitize(r#"<span style="background-color: rgba(255, 0, 0, 0.2)">x</span>"#),
            r#"<span style="background-color: rgba(255, 0, 0, 0.2)">x</span>"#
        );
        assert_eq!(
            sanitize(r#"<span style="color: expression(alert(1))">x</span>"#),
            "<span>x</span>"
        );
        assert_eq!(
            sanitize(r#"<span style="color: var(--coral)">x</span>"#),
            "<span>x</span>"
        );
    }

    #[test]
    fn sanitize_keeps_safe_images_only() {
        assert_eq!(
            sanitize("<p><img src=\"https://example.com/a.png\" onerror=\"x\"></p>"),
            "<p><img src=\"https://example.com/a.png\"></p>"
        );
        let data = "data:image/png;base64,iVBORw0KGgo=";
        assert_eq!(
            sanitize(&format!("<img src=\"{data}\" alt=\"Shot\" />")),
            format!("<img src=\"{data}\" alt=\"Shot\">")
        );
        assert_eq!(
            sanitize("<img src=\"data:image/svg+xml;base64,PHN2Zz4=\">"),
            ""
        );
        assert_eq!(sanitize("<img src=\"javascript:alert(1)\">"), "");
        assert_eq!(sanitize("<img src=x onerror=alert(1)>"), "");
    }

    #[test]
    fn sanitize_keeps_safe_links_only() {
        assert_eq!(
            sanitize("<a href=\"https://example.com\" onclick=\"x\">go</a>"),
            "<a href=\"https://example.com\" target=\"_blank\" rel=\"noopener noreferrer\">go</a>"
        );
        assert_eq!(sanitize("<a href=\"javascript:alert(1)\">x</a>"), "x");
    }

    #[test]
    fn plain_text_decodes_entities_and_strips_tags() {
        assert_eq!(plain_text("<p>A &amp; <b>B</b><br>C</p>"), "A & B C");
        assert_eq!(plain_text("already plain"), "already plain");
    }

    #[test]
    fn sanitize_keeps_tables_and_safe_span_attributes() {
        let html = r#"<table class="sheet" onclick="x"><thead><tr><th colspan="2" style="width:90px">Name</th></tr></thead><tbody><tr><td rowspan="2">A</td><td>B</td></tr><tr><td>C</td></tr></tbody></table>"#;
        let clean = sanitize(html);
        assert_eq!(
            clean,
            r#"<table><thead><tr><th colspan="2">Name</th></tr></thead><tbody><tr><td rowspan="2">A</td><td>B</td></tr><tr><td>C</td></tr></tbody></table>"#
        );
        assert_eq!(plain_text(&clean), "Name A B C");
        assert_eq!(
            sanitize("<table><tr><td colspan=\"0\">A</td><td colspan=\"999\">B</td><td rowspan=\"2\">C</td></tr></table>"),
            "<table><tr><td>A</td><td>B</td><td rowspan=\"2\">C</td></tr></table>"
        );
        assert!(to_html(&clean).starts_with("<table>"));
    }

    #[test]
    fn sanitize_recovers_escaped_table_tags_outside_code_blocks() {
        let escaped = "&lt;table&gt;&lt;tr&gt;&lt;td&gt;A&lt;/td&gt;&lt;td&gt;B&lt;/td&gt;&lt;/tr&gt;&lt;/table&gt;";
        assert_eq!(
            sanitize(escaped),
            "<table><tr><td>A</td><td>B</td></tr></table>"
        );
        assert_eq!(plain_text(&sanitize(escaped)), "A B");
        let code = "<pre>&lt;table&gt;&lt;td&gt;A&lt;/td&gt;&lt;/table&gt;</pre>";
        assert_eq!(sanitize(code), code);
    }

    #[test]
    fn to_html_renders_markdown_notes() {
        let html = to_html("# 标题\n\n**加粗** 与 [链接](https://example.com)\n\n- 一\n- 二");
        assert!(html.contains("<h1>标题</h1>"));
        assert!(html.contains("<strong>加粗</strong>"));
        assert!(html.contains("<a href=\"https://example.com\""));
        assert!(html.contains("<ul>"));
        assert!(html.contains("<li>一</li>"));
        assert_eq!(plain_text("**加粗** 与 `代码`"), "加粗 与 代码");
        let unsafe_html = to_html("**安全** <img src=x onerror=alert(1)> <script>alert(1)</script>");
        assert!(unsafe_html.contains("<strong>安全</strong>"));
        assert!(!unsafe_html.contains("onerror"));
        assert!(!unsafe_html.contains("<script"));
    }

    #[test]
    fn to_html_wraps_legacy_plain_notes_and_keeps_rich_html() {
        assert_eq!(
            to_html("第一行\n第二行"),
            "<p>第一行</p><p>第二行</p>"
        );
        assert_eq!(to_html("a < b"), "<p>a &lt; b</p>");
        assert_eq!(to_html("<p>已有 <b>格式</b></p>"), "<p>已有 <b>格式</b></p>");
        assert_eq!(to_html("<script>alert(1)</script>"), "");
        assert_eq!(to_html("   "), "");
    }
}
