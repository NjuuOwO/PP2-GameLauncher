//! Small Markdown renderer for GitHub release notes: headings, bullet and numbered lists,
//! quotes, rules, code blocks and inline **bold**, *italic*, `code`, [links](url) and bare
//! URLs. Parsing is separate from drawing so it can be tested.

use crate::theme::p as pal;
use eframe::egui::{self, FontFamily, FontId, RichText};

/// Font family registered by the app for bold text (Segoe UI Semibold).
pub const BOLD: &str = "bold";

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub link: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Heading(u8, Vec<Span>),
    Paragraph(Vec<Span>),
    /// Indent level (0 = top), spans.
    Bullet(usize, Vec<Span>),
    /// Indent level, number as written ("3."), spans.
    Numbered(usize, String, Vec<Span>),
    Quote(Vec<Span>),
    Code(Vec<String>),
    Rule,
}

/// Splits Markdown into blocks. Consecutive plain lines form one paragraph.
pub fn parse(text: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut para: Vec<String> = Vec::new();
    let mut code: Option<Vec<String>> = None;
    let flush = |para: &mut Vec<String>, blocks: &mut Vec<Block>| {
        if !para.is_empty() {
            blocks.push(Block::Paragraph(inline(&para.join(" "))));
            para.clear();
        }
    };
    for raw in text.replace("\r\n", "\n").lines() {
        let line = raw.trim_end();
        if let Some(lines) = code.as_mut() {
            if line.trim_start().starts_with("```") {
                blocks.push(Block::Code(code.take().unwrap_or_default()));
            } else {
                lines.push(line.to_string());
            }
            continue;
        }
        let trimmed = line.trim_start();
        let indent = (line.len() - trimmed.len()) / 2;
        if trimmed.starts_with("```") {
            flush(&mut para, &mut blocks);
            code = Some(Vec::new());
        } else if trimmed.is_empty() {
            flush(&mut para, &mut blocks);
        } else if is_rule(trimmed) {
            flush(&mut para, &mut blocks);
            blocks.push(Block::Rule);
        } else if let Some((level, rest)) = heading(trimmed) {
            flush(&mut para, &mut blocks);
            blocks.push(Block::Heading(level, inline(rest)));
        } else if let Some(rest) = ["- ", "* ", "+ "].iter().find_map(|m| trimmed.strip_prefix(m)) {
            flush(&mut para, &mut blocks);
            blocks.push(Block::Bullet(indent, inline(rest.trim())));
        } else if let Some((num, rest)) = numbered(trimmed) {
            flush(&mut para, &mut blocks);
            blocks.push(Block::Numbered(indent, num, inline(rest)));
        } else if let Some(rest) = trimmed.strip_prefix('>') {
            flush(&mut para, &mut blocks);
            blocks.push(Block::Quote(inline(rest.trim())));
        } else {
            para.push(trimmed.to_string());
        }
    }
    if let Some(lines) = code {
        blocks.push(Block::Code(lines));
    }
    flush(&mut para, &mut blocks);
    blocks
}

fn is_rule(s: &str) -> bool {
    let c: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    c.len() >= 3 && (c.chars().all(|x| x == '-') || c.chars().all(|x| x == '*') || c.chars().all(|x| x == '_'))
}

fn heading(s: &str) -> Option<(u8, &str)> {
    let hashes = s.chars().take_while(|c| *c == '#').count();
    if (1..=6).contains(&hashes) && s[hashes..].starts_with(' ') {
        Some((hashes as u8, s[hashes..].trim().trim_end_matches('#').trim()))
    } else {
        None
    }
}

fn numbered(s: &str) -> Option<(String, &str)> {
    let digits = s.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits == 0 || digits > 3 {
        return None;
    }
    let rest = &s[digits..];
    let rest = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") "))?;
    Some((format!("{}.", &s[..digits]), rest.trim()))
}

