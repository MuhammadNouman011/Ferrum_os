//! A small HTML engine for the Ferrum browser.
//!
//!   tokenizer -> tags, text and entities (&amp; &nbsp; &#8217; ...)
//!   builder   -> a flat list of styled inline items and block breaks
//!   layout    -> word-wrapped lines for a given width (proportional font)
//!
//! Supported: headings, paragraphs, links, lists, bold/italic, <pre>/<code>,
//! <hr>, <br>, blockquote, tables (as rows), <img alt>, forms (shown as text),
//! <title>. Scripts and styles are skipped.

use crate::font::Weight;
use crate::gfx::FontSize;
use alloc::string::String;
use alloc::vec::Vec;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub mono: bool,
    /// 0 = body text, 1..3 = heading level
    pub heading: u8,
    pub link: Option<u32>,
    pub quote: bool,
}

pub enum Item {
    Text(String, Style),
    /// line break; `gap` adds an empty half line (paragraph)
    Break { gap: bool },
    Rule,
    Bullet(u8, Option<u32>),
}

pub struct Page {
    pub title: String,
    pub items: Vec<Item>,
    pub links: Vec<String>,
    /// <form action> + first text input name, for simple GET search forms
    pub forms: Vec<(String, String)>,
}

/// Keeps characters the UI font can draw (Latin, typographic quotes and dashes);
/// replaces the rest with ASCII look-alikes or '?'.
pub fn ascii_fold(c: char) -> char {
    if c == '\u{a0}' || ('\u{2000}'..='\u{200b}').contains(&c) || c == '\u{202f}' {
        return ' ';
    }
    if crate::font::has_glyph(c) {
        return c;
    }
    match c {
        '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{2032}' => '\'',
        '\u{201c}' | '\u{201d}' | '\u{201e}' | '\u{2033}' | '\u{ab}' | '\u{bb}' => '"',
        '\u{2013}' | '\u{2014}' | '\u{2212}' | '\u{2010}' | '\u{2011}' => '-',
        '\u{2022}' | '\u{b7}' | '\u{2027}' => '*',
        '\u{2026}' => '.',
        '\u{a0}' | '\u{2009}' | '\u{200a}' | '\u{202f}' | '\u{2002}' | '\u{2003}' => ' ',
        '\u{a9}' => 'c',
        '\u{ae}' => 'R',
        '\u{b0}' => 'o',
        '\u{d7}' => 'x',
        '\u{e0}'..='\u{e5}' => 'a',
        '\u{e8}'..='\u{eb}' => 'e',
        '\u{ec}'..='\u{ef}' => 'i',
        '\u{f2}'..='\u{f6}' => 'o',
        '\u{f9}'..='\u{fc}' => 'u',
        '\u{e7}' => 'c',
        '\u{f1}' => 'n',
        '\u{c0}'..='\u{c5}' => 'A',
        '\u{c8}'..='\u{cb}' => 'E',
        '\u{c9}' => 'E',
        '\u{d6}' | '\u{d3}' => 'O',
        '\u{dc}' => 'U',
        '\u{df}' => 's',
        c if (c as u32) < 128 => c,
        _ => '?',
    }
}

fn entity(name: &str) -> Option<char> {
    if let Some(num) = name.strip_prefix('#') {
        let v = if let Some(h) = num.strip_prefix(['x', 'X']) { u32::from_str_radix(h, 16).ok()? } else { num.parse().ok()? };
        return char::from_u32(v);
    }
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        "copy" => '\u{a9}',
        "reg" => '\u{ae}',
        "mdash" => '\u{2014}',
        "ndash" => '\u{2013}',
        "hellip" => '\u{2026}',
        "rsquo" | "lsquo" => '\'',
        "rdquo" | "ldquo" => '"',
        "laquo" | "raquo" => '"',
        "bull" | "middot" => '*',
        "times" => 'x',
        "deg" => '\u{b0}',
        _ => return None,
    })
}

/// Decodes entities and folds to the font's character set.
pub fn decode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.extend(rest[..i].chars().map(ascii_fold));
        let after = &rest[i + 1..];
        match after.find(';') {
            Some(j) if j <= 10 => match entity(&after[..j]) {
                Some(c) => {
                    out.push(ascii_fold(c));
                    rest = &after[j + 1..];
                }
                None => {
                    out.push('&');
                    rest = after;
                }
            },
            _ => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.extend(rest.chars().map(ascii_fold));
    out
}

