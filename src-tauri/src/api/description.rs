//! GameBanana's `_sText` is an HTML fragment (with the occasional BBCode
//! fallback), not plain text. Rendering it verbatim leaks `<br>` and `<font>`
//! tags into the UI, so it is parsed here, once, into plain text segments with
//! links already resolved.
//!
//! GameBanana also rewrites outbound links through `/linkfilter?url=...`, which
//! makes descriptions show long redirect URLs. Links are unwrapped and given a
//! short domain/path label instead.
//!
//! This lives in Rust because it is pure text work on data the backend already
//! owns: the webview receives `ModDetail.descriptionSegments` and only renders
//! it, instead of shipping an HTML parser into every page.

use serde::{Deserialize, Serialize};

/// One run of the description. `type` is the JSON discriminator the UI matches
/// on (`text` / `link`), mirroring the old TypeScript union.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Segment {
    Text { text: String },
    Link { text: String, href: String },
}

/// Block-level tags that read as their own line.
const BLOCK_TAGS: &[&str] = &[
    "address", "article", "aside", "blockquote", "div", "dl", "fieldset", "figcaption",
    "figure", "footer", "form", "h1", "h2", "h3", "h4", "h5", "h6", "header", "hr", "main",
    "nav", "ol", "p", "pre", "section", "table", "tr", "ul",
];

/// BBCode tags whose brackets are markup, not text.
const BBCODE_FORMAT_TAGS: &[&str] = &[
    "b", "i", "u", "s", "center", "left", "right", "size", "color", "font", "quote", "code",
    "spoiler", "list", "table", "tr", "td", "h1", "h2", "h3", "h4", "h5", "h6",
];

const LINK_MARKER: char = '\u{E000}';
const HR_TEXT: &str = "\n\n──────────\n\n";

#[derive(Debug, Clone, PartialEq, Eq)]
enum Event {
    Text(String),
    Start {
        name: String,
        attrs: Vec<(String, String)>,
        self_closing: bool,
    },
    End(String),
}

/// Parse GameBanana's rich-text description into safe text/link segments.
pub fn parse(raw: Option<&str>) -> Vec<Segment> {
    let Some(raw) = raw else {
        return Vec::new();
    };
    if raw.trim().is_empty() {
        return Vec::new();
    }

    let source = bbcode_to_text(raw);
    let events = tokenize(&source);
    let (text, links) = render(&events);

    normalize_segments(text, links)
}

// ---------------------------------------------------------------------------
// BBCode
// ---------------------------------------------------------------------------

/// Convert the BBCode GameBanana occasionally returns before parsing HTML.
fn bbcode_to_text(value: &str) -> String {
    let chars: Vec<char> = value.chars().collect();
    let mut out = String::with_capacity(value.len());
    let mut index = 0;
    let mut inside_image = false;

    while index < chars.len() {
        if chars[index] != '[' {
            if !inside_image {
                out.push(chars[index]);
            }
            index += 1;
            continue;
        }

        let Some(end) = find_char(&chars, index + 1, ']') else {
            if !inside_image {
                out.push(chars[index]);
            }
            index += 1;
            continue;
        };

        let inner: String = chars[index + 1..end].iter().collect();
        index = end + 1;

        let closing = inner.trim_start().starts_with('/');
        let bare = inner.trim_start_matches('/').trim();
        let tag = match bare.split_once('=') {
            Some((tag, _)) => tag.trim().to_lowercase(),
            None => bare.to_lowercase(),
        };

        if inside_image {
            if closing && tag == "img" {
                inside_image = false;
            }
            continue;
        }

        match tag.as_str() {
            "br" => out.push('\n'),
            "hr" => out.push_str(HR_TEXT),
            // An image contributes nothing to the text; its contents are
            // dropped up to `[/img]`.
            "img" => inside_image = true,
            "url" if !closing => {
                let Some(close) = find_ci(&chars, index, "[/url]") else {
                    out.push_str(&inner);
                    continue;
                };
                let label: String = chars[index..close].iter().collect();
                index = close + "[/url]".chars().count();

                match inner.split_once('=') {
                    Some((_, url)) => {
                        let url = url.trim();
                        let label = label.trim();
                        if !label.is_empty() && label != url {
                            out.push_str(label);
                            out.push_str(" (");
                            out.push_str(url);
                            out.push(')');
                        } else {
                            out.push_str(url);
                        }
                    }
                    None => out.push_str(&label),
                }
            }
            "*" => out.push_str("\n• "),
            other if BBCODE_FORMAT_TAGS.contains(&other) => {}
            // Unknown bracket text is content, not markup.
            _ => {
                out.push('[');
                out.push_str(&inner);
                out.push(']');
            }
        }
    }

    out
}

