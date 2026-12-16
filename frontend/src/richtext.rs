//! Helpers for rich-text notes.
//!
//! Notes are stored as a compact HTML fragment, but nothing that leaves the
//! editor should be trusted blindly: notes can arrive from a GitHub sync or be
//! pasted into the editor. `sanitize` keeps a small set of formatting tags and
//! drops everything else, and `plain_text` produces the short preview shown in
//! task rows and in the edit dialog.

const ALLOWED_TAGS: [&str; 22] = [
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
];

fn allowed_tag(name: &str) -> bool {
    ALLOWED_TAGS.contains(&name)
}

fn safe_href(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:")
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

/// Returns the URL of an `<a ...>` tag only when it has a double- or
/// single-quoted `href` attribute; otherwise returns `None`.
fn extract_href(raw: &str) -> Option<String> {
    let lower = raw.to_ascii_lowercase();
    for quote in ['"', '\''] {
        let needle = format!("href={quote}");
        if let Some(at) = lower.find(&needle) {
            let rest = &raw[at + needle.len()..];
            if let Some(end) = rest.find(quote) {
                return Some(rest[..end].to_string());
            }
        }
    }
    None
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

/// Removes markup that the notes editor never produces. The result is safe to
/// hand to `dangerous_inner_html` and to re-insert into the contenteditable.
pub fn sanitize(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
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
                    } else if allowed_tag(&name) {
                        out.push_str("</");
                        out.push_str(&name);
                        out.push('>');
                    }
                } else if name == "a" {
                    let href = extract_href(&raw).filter(|url| safe_href(url));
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

/// Flattens a note to a single-line-ish preview. Used wherever the formatted
/// content is not available, such as task rows and the edit dialog button.
pub fn plain_text(input: &str) -> String {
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
                    || lower.starts_with("</ol");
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
}