fn attr(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let mut search = 0;
    while let Some(pos) = lower[search..].find(name) {
        let at = search + pos;
        search = at + name.len();
        // must be a whole attribute name
        let before_ok = at == 0 || lower.as_bytes()[at - 1].is_ascii_whitespace();
        let rest = lower[search..].trim_start();
        if !before_ok || !rest.starts_with('=') {
            continue;
        }
        let vstart = tag.len() - rest.len() + 1;
        let v = tag[vstart..].trim_start();
        let val = if let Some(q) = v.strip_prefix('"') {
            q.split('"').next().unwrap_or("")
        } else if let Some(q) = v.strip_prefix('\'') {
            q.split('\'').next().unwrap_or("")
        } else {
            v.split(|c: char| c.is_whitespace() || c == '>').next().unwrap_or("")
        };
        return Some(decode(val));
    }
    None
}

/// Plain text of an HTML document (for the AI and previews).
pub fn strip_tags(html: &str) -> String {
    let page = parse(html);
    let mut out = String::new();
    for it in &page.items {
        match it {
            Item::Text(t, _) => out.push_str(t),
            Item::Break { .. } => out.push(' '),
            _ => {}
        }
    }
    let mut collapsed = String::new();
    let mut space = false;
    for c in out.chars() {
        if c.is_whitespace() {
            if !space {
                collapsed.push(' ');
            }
            space = true;
        } else {
            collapsed.push(c);
            space = false;
        }
    }
    collapsed
}