// ---------------------------------------------------------------------------
// HTML tokenizer
// ---------------------------------------------------------------------------

fn tokenize(html: &str) -> Vec<Event> {
    let chars: Vec<char> = html.chars().collect();
    let mut events = Vec::new();
    let mut index = 0;
    let mut text = String::new();

    while index < chars.len() {
        if chars[index] != '<' {
            text.push(chars[index]);
            index += 1;
            continue;
        }

        // Comments and doctypes carry no readable text.
        if chars.get(index + 1) == Some(&'!') {
            flush_text(&mut text, &mut events);
            index = find_str(&chars, index, "-->").map_or(chars.len(), |end| end + 3);
            continue;
        }

        let Some(tag_end) = find_char(&chars, index + 1, '>') else {
            text.push(chars[index]);
            index += 1;
            continue;
        };

        // A `<` that does not open a tag is text (`a < b`).
        let first = chars.get(index + 1).copied().unwrap_or(' ');
        if !first.is_ascii_alphabetic() && first != '/' {
            text.push(chars[index]);
            index += 1;
            continue;
        }

        flush_text(&mut text, &mut events);
        let inner: String = chars[index + 1..tag_end].iter().collect();
        index = tag_end + 1;
        let inner = inner.trim();

        if let Some(rest) = inner.strip_prefix('/') {
            let name = rest
                .split(char::is_whitespace)
                .next()
                .unwrap_or_default()
                .to_lowercase();
            if !name.is_empty() {
                events.push(Event::End(name));
            }
            continue;
        }

        let self_closing = inner.ends_with('/');
        let body = inner.trim_end_matches('/').trim();
        let name_end = body
            .find(char::is_whitespace)
            .unwrap_or(body.len());
        let name = body[..name_end].to_lowercase();
        if name.is_empty() {
            continue;
        }

        events.push(Event::Start {
            name,
            attrs: parse_attrs(&body[name_end..]),
            self_closing,
        });
    }

    flush_text(&mut text, &mut events);
    events
}

fn flush_text(text: &mut String, events: &mut Vec<Event>) {
    if !text.is_empty() {
        events.push(Event::Text(std::mem::take(text)));
    }
}

fn parse_attrs(raw: &str) -> Vec<(String, String)> {
    let chars: Vec<char> = raw.chars().collect();
    let mut attrs = Vec::new();
    let mut index = 0;

    while index < chars.len() {
        while index < chars.len() && (chars[index].is_whitespace() || chars[index] == '/') {
            index += 1;
        }
        if index >= chars.len() {
            break;
        }

        let name_start = index;
        while index < chars.len() && !chars[index].is_whitespace() && chars[index] != '=' {
            index += 1;
        }
        let name: String = chars[name_start..index].iter().collect();
        while index < chars.len() && chars[index].is_whitespace() {
            index += 1;
        }

        let mut value = String::new();
        if index < chars.len() && chars[index] == '=' {
            index += 1;
            while index < chars.len() && chars[index].is_whitespace() {
                index += 1;
            }

            if index < chars.len() && (chars[index] == '"' || chars[index] == '\'') {
                let quote = chars[index];
                index += 1;
                let start = index;
                while index < chars.len() && chars[index] != quote {
                    index += 1;
                }
                value = chars[start..index].iter().collect();
                index += 1;
            } else {
                let start = index;
                while index < chars.len() && !chars[index].is_whitespace() && chars[index] != '/'
                {
                    index += 1;
                }
                value = chars[start..index].iter().collect();
            }
        }

        let name = name.trim().to_lowercase();
        if !name.is_empty() {
            attrs.push((name, decode_entities(&value)));
        }
    }

    attrs
}

// ---------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------