/// Inline formatting. Underscores are not treated as emphasis (file_names stay intact).
pub fn inline(s: &str) -> Vec<Span> {
    let chars: Vec<char> = s.chars().collect();
    let mut spans: Vec<Span> = Vec::new();
    let (mut bold, mut italic) = (false, false);
    let mut buf = String::new();
    let push = |spans: &mut Vec<Span>, buf: &mut String, bold: bool, italic: bool| {
        if !buf.is_empty() {
            spans.push(Span { text: std::mem::take(buf), bold, italic, ..Default::default() });
        }
    };
    let mut i = 0;
    while i < chars.len() {
        let rest: String = chars[i..].iter().collect();
        // `code`
        if chars[i] == '`' {
            if let Some(end) = chars[i + 1..].iter().position(|c| *c == '`') {
                push(&mut spans, &mut buf, bold, italic);
                spans.push(Span { text: chars[i + 1..i + 1 + end].iter().collect(), code: true, ..Default::default() });
                i += end + 2;
                continue;
            }
        }
        // **bold** / __bold__
        if rest.starts_with("**") || rest.starts_with("__") {
            push(&mut spans, &mut buf, bold, italic);
            bold = !bold;
            i += 2;
            continue;
        }
        // *italic*
        if chars[i] == '*' {
            push(&mut spans, &mut buf, bold, italic);
            italic = !italic;
            i += 1;
            continue;
        }
        // [text](url)
        if chars[i] == '[' {
            if let Some(close) = chars[i..].iter().position(|c| *c == ']') {
                let after = i + close + 1;
                if chars.get(after) == Some(&'(') {
                    if let Some(end) = chars[after..].iter().position(|c| *c == ')') {
                        let label: String = chars[i + 1..i + close].iter().collect();
                        let url: String = chars[after + 1..after + end].iter().collect();
                        push(&mut spans, &mut buf, bold, italic);
                        let label = inline(&label).into_iter().map(|s| s.text).collect::<String>();
                        spans.push(Span { text: label, bold, italic, link: Some(url.trim().to_string()), ..Default::default() });
                        i = after + end + 1;
                        continue;
                    }
                }
            }
        }
        // bare http(s) URL
        if (rest.starts_with("https://") || rest.starts_with("http://")) && (i == 0 || !chars[i - 1].is_alphanumeric()) {
            let len = chars[i..].iter().position(|c| c.is_whitespace() || *c == ')' || *c == '>').unwrap_or(chars.len() - i);
            let mut url: String = chars[i..i + len].iter().collect();
            while url.ends_with(['.', ',', ';', ':', '!', '?']) {
                url.pop();
            }
            let used = url.chars().count();
            push(&mut spans, &mut buf, bold, italic);
            spans.push(Span { text: url.clone(), bold, italic, link: Some(url), ..Default::default() });
            i += used;
            continue;
        }
        buf.push(chars[i]);
        i += 1;
    }
    push(&mut spans, &mut buf, bold, italic);
    spans
}

/// Draws the Markdown text.
pub fn show(ui: &mut egui::Ui, text: &str) {
    for block in parse(text) {
        match block {
            Block::Heading(level, spans) => {
                ui.add_space(if level <= 2 { 6.0 } else { 4.0 });
                let size = match level {
                    1 => 21.0,
                    2 => 18.0,
                    _ => 16.0,
                };
                line(ui, &spans, Some(size), 0.0, None);
            }
            Block::Paragraph(spans) => line(ui, &spans, None, 0.0, None),
            Block::Bullet(indent, spans) => line(ui, &spans, None, 14.0 + indent as f32 * 18.0, Some(if indent == 0 { "•" } else { "–" }.into())),
            Block::Numbered(indent, num, spans) => line(ui, &spans, None, 14.0 + indent as f32 * 18.0, Some(num)),
            Block::Quote(spans) => {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(egui::vec2(3.0, 18.0), egui::Sense::hover());
                    ui.painter().rect_filled(r, 1.0, pal().muted);
                    ui.add_space(6.0);
                    ui.vertical(|ui| line(ui, &spans, None, 0.0, None));
                });
            }
            Block::Code(lines) => {
                egui::Frame::none().fill(pal().field).rounding(6.0).inner_margin(egui::Margin::symmetric(10.0, 6.0)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(lines.join("\n")).monospace());
                });
            }
            Block::Rule => {
                ui.separator();
            }
        }
    }
}

fn line(ui: &mut egui::Ui, spans: &[Span], size: Option<f32>, indent: f32, marker: Option<String>) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        if indent > 0.0 {
            ui.add_space(indent - 14.0);
        }
        if let Some(m) = marker {
            ui.add_sized([14.0 + if m.len() > 2 { 10.0 } else { 0.0 }, 18.0], egui::Label::new(RichText::new(m).color(pal().accent)));
            ui.add_space(4.0);
        }
        for s in spans {
            let mut t = RichText::new(&s.text);
            if let Some(size) = size {
                t = t.size(size).color(pal().accent).family(FontFamily::Name(BOLD.into()));
            }
            if s.bold && !s.code {
                t = t.family(FontFamily::Name(BOLD.into()));
            }
            if s.italic {
                t = t.italics();
            }
            // The theme overrides text colours, so links get theirs explicitly.
            if s.link.is_some() && size.is_none() {
                t = t.color(pal().accent).underline();
            }
            if s.code {
                t = t.font(FontId::monospace(13.5)).background_color(pal().field);
            }
            match &s.link {
                // Only web links open (in the default browser), nothing local.
                Some(url) if url.starts_with("http://") || url.starts_with("https://") => {
                    if ui.link(t).on_hover_text(url).clicked() {
                        crate::winutil::shell_open(url);
                    }
                }
                _ => {
                    ui.label(t);
                }
            }
        }
    });
}