pub fn parse(html: &str) -> Page {
    let mut page = Page { title: String::new(), items: Vec::new(), links: Vec::new(), forms: Vec::new() };
    let mut style = Style::default();
    let mut bold = 0i32;
    let mut italic = 0i32;
    let mut pre = 0i32;
    let mut list_depth = 0u8;
    let mut ordered: Vec<u32> = Vec::new();
    let mut in_title = false;
    let mut skip_until: Option<&'static str> = None;
    let mut i = 0;
    let bytes = html.as_bytes();
    let mut last_break = true;

    let push_break = |items: &mut Vec<Item>, gap: bool, last: &mut bool| {
        if !*last {
            items.push(Item::Break { gap });
        } else if gap {
            if let Some(Item::Break { gap: g }) = items.last_mut() {
                *g = true;
            }
        }
        *last = true;
    };

    while i < bytes.len() {
        if bytes[i] == b'<' {
            // comment
            if html[i..].starts_with("<!--") {
                i = html[i..].find("-->").map(|e| i + e + 3).unwrap_or(bytes.len());
                continue;
            }
            // find the closing '>' but skip any inside quoted attribute values
            // (Wikipedia puts JSON with '>' in data-mw attributes)
            let end = {
                let mut j = i + 1;
                let mut quote = 0u8;
                while j < bytes.len() {
                    let b = bytes[j];
                    if quote != 0 {
                        if b == quote { quote = 0; }
                    } else if b == b'"' || b == b'\'' {
                        // only a quote right after '=' (optionally spaced) opens a value
                        let mut k = j;
                        while k > i && bytes[k - 1] == b' ' { k -= 1; }
                        if k > i && bytes[k - 1] == b'=' { quote = b; }
                    } else if b == b'>' {
                        break;
                    }
                    j += 1;
                }
                if j >= bytes.len() { break; }
                j
            };
            let tag = &html[i + 1..end];
            i = end + 1;
            let closing = tag.starts_with('/');
            let name: String = tag
                .trim_start_matches('/')
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric())
                .collect::<String>()
                .to_ascii_lowercase();
            if let Some(stop) = skip_until {
                if closing && name == stop {
                    skip_until = None;
                }
                continue;
            }
            match (name.as_str(), closing) {
                ("script", false) => skip_until = Some("script"),
                ("style", false) => skip_until = Some("style"),
                ("noscript", false) => skip_until = Some("noscript"),
                ("svg", false) => skip_until = Some("svg"),
                ("head", true) => {}
                ("title", c) => in_title = !c,
                ("br", _) => {
                    page.items.push(Item::Break { gap: false });
                    last_break = true;
                }
                ("p" | "div" | "section" | "article" | "header" | "footer" | "main" | "nav" | "form" | "dl" | "figure" | "center", _) => {
                    push_break(&mut page.items, name == "p", &mut last_break)
                }
                ("tr" | "dt" | "dd" | "figcaption" | "caption" | "summary", _) => push_break(&mut page.items, false, &mut last_break),
                ("td" | "th", false) => page.items.push(Item::Text(String::from("  "), style)),
                ("h1" | "h2" | "h3" | "h4" | "h5" | "h6", c) => {
                    push_break(&mut page.items, true, &mut last_break);
                    style.heading = if c { 0 } else { (name.as_bytes()[1] - b'0').min(3) };
                }
                ("b" | "strong", c) => bold += if c { -1 } else { 1 },
                ("i" | "em" | "cite" | "var", c) => italic += if c { -1 } else { 1 },
                ("pre", c) => {
                    push_break(&mut page.items, true, &mut last_break);
                    pre += if c { -1 } else { 1 };
                }
                ("code" | "tt" | "kbd" | "samp", c) => style.mono = !c,
                ("blockquote", c) => {
                    push_break(&mut page.items, true, &mut last_break);
                    style.quote = !c;
                }
                ("ul" | "ol", false) => {
                    push_break(&mut page.items, false, &mut last_break);
                    list_depth = list_depth.saturating_add(1);
                    ordered.push(if name == "ol" { 1 } else { 0 });
                }
                ("ul" | "ol", true) => {
                    push_break(&mut page.items, false, &mut last_break);
                    list_depth = list_depth.saturating_sub(1);
                    ordered.pop();
                }
                ("li", false) => {
                    push_break(&mut page.items, false, &mut last_break);
                    let n = ordered.last_mut().map(|n| {
                        let v = *n;
                        if *n > 0 {
                            *n += 1;
                        }
                        v
                    });
                    page.items.push(Item::Bullet(list_depth.max(1), n.filter(|v| *v > 0)));
                    last_break = false;
                }
                ("hr", _) => {
                    push_break(&mut page.items, false, &mut last_break);
                    page.items.push(Item::Rule);
                    page.items.push(Item::Break { gap: false });
                    last_break = true;
                }
                ("a", false) => {
                    if let Some(href) = attr(tag, "href") {
                        page.links.push(href);
                        style.link = Some(page.links.len() as u32 - 1);
                    }
                }
                ("a", true) => style.link = None,
                ("img", _) => {
                    let alt = attr(tag, "alt").unwrap_or_default();
                    if !alt.trim().is_empty() && alt.len() < 80 {
                        page.items.push(Item::Text(alloc::format!("[{}]", alt.trim()), Style { italic: true, ..style }));
                        last_break = false;
                    }
                }
                ("input", _) => {
                    let ty = attr(tag, "type").unwrap_or_default().to_ascii_lowercase();
                    if ty == "submit" || ty == "button" {
                        let v = attr(tag, "value").unwrap_or_else(|| String::from("Submit"));
                        page.items.push(Item::Text(alloc::format!("[ {} ]", v), Style { bold: true, ..style }));
                        last_break = false;
                    } else if ty.is_empty() || ty == "text" || ty == "search" {
                        let name = attr(tag, "name").unwrap_or_default();
                        if let Some(f) = page.forms.last_mut() {
                            if f.1.is_empty() {
                                f.1 = name;
                            }
                        }
                        page.items.push(Item::Text(String::from("[____________]"), style));
                        last_break = false;
                    }
                }
                ("form", false) => {
                    let action = attr(tag, "action").unwrap_or_default();
                    page.forms.push((action, String::new()));
                }
                _ => {}
            }
            style.bold = bold > 0 || style.heading > 0;
            style.italic = italic > 0;
            if pre > 0 {
                style.mono = true;
            }
            continue;
        }
        // text run
        let end = html[i..].find('<').map(|e| i + e).unwrap_or(bytes.len());
        let raw = &html[i..end];
        i = end;
        if skip_until.is_some() {
            continue;
        }
        let text = decode(raw);
        if in_title {
            page.title.push_str(text.trim());
            continue;
        }
        if pre > 0 {
            for (n, line) in text.split('\n').enumerate() {
                if n > 0 {
                    page.items.push(Item::Break { gap: false });
                }
                if !line.is_empty() {
                    page.items.push(Item::Text(line.replace('\t', "    "), Style { mono: true, ..style }));
                }
            }
            last_break = text.ends_with('\n');
            continue;
        }
        // collapse whitespace like a browser does
        let mut t = String::new();
        let mut space = false;
        for c in text.chars() {
            if c.is_whitespace() {
                space = true;
            } else {
                if space && !(t.is_empty() && last_break) {
                    t.push(' ');
                }
                space = false;
                t.push(c);
            }
        }
        if space && !t.is_empty() {
            t.push(' ');
        }
        if t.is_empty() {
            if space && !last_break {
                page.items.push(Item::Text(String::from(" "), style));
            }
            continue;
        }
        page.items.push(Item::Text(t, style));
        last_break = false;
    }
    page
}

// ---- layout ------------------------------------------------------------------------

pub struct Span {
    pub x: usize,
    /// width in pixels
    pub w: usize,
    pub text: String,
    pub style: Style,
}

pub struct Line {
    pub y: usize,
    pub height: usize,
    pub spans: Vec<Span>,
    pub rule: bool,
}

pub fn font_for(st: &Style) -> FontSize {
    if st.heading == 1 || st.heading == 2 { FontSize::Medium } else { FontSize::Small }
}

/// Body text size of the browser (px). Pages are set like a reading view.
pub const BODY_PX: u16 = 16;