fn render(events: &[Event]) -> (String, Vec<(String, String)>) {
    let mut parts: Vec<String> = Vec::new();
    let mut links: Vec<(String, String)> = Vec::new();
    // The anchor being collected: its `href`, then the text until `</a>`.
    let mut anchor: Option<(String, String)> = None;
    let mut skip_depth: usize = 0;

    for event in events {
        match event {
            Event::Text(text) => {
                if skip_depth > 0 {
                    continue;
                }

                if let Some((_, label)) = anchor.as_mut() {
                    label.push_str(&decode_entities(text));
                } else {
                    push_text_with_links(&mut parts, &mut links, &decode_entities(text));
                }
            }
            Event::Start {
                name,
                attrs,
                self_closing,
            } => {
                if *self_closing && name != "script" && name != "style" {
                    match name.as_str() {
                        "br" => parts.push("\n".to_string()),
                        "hr" => parts.push(HR_TEXT.to_string()),
                        "img" => {
                            if let Some(alt) = attr(attrs, "alt") {
                                let alt = alt.trim();
                                if !alt.is_empty() {
                                    parts.push(format!("[{alt}]"));
                                }
                            }
                        }
                        _ => {}
                    }
                    continue;
                }

                if skip_depth > 0 {
                    if name == "script" || name == "style" {
                        skip_depth += 1;
                    }
                    continue;
                }

                match name.as_str() {
                    "script" | "style" => skip_depth += 1,
                    "br" => parts.push("\n".to_string()),
                    "hr" => parts.push(HR_TEXT.to_string()),
                    "img" => {
                        if let Some(alt) = attr(attrs, "alt") {
                            let alt = alt.trim();
                            if !alt.is_empty() {
                                parts.push(format!("[{alt}]"));
                            }
                        }
                    }
                    "a" => {
                        if anchor.is_none() {
                            anchor =
                                Some((attr(attrs, "href").unwrap_or_default(), String::new()));
                        }
                    }
                    "li" => parts.push("\n• ".to_string()),
                    _ => {
                        if BLOCK_TAGS.contains(&name.as_str()) {
                            parts.push("\n".to_string());
                        }
                    }
                }
            }
            Event::End(name) => {
                if skip_depth > 0 {
                    if name == "script" || name == "style" {
                        skip_depth -= 1;
                    }
                    continue;
                }

                match name.as_str() {
                    "a" => {
                        if let Some((href, label)) = anchor.take() {
                            let label = decode_entities(&label);
                            match clean_url(&href) {
                                Some(href) => create_link(&mut parts, &mut links, &href, &label),
                                None => push_text_with_links(&mut parts, &mut links, &label),
                            }
                        }
                    }
                    "li" => parts.push("\n".to_string()),
                    _ => {
                        if BLOCK_TAGS.contains(&name.as_str()) {
                            parts.push("\n".to_string());
                        }
                    }
                }
            }
        }
    }

    (parts.concat(), links)
}

fn attr(attrs: &[(String, String)], wanted: &str) -> Option<String> {
    attrs
        .iter()
        .find(|(name, _)| name == wanted)
        .map(|(_, value)| value.clone())
}

fn create_link(
    parts: &mut Vec<String>,
    links: &mut Vec<(String, String)>,
    href: &str,
    label: &str,
) {
    let index = links.len();
    links.push((href.to_string(), link_label(href, label)));
    parts.push(format!("{LINK_MARKER}{index}{LINK_MARKER}"));
}

/// Turn bare URLs in text nodes into links too, without swallowing punctuation.
fn push_text_with_links(
    parts: &mut Vec<String>,
    links: &mut Vec<(String, String)>,
    value: &str,
) {
    let mut cursor = 0;

    for (start, raw) in find_urls(value) {
        let trailing = raw.trim_end_matches(|c| matches!(c, ')' | ',' | '.' | ';' | ':' | '!' | '?'));

        let Some(href) = clean_url(trailing) else {
            continue;
        };

        if start > cursor {
            parts.push(value[cursor..start].to_string());
        }

        create_link(parts, links, &href, trailing);
        parts.push(raw[trailing.len()..].to_string());
        cursor = start + raw.len();
    }

    if cursor < value.len() {
        parts.push(value[cursor..].to_string());
    }
}