/// Pixel size and weight of a span's font.
pub fn font_px(st: &Style) -> (u16, Weight) {
    match st.heading {
        1 => (30, Weight::Semibold),
        2 => (23, Weight::Semibold),
        3 => (19, Weight::Semibold),
        _ if st.bold => (BODY_PX, Weight::Semibold),
        _ if st.mono => (BODY_PX - 1, Weight::Regular),
        _ => (BODY_PX, Weight::Regular),
    }
}

/// Height of a line of text in this style (font size plus leading).
pub fn line_h(st: &Style) -> usize {
    let (px, _) = font_px(st);
    if st.heading > 0 { px as usize * 13 / 10 + 6 } else { px as usize * 16 / 10 }
}

/// Width of `text` drawn in style `st`.
pub fn span_width(text: &str, st: &Style) -> usize {
    let (px, w) = font_px(st);
    crate::font::width(text, px, w)
}

/// Lays the page out for a content area `width` pixels wide.
pub fn layout(page: &Page, width: usize) -> (Vec<Line>, usize) {
    let mut lines: Vec<Line> = Vec::new();
    let mut cur = Line { y: 0, height: 0, spans: Vec::new(), rule: false };
    let mut x = 0usize;
    let mut y = 0usize;
    let mut indent = 0usize;
    let small_h = line_h(&Style::default());

    fn finish(lines: &mut Vec<Line>, cur: &mut Line, y: &mut usize, min_h: usize) {
        let h = if cur.height == 0 { min_h } else { cur.height };
        cur.height = h;
        cur.y = *y;
        *y += h;
        lines.push(core::mem::replace(cur, Line { y: 0, height: 0, spans: Vec::new(), rule: false }));
    }

    for item in &page.items {
        match item {
            Item::Break { gap } => {
                if !cur.spans.is_empty() {
                    finish(&mut lines, &mut cur, &mut y, small_h);
                }
                if *gap {
                    y += small_h * 6 / 10;
                }
                indent = 0;
                x = 0;
            }
            Item::Rule => {
                if !cur.spans.is_empty() {
                    finish(&mut lines, &mut cur, &mut y, small_h);
                }
                cur.rule = true;
                finish(&mut lines, &mut cur, &mut y, small_h);
                x = 0;
            }
            Item::Bullet(depth, num) => {
                indent = *depth as usize * 26;
                x = indent;
                let mark = match num {
                    Some(n) => alloc::format!("{n}."),
                    None => String::from(if *depth % 2 == 1 { "•" } else { "–" }),
                };
                let w = span_width(&mark, &Style::default());
                cur.spans.push(Span { x: x.saturating_sub(w + 8), w, text: mark, style: Style::default() });
                cur.height = cur.height.max(small_h);
            }
            Item::Text(text, st) => {
                let lh = line_h(st);
                let base_x = if st.quote { 20 } else { 0 };
                if x < base_x {
                    x = base_x;
                }
                // word wrap, keeping spaces attached to the word before them
                let mut word_start = 0;
                let tb = text.as_bytes();
                let mut pos = 0;
                while pos <= tb.len() {
                    let at_end = pos == tb.len();
                    if at_end || tb[pos] == b' ' {
                        let piece_end = if at_end { pos } else { pos + 1 };
                        let piece = &text[word_start..piece_end];
                        if !piece.is_empty() {
                            let pw = span_width(piece.trim_end(), st);
                            if x + pw > width && x > indent.max(base_x) && !piece.trim().is_empty() {
                                finish(&mut lines, &mut cur, &mut y, small_h);
                                x = indent.max(base_x);
                            }
                            let mut p = piece;
                            if x == indent.max(base_x) {
                                p = p.trim_start();
                            }
                            // very long words (URLs) are cut to the line
                            while !p.is_empty() {
                                let mut cut = p.len();
                                while cut > 1 && x + span_width(&p[..cut], st) > width + 4 {
                                    cut = (cut * 3 / 4).max(1);
                                    while cut > 0 && !p.is_char_boundary(cut) {
                                        cut -= 1;
                                    }
                                }
                                if cut == 0 {
                                    break;
                                }
                                let (a, b) = p.split_at(cut);
                                let aw = span_width(a, st);
                                // merge with the previous span if it has the same style
                                match cur.spans.last_mut() {
                                    Some(last) if last.style == *st && last.x + last.w == x => {
                                        last.text.push_str(a);
                                        last.w += aw;
                                    }
                                    _ => cur.spans.push(Span { x, w: aw, text: String::from(a), style: *st }),
                                }
                                cur.height = cur.height.max(lh);
                                x += aw;
                                p = b;
                                if !p.is_empty() {
                                    finish(&mut lines, &mut cur, &mut y, small_h);
                                    x = indent.max(base_x);
                                }
                            }
                        }
                        word_start = piece_end;
                    }
                    pos += 1;
                }
            }
        }
    }
    if !cur.spans.is_empty() {
        finish(&mut lines, &mut cur, &mut y, small_h);
    }
    (lines, y)
}