/// Byte ranges of `http(s)://` and `www.` URLs in `value`.
fn find_urls(value: &str) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    let mut index = 0;

    while index < value.len() {
        if !starts_with_ci(value, index, "https://")
            && !starts_with_ci(value, index, "http://")
            && !starts_with_ci(value, index, "www.")
        {
            index += 1;
            continue;
        }

        // `www.` must start a word, not sit inside `examplewww.`.
        if starts_with_ci(value, index, "www.")
            && index > 0
            && {
                let previous = value.as_bytes()[index - 1];
                previous.is_ascii_alphanumeric() || previous == b'_' || previous == b'-'
            }
        {
            index += 1;
            continue;
        }

        let mut end = index;
        for (offset, character) in value[index..].char_indices() {
            if character.is_whitespace() || matches!(character, '<' | '>' | '"' | '\'') {
                break;
            }
            end = index + offset + character.len_utf8();
        }

        if end > index {
            found.push((index, value[index..end].to_string()));
        }

        index = end.max(index + 1);
    }

    found
}

fn starts_with_ci(value: &str, at: usize, needle: &str) -> bool {
    value.len() >= at + needle.len()
        && value.as_bytes()[at..at + needle.len()].eq_ignore_ascii_case(needle.as_bytes())
}

// ---------------------------------------------------------------------------
// URLs
// ---------------------------------------------------------------------------

/// Follow GameBanana's `/linkfilter` redirects and keep only http(s) URLs.
pub fn clean_url(raw: &str) -> Option<String> {
    let mut current = raw.trim().replace("&amp;", "&");
    if current.is_empty() {
        return None;
    }

    for _ in 0..4 {
        if !is_http(&current) {
            let decoded = percent_decode(&current);
            if decoded == current {
                return None;
            }
            current = decoded;
        }

        let parsed = parse_url(&current)?;
        if parsed.scheme != "http" && parsed.scheme != "https" {
            return None;
        }

        let host = parsed.host.to_lowercase();
        let is_game_banana = host == "gamebanana.com" || host.ends_with(".gamebanana.com");
        let path = parsed.path.trim_end_matches('/').to_lowercase();

        if !(is_game_banana && path == "/linkfilter") {
            return Some(current);
        }

        let target = query_param(parsed.query, "url")?.trim().to_string();
        if target.is_empty() {
            return None;
        }
        current = if is_http(&target) {
            target
        } else {
            percent_decode(&target)
        };
    }

    if is_http(&current) {
        Some(current)
    } else {
        None
    }
}

fn is_http(value: &str) -> bool {
    starts_with_ci(value, 0, "http://") || starts_with_ci(value, 0, "https://")
}

struct ParsedUrl<'a> {
    scheme: String,
    host: String,
    path: &'a str,
    query: Option<&'a str>,
}

fn parse_url(value: &str) -> Option<ParsedUrl<'_>> {
    let (scheme, rest) = value.split_once("://")?;
    let end = rest
        .find(|c| matches!(c, '/' | '?' | '#'))
        .unwrap_or(rest.len());
    let authority = &rest[..end];
    if authority.is_empty() {
        return None;
    }

    let host = authority.rsplit('@').next().unwrap_or(authority);
    let host = host.split(':').next().unwrap_or(host);
    if host.is_empty() {
        return None;
    }

    let remainder = &rest[end..];
    let without_fragment = remainder.split('#').next().unwrap_or(remainder);
    let (path, query) = match without_fragment.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (without_fragment, None),
    };
    let path = if path.is_empty() { "/" } else { path };

    Some(ParsedUrl {
        scheme: scheme.to_lowercase(),
        host: host.to_string(),
        path,
        query,
    })
}

fn query_param<'a>(query: Option<&'a str>, wanted: &str) -> Option<&'a str> {
    let query = query?;
    for pair in query.split('&') {
        let Some((name, value)) = pair.split_once('=') else {
            continue;
        };
        if name == wanted {
            return Some(value);
        }
    }
    None
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;

    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let (Some(high), Some(low)) = (hex(bytes[index + 1]), hex(bytes[index + 2])) {
                out.push(high * 16 + low);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }

    String::from_utf8_lossy(&out).into_owned()
}

fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn looks_like_url(value: &str) -> bool {
    if is_http(value) || starts_with_ci(value, 0, "www.") {
        return true;
    }

    // A bare `host.tld/path` label.
    let host = value.split('/').next().unwrap_or_default();
    match host.rsplit_once('.') {
        Some((name, tld)) => {
            !name.is_empty()
                && tld.len() >= 2
                && tld.chars().all(|c| c.is_ascii_alphabetic())
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
        }
        None => false,
    }
}

/// `https://www.patreon.com/creator` -> `patreon.com/creator`.
fn display_url(href: &str) -> String {
    let Some(parsed) = parse_url(href) else {
        return href.to_string();
    };

    let host = parsed.host.to_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host).to_string();
    let path = percent_decode(parsed.path);
    let path = path.trim_end_matches('/');
    let value = format!("{host}{path}");

    if value.chars().count() > 48 {
        host
    } else {
        value
    }
}

fn link_label(href: &str, label: &str) -> String {
    let trimmed = label.split_whitespace().collect::<Vec<_>>().join(" ");
    if !trimmed.is_empty() && !looks_like_url(&trimmed) {
        return trimmed;
    }
    display_url(href)
}

// ---------------------------------------------------------------------------
// Normalization
// ---------------------------------------------------------------------------

fn decode_entities(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let chars: Vec<char> = value.chars().collect();
    let mut index = 0;

    while index < chars.len() {
        if chars[index] != '&' {
            out.push(chars[index]);
            index += 1;
            continue;
        }

        let Some(end) = find_char(&chars, index + 1, ';') else {
            out.push('&');
            index += 1;
            continue;
        };

        let entity: String = chars[index + 1..end].iter().collect();
        match entity.as_str() {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            "nbsp" => out.push('\u{a0}'),
            _ => {
                let decoded = entity.strip_prefix('#').and_then(|digits| {
                    if let Some(hex) = digits.strip_prefix('x').or_else(|| digits.strip_prefix('X')) {
                        u32::from_str_radix(hex, 16).ok()
                    } else {
                        digits.parse::<u32>().ok()
                    }
                });

                match decoded.and_then(char::from_u32) {
                    Some(character) => out.push(character),
                    None => {
                        out.push('&');
                        out.push_str(&entity);
                        out.push(';');
                    }
                }
            }
        }

        index = end + 1;
    }

    out
}

/// Collapse runs of spaces, blank lines and non-breaking spaces, exactly like a
/// rendered HTML block would look.
fn normalize(value: &str) -> String {
    let value = value.replace('\u{a0}', " ").replace('\r', "\n");
    let text: String = value
        .split('\n')
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect::<Vec<_>>()
        .join("\n");

    let mut text = text;
    while text.contains("\n\n\n") {
        text = text.replace("\n\n\n", "\n\n");
    }
    text.trim_matches('\n').to_string()
}

fn normalize_segments(text: String, links: Vec<(String, String)>) -> Vec<Segment> {
    let normalized = normalize(&text);
    let chars: Vec<char> = normalized.chars().collect();
    let mut segments = Vec::new();
    let mut cursor = 0;

    while cursor < chars.len() {
        if chars[cursor] != LINK_MARKER {
            let start = cursor;
            while cursor < chars.len() && chars[cursor] != LINK_MARKER {
                cursor += 1;
            }
            segments.push(Segment::Text {
                text: chars[start..cursor].iter().collect(),
            });
            continue;
        }

        let Some(end) = find_char(&chars, cursor + 1, LINK_MARKER) else {
            break;
        };
        let index: String = chars[cursor + 1..end].iter().collect();
        if let Ok(index) = index.parse::<usize>() {
            if let Some((href, label)) = links.get(index) {
                segments.push(Segment::Link {
                    text: label.clone(),
                    href: href.clone(),
                });
            }
        }
        cursor = end + 1;
    }

    segments
}

// ---------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------

fn find_char(chars: &[char], start: usize, needle: char) -> Option<usize> {
    chars[start.min(chars.len())..]
        .iter()
        .position(|c| *c == needle)
        .map(|offset| start + offset)
}

fn find_str(chars: &[char], start: usize, needle: &str) -> Option<usize> {
    let needle: Vec<char> = needle.chars().collect();
    if needle.is_empty() || start >= chars.len() {
        return None;
    }

    (start..chars.len()).find(|index| chars[*index..].starts_with(&needle))
}

fn find_ci(chars: &[char], start: usize, needle: &str) -> Option<usize> {
    let needle: Vec<char> = needle.chars().collect();
    if needle.is_empty() || start >= chars.len() {
        return None;
    }

    (start..chars.len()).find(|index| {
        chars[*index..]
            .iter()
            .take(needle.len())
            .map(|c| c.to_ascii_lowercase())
            .eq(needle.iter().map(|c| c.to_ascii_lowercase()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(value: &str) -> Segment {
        Segment::Text {
            text: value.to_string(),
        }
    }

    fn link(label: &str, href: &str) -> Segment {
        Segment::Link {
            text: label.to_string(),
            href: href.to_string(),
        }
    }

    #[test]
    fn converts_html_blocks_and_breaks_to_text() {
        let segments = parse(Some("<div>Hello<br>world</div><p>Second</p>"));

        assert_eq!(segments, vec![text("Hello\nworld\n\nSecond")]);
    }

    #[test]
    fn keeps_anchors_and_unwraps_the_link_filter() {
        let segments = parse(Some(
            r#"<a href="https://gamebanana.com/linkfilter?url=https%3A%2F%2Fexample.com%2Fmod">Creator</a>"#,
        ));

        assert_eq!(segments, vec![link("Creator", "https://example.com/mod")]);
    }

    #[test]
    fn labels_a_url_labelled_with_a_url_by_its_domain() {
        let segments = parse(Some(
            r#"<a href="https://www.patreon.com/creator">https://www.patreon.com/creator</a>"#,
        ));

        assert_eq!(
            segments,
            vec![link("patreon.com/creator", "https://www.patreon.com/creator")]
        );
    }

    #[test]
    fn links_bare_urls_without_swallowing_punctuation() {
        let segments = parse(Some("See https://example.com/mod, thanks."));

        assert_eq!(
            segments,
            vec![
                text("See "),
                link("example.com/mod", "https://example.com/mod"),
                text(", thanks.")
            ]
        );
    }

    #[test]
    fn decodes_entities_and_drops_images_without_alt() {
        assert_eq!(
            parse(Some("Tom &amp; Jerry &lt;3")),
            vec![text("Tom & Jerry <3")]
        );
        assert_eq!(parse(Some(r#"<img src="x.png">Done"#)), vec![text("Done")]);
        assert_eq!(
            parse(Some(r#"<img src="x.png" alt="preview">Done"#)),
            vec![text("[preview]Done")]
        );
    }

    #[test]
    fn lists_become_bullets() {
        assert_eq!(
            parse(Some("<ul><li>One</li><li>Two</li></ul>")),
            vec![text("• One\n\n• Two")]
        );
    }

    #[test]
    fn handles_bbcode_fallbacks() {
        assert_eq!(
            parse(Some("Line[br]next")),
            vec![text("Line\nnext")]
        );
        assert_eq!(
            parse(Some("[b]Bold[/b] and [i]italic[/i]")),
            vec![text("Bold and italic")]
        );
        assert_eq!(
            parse(Some("[img]https://example.com/x.png[/img]Kept")),
            vec![text("Kept")]
        );
        assert_eq!(
            parse(Some("[url=https://example.com]site[/url]")),
            vec![
                text("site ("),
                link("example.com", "https://example.com"),
                text(")")
            ]
        );
    }

    #[test]
    fn collapses_whitespace_and_blank_runs() {
        assert_eq!(parse(Some("  A   b  \n\n\n\nC  ")), vec![text("A b\n\nC")]);
    }

    #[test]
    fn rejects_non_http_links() {
        assert_eq!(clean_url("javascript:alert(1)"), None);
        assert_eq!(clean_url("mailto:a@b.c"), None);
        assert_eq!(
            clean_url("https://example.com/a/"),
            Some("https://example.com/a/".to_string())
        );
    }

    #[test]
    fn ignores_script_content() {
        assert_eq!(
            parse(Some("<script>var x = '<b>';</script>Visible")),
            vec![text("Visible")]
        );
    }

    #[test]
    fn empty_input_yields_no_segments() {
        assert!(parse(None).is_empty());
        assert!(parse(Some("   ")).is_empty());
    }
}
