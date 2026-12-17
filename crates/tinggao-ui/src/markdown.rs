use crate::design;
use crate::desktop::BOLD_FAMILY;
use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{self, Color32, CornerRadius, FontFamily, FontId, Margin, RichText, Sense, Stroke};
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use std::borrow::Cow;

const BASE_SIZE: f32 = 14.0;
const BASE_LINE_HEIGHT: f32 = 14.0 * 1.75;
const TABLE_SIZE: f32 = 13.0;
const BLOCK_GAP: f32 = 8.0;
const OVERSCAN: f32 = 180.0;

#[derive(Default)]
pub struct MarkdownView {
    source: String,
    blocks: Vec<Block>,
    rendered_len: usize,
    committed_len: usize,
    committed_blocks: usize,
    width: f32,
    heights: Vec<f32>,
    #[cfg(test)]
    rendered_indices: Vec<usize>,
}

#[derive(Clone, PartialEq)]
enum Block {
    Paragraph(Vec<Span>),
    Heading(u32, Vec<Span>),
    Code(String),
    Quote(Vec<Span>),
    List(Vec<Vec<Span>>),
    Table(Vec<Vec<Vec<Span>>>),
    Rule,
    Unsafe(String),
}

#[derive(Clone, PartialEq)]
struct Span {
    text: String,
    strong: bool,
    emphasis: bool,
    code: bool,
    strike: bool,
    link: Option<String>,
}

impl MarkdownView {
    pub fn update(&mut self, source: &str) {
        if self.source == source { return; }
        let safe = incremental_safe(source);
        let can_append = safe && !self.source.is_empty() && source.starts_with(&self.source);
        if can_append {
            let stable = complete_boundary(source);
            if stable >= self.committed_len {
                self.blocks.truncate(self.committed_blocks);
                self.heights.truncate(self.committed_blocks);
                self.blocks.extend(parse(&source[self.committed_len..stable]));
                self.committed_len = stable;
                self.committed_blocks = self.blocks.len();
                self.heights.resize(self.committed_blocks, 0.0);
                self.blocks.extend(parse(&source[stable..]));
            } else {
                self.rebuild(source, safe);
            }
        } else {
            self.rebuild(source, safe);
        }
        self.source.clear();
        self.source.push_str(source);
        self.heights.resize(self.blocks.len(), 0.0);
        self.rendered_len = 0;
    }

    fn rebuild(&mut self, source: &str, safe: bool) {
        let new_blocks = if safe {
            self.committed_len = complete_boundary(source);
            let mut blocks = parse(&source[..self.committed_len]);
            self.committed_blocks = blocks.len();
            blocks.extend(parse(&source[self.committed_len..]));
            blocks
        } else {
            self.committed_len = 0;
            self.committed_blocks = 0;
            parse(source)
        };
        let mut new_heights = vec![0.0; new_blocks.len()];
        for index in 0..new_blocks.len().min(self.blocks.len()) {
            if new_blocks[index] != self.blocks[index] {
                break;
            }
            if let Some(&height) = self.heights.get(index) {
                new_heights[index] = height;
            }
        }
        self.blocks = new_blocks;
        self.heights = new_heights;
    }

    pub fn show_viewport(&mut self, ui: &mut egui::Ui, viewport: egui::Rect, formatted: bool, source: &str) {
        if self.source != source { self.update(source); }
        let width = ui.available_width().max(1.0);
        if (self.width - width).abs() > 1.0 {
            self.width = width;
            self.heights.fill(0.0);
            self.rendered_len = 0;
        }
        let palette = design::current_palette(ui);
        if !formatted {
            ui.add(
                egui::Label::new(
                    RichText::new(source)
                        .size(BASE_SIZE)
                        .color(palette.text)
                        .line_height(Some(BASE_LINE_HEIGHT)),
                )
                .wrap()
                .selectable(true),
            );
            return;
        }
        if source.is_empty() { return; }
        let origin = ui.min_rect().min;
        let bold_family = resolve_bold_family(ui.ctx());
        let visible_top = viewport.top() - OVERSCAN;
        let visible_bottom = viewport.bottom() + OVERSCAN;
        let mut y = 0.0;
        let mut rendered = 0usize;
        #[cfg(test)]
        self.rendered_indices.clear();
        let count = self.blocks.len();
        if self.heights.len() < count {
            self.heights.resize(count, 0.0);
        }
        for index in 0..count {
            let cached = self.heights[index];
            let estimate = if cached > 0.0 { cached } else { estimate_height(&self.blocks[index], width) };
            let bottom = y + estimate;
            // `viewport` uses content-relative coordinates; only the paint rect needs
            // the screen-space `origin`.
            if bottom >= visible_top && y <= visible_bottom {
                let rect = egui::Rect::from_min_size(
                    origin + egui::vec2(0.0, y),
                    egui::vec2(width, estimate.max(18.0)),
                );
                let mut child = ui.new_child(
                    egui::UiBuilder::new()
                        .id_salt(("md", index))
                        .max_rect(rect)
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                render_block(&mut child, &self.blocks[index], index, palette, bold_family.as_ref());
                let actual = child.min_rect().height().max(18.0);
                self.heights[index] = actual;
                y += actual;
                rendered += 1;
                #[cfg(test)]
                self.rendered_indices.push(index);
            } else {
                y += estimate;
            }
            y += BLOCK_GAP;
        }
        ui.set_min_height(y);
        self.rendered_len = rendered;
    }

    #[cfg(test)]
    pub fn rendered_blocks(&self) -> usize { self.rendered_len }

    #[cfg(test)]
    pub fn rendered_indices(&self) -> &[usize] { &self.rendered_indices }

    #[cfg(test)]
    pub fn block_count(&self) -> usize { self.blocks.len() }
}

fn resolve_bold_family(ctx: &egui::Context) -> Option<FontFamily> {
    let family = FontFamily::Name(BOLD_FAMILY.into());
    let available = ctx.fonts(|fonts| fonts.families().into_iter().any(|known| known == family));
    available.then_some(family)
}

fn estimate_height(block: &Block, width: f32) -> f32 {
    let width = width.max(1.0);
    match block {
        Block::Paragraph(spans) => {
            let lines = wrapped_lines(spans, BASE_SIZE, width) as f32;
            (lines * BASE_LINE_HEIGHT + 2.0).max(22.0)
        }
        Block::Quote(spans) => {
            let lines = wrapped_lines(spans, BASE_SIZE, (width - 15.0).max(1.0)) as f32;
            (lines * BASE_LINE_HEIGHT + 2.0).max(22.0)
        }
        Block::Heading(level, spans) => {
            let size = heading_size(*level);
            let lines = wrapped_lines(spans, size, width) as f32;
            lines * size * 1.4 + 3.0
        }
        Block::Code(text) => {
            let lines = text.lines().count().max(1) as f32;
            lines * 20.8 + 26.0
        }
        Block::Unsafe(text) => {
            let lines = (text.lines().count().max(1) + 1) as f32;
            lines * 18.0 + 6.0
        }
        Block::List(rows) => {
            let text_width = (width - 21.0).max(1.0);
            rows.iter()
                .map(|row| wrapped_lines(row, BASE_SIZE, text_width) as f32 * BASE_LINE_HEIGHT + 1.5)
                .sum::<f32>()
                .max(22.0)
        }
        Block::Table(rows) => {
            if rows.is_empty() {
                return 22.0;
            }
            let cols = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
            let cell_text_width = (width / cols as f32 - 20.0).max(1.0);
            rows.iter()
                .map(|row| {
                    let lines = row
                        .iter()
                        .map(|cell| wrapped_lines(cell, TABLE_SIZE, cell_text_width))
                        .max()
                        .unwrap_or(1) as f32;
                    lines * TABLE_SIZE * 1.7 + 12.0
                })
                .sum::<f32>()
                .max(22.0)
        }
        Block::Rule => 25.0,
    }
}

fn heading_size(level: u32) -> f32 {
    match level {
        1 => BASE_SIZE * 1.3,
        2 => BASE_SIZE * 1.15,
        3 => BASE_SIZE * 1.05,
        _ => BASE_SIZE,
    }
}

fn wrapped_lines(spans: &[Span], size: f32, width: f32) -> usize {
    let width = width.max(1.0);
    let mut lines = 1usize;
    let mut used = 0.0f32;
    let mut has_text = false;
    for span in spans {
        let extra = if span.strong { 1.04 } else { 1.0 };
        for ch in span.text.chars() {
            has_text = true;
            if ch == '\n' {
                lines += 1;
                used = 0.0;
                continue;
            }
            let advance = char_width(ch, size, span.code) * extra;
            if used > 0.0 && used + advance > width {
                lines += 1;
                used = 0.0;
            }
            used += advance;
        }
    }
    if has_text { lines } else { 1 }
}

fn char_width(ch: char, size: f32, code: bool) -> f32 {
    if code {
        return size * 0.9 * 0.6;
    }
    let cp = ch as u32;
    let wide = matches!(
        cp,
        0x1100..=0x115F
            | 0x2010..=0x2027
            | 0x2030..=0x205E
            | 0x2E80..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE30..=0xFE4F
            | 0xFF00..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x1F300..=0x1FAFF
            | 0x20000..=0x3FFFD
    );
    if wide {
        size
    } else if ch.is_ascii_whitespace() {
        size * 0.28
    } else if ch.is_ascii() {
        size * 0.56
    } else {
        size * 0.62
    }
}

fn incremental_safe(source:&str)->bool {
    if source.contains('[') || source.contains('<') { return false; }
    source.lines().all(|line| {
        let line=line.trim_start();
        if line.starts_with("```") || line.starts_with("~~~") || line.starts_with('>') || line.starts_with('|') { return false; }
        let bytes=line.as_bytes();
        let unordered=bytes.first().is_some_and(|byte|matches!(*byte,b'-'|b'*'|b'+'))
            && bytes.get(1).is_some_and(|byte|byte.is_ascii_whitespace());
        let digits=bytes.iter().take_while(|byte|byte.is_ascii_digit()).count();
        let ordered=digits>0
            && bytes.get(digits).is_some_and(|byte|*byte==b'.'||*byte==b')')
            && bytes.get(digits+1).is_some_and(|byte|byte.is_ascii_whitespace());
        !unordered&&!ordered
    })
}

fn complete_boundary(source:&str)->usize {
    let mut offset=0;
    let mut boundary=0;
    for line in source.split_inclusive(char::from(10)) {
        offset+=line.len();
        if line.trim_end_matches(|c|c as u32==13||c as u32==10).trim().is_empty() { boundary=offset; }
    }
    boundary
}

fn options() -> Options {
    Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS | Options::ENABLE_FOOTNOTES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_DEFINITION_LIST
}

fn heading_num(level: HeadingLevel) -> u32 {
    match level { HeadingLevel::H1 => 1, HeadingLevel::H2 => 2, HeadingLevel::H3 => 3, HeadingLevel::H4 => 4, HeadingLevel::H5 => 5, HeadingLevel::H6 => 6 }
}

fn parse(source: &str) -> Vec<Block> {
    let (preprocessed, sentinel) = preprocess_emphasis(source);
    let mut blocks = Vec::new();
    let mut spans = Vec::new();
    let mut heading = None;
    let mut quote = false;
    let mut code: Option<String> = None;
    let mut strong: u32 = 0;
    let mut emphasis: u32 = 0;
    let mut strike: u32 = 0;
    let mut link: Option<String> = None;
    let mut list: Vec<Vec<Span>> = Vec::new();
    let mut table: Vec<Vec<Vec<Span>>> = Vec::new();
    let mut cell = false;
    let mut image = false;
    for event in Parser::new_ext(preprocessed.as_ref(), options()) {
        match event {
            Event::Start(Tag::Heading { level, .. }) => { flush(&mut blocks, &mut spans); heading = Some(heading_num(level)); }
            Event::End(TagEnd::Heading(_)) => { blocks.push(Block::Heading(heading.take().unwrap_or(2), take(&mut spans))); }
            Event::Start(Tag::BlockQuote(_)) => { flush(&mut blocks, &mut spans); quote = true; }
            Event::End(TagEnd::BlockQuote(_)) => { quote = false; }
            Event::Start(Tag::CodeBlock(_)) => { flush(&mut blocks, &mut spans); code = Some(String::new()); }
            Event::End(TagEnd::CodeBlock) => { blocks.push(Block::Code(code.take().unwrap_or_default())); }
            Event::Start(Tag::List(_)) => { flush(&mut blocks, &mut spans); list.clear(); }
            Event::Start(Tag::Item) => list.push(Vec::new()),
            Event::End(TagEnd::Item) => if !spans.is_empty() { if let Some(row) = list.last_mut() { row.append(&mut spans); } },
            Event::End(TagEnd::List(_)) => { flush(&mut blocks, &mut spans); blocks.push(Block::List(std::mem::take(&mut list))); }
            Event::Start(Tag::Table(_)) => { flush(&mut blocks, &mut spans); table.clear(); }
            Event::Start(Tag::TableHead | Tag::TableRow) => table.push(Vec::new()),
            Event::Start(Tag::TableCell) => { cell = true; if let Some(row) = table.last_mut() { row.push(Vec::new()); } }
            Event::End(TagEnd::TableCell) => { cell = false; }
            Event::End(TagEnd::TableHead | TagEnd::TableRow) => {},
            Event::End(TagEnd::Table) => { flush(&mut blocks, &mut spans); blocks.push(Block::Table(std::mem::take(&mut table))); }
            Event::Rule => { flush(&mut blocks, &mut spans); blocks.push(Block::Rule); }
            Event::Start(Tag::Strong) => strong += 1,
            Event::End(TagEnd::Strong) => strong = strong.saturating_sub(1),
            Event::Start(Tag::Emphasis) => emphasis += 1,
            Event::End(TagEnd::Emphasis) => emphasis = emphasis.saturating_sub(1),
            Event::Start(Tag::Strikethrough) => strike += 1,
            Event::End(TagEnd::Strikethrough) => strike = strike.saturating_sub(1),
            Event::Start(Tag::Link { dest_url, .. }) => link = Some(dest_url.to_string()),
            Event::End(TagEnd::Link) => link = None,
            Event::Start(Tag::Image { .. }) => {
                flush(&mut blocks, &mut spans);
                blocks.push(Block::Unsafe("图片已屏蔽".into()));
                image = true;
            }
            Event::End(TagEnd::Image) => image = false,
            Event::Html(value) | Event::InlineHtml(value) => {
                flush(&mut blocks, &mut spans);
                blocks.push(Block::Unsafe(value.to_string()));
            }
            Event::Start(Tag::HtmlBlock) => { flush(&mut blocks, &mut spans); }
            Event::Text(_) | Event::Code(_) if image => {},
            Event::Text(value) => {
                let is_strike = strike > 0;
                let value = strip_sentinel(value.as_ref(), sentinel);
                if let Some(code) = &mut code { code.push_str(&value); }
                else {
                    push_routed(
                        &mut spans, &mut list, &mut table, cell, &value,
                        strong > 0, emphasis > 0, false, is_strike, link.clone(),
                    );
                }
            }
            Event::Code(value) => {
                let is_strike = strike > 0;
                let value = strip_sentinel(value.as_ref(), sentinel);
                if let Some(code) = &mut code { code.push_str(&value); }
                else {
                    push_routed(
                        &mut spans, &mut list, &mut table, cell, &value,
                        strong > 0, emphasis > 0, true, is_strike, link.clone(),
                    );
                }
            }
            Event::TaskListMarker(checked) => {
                let marker = if checked { "[x] " } else { "[ ] " };
                if let Some(row) = list.last_mut() { push_span(row, marker, false, false, false, false, None); }
            }
            Event::SoftBreak | Event::HardBreak => {
                if let Some(code) = &mut code {
                    code.push('\n');
                } else {
                    push_routed(
                        &mut spans, &mut list, &mut table, cell, "\n",
                        false, false, false, false, None,
                    );
                }
            }
            Event::End(TagEnd::Paragraph) if code.is_none() && list.is_empty() && !cell => {
                if quote {
                    if spans.iter().any(|span| !span.text.trim().is_empty()) { blocks.push(Block::Quote(take(&mut spans))); }
                    else { spans.clear(); }
                } else { flush(&mut blocks, &mut spans); }
            }
            _ => {},
        }
    }
    flush(&mut blocks, &mut spans);
    blocks
}

fn strip_sentinel(value: &str, sentinel: Option<char>) -> Cow<'_, str> {
    match sentinel {
        Some(ch) if value.contains(ch) => Cow::Owned(value.chars().filter(|&c| c != ch).collect()),
        _ => Cow::Borrowed(value),
    }
}

#[allow(clippy::too_many_arguments)]
fn push_routed(
    spans: &mut Vec<Span>,
    list: &mut [Vec<Span>],
    table: &mut [Vec<Vec<Span>>],
    cell: bool,
    text: &str,
    strong: bool,
    emphasis: bool,
    code: bool,
    strike: bool,
    link: Option<String>,
) {
    if cell {
        if let Some(span) = table.last_mut().and_then(|row| row.last_mut()) {
            push_span(span, text, strong, emphasis, code, strike, link);
        }
    } else if let Some(row) = list.last_mut() {
        push_span(row, text, strong, emphasis, code, strike, link);
    } else {
        push_span(spans, text, strong, emphasis, code, strike, link);
    }
}

fn push_span(spans: &mut Vec<Span>, text: &str, strong: bool, emphasis: bool, code: bool, strike: bool, link: Option<String>) {
    if let Some(last) = spans.last_mut().filter(|s| {
        s.strong == strong && s.emphasis == emphasis && s.code == code && s.strike == strike && s.link.as_deref() == link.as_deref()
    }) {
        last.text.push_str(text);
    } else {
        spans.push(Span { text: text.to_owned(), strong, emphasis, code, strike, link });
    }
}
fn take(spans: &mut Vec<Span>) -> Vec<Span> { std::mem::take(spans) }
fn flush(blocks: &mut Vec<Block>, spans: &mut Vec<Span>) { if spans.iter().any(|s| !s.text.trim().is_empty()) { blocks.push(Block::Paragraph(take(spans))); } else { spans.clear(); } }

#[derive(Clone, Copy)]
struct StarRun {
    start: usize,
    end: usize,
    len: usize,
    left_flanking: bool,
    right_flanking: bool,
    fix_open: bool,
    fix_close: bool,
}

/// CommonMark's flanking rules reject `**` when it touches CJK punctuation on the
/// wrong side, e.g. `一道**“冰糖雪梨”**。` or `**“冰糖雪梨”**很甜`. We find paired
/// `*` delimiter runs that fail only because of that punctuation boundary and add
/// an invisible whitespace sentinel on the offending side so pulldown-cmark sees
/// a valid emphasis delimiter. Sentinels are stripped from every emitted event.
fn preprocess_emphasis(source: &str) -> (Cow<'_, str>, Option<char>) {
    if !source.as_bytes().contains(&b'*') {
        return (Cow::Borrowed(source), None);
    }
    let sentinel = ['\u{200A}', '\u{2009}', '\u{2002}', '\u{3000}']
        .into_iter()
        .find(|&candidate| !source.contains(candidate));
    let Some(sentinel) = sentinel else {
        return (Cow::Borrowed(source), None);
    };
    let runs = scan_star_runs(source);
    if runs.len() < 2 {
        return (Cow::Borrowed(source), None);
    }
    let mut stack: Vec<usize> = Vec::new();
    let mut insertions: Vec<usize> = Vec::new();
    for (index, run) in runs.iter().enumerate() {
        let can_open = run.left_flanking || run.fix_open;
        let can_close = run.right_flanking || run.fix_close;
        let matched = if can_close {
            stack.iter().rposition(|&open| runs[open].len == run.len)
        } else {
            None
        };
        if let Some(position) = matched {
            let open_index = stack[position];
            stack.truncate(position);
            let open = runs[open_index];
            if open.fix_open && !open.left_flanking {
                insertions.push(open.start);
            }
            if run.fix_close && !run.right_flanking {
                insertions.push(run.end);
            }
        } else if can_open {
            stack.push(index);
        }
    }
    if insertions.is_empty() {
        return (Cow::Borrowed(source), None);
    }
    insertions.sort_unstable();
    let mut output = String::with_capacity(source.len() + insertions.len() * sentinel.len_utf8());
    let mut last = 0;
    for position in insertions {
        output.push_str(&source[last..position]);
        output.push(sentinel);
        last = position;
    }
    output.push_str(&source[last..]);
    (Cow::Owned(output), Some(sentinel))
}

fn scan_star_runs(source: &str) -> Vec<StarRun> {
    let bytes = source.as_bytes();
    let mut runs = Vec::new();
    let mut i = 0usize;
    let mut at_line_start = true;
    let mut fence: Option<(u8, usize)> = None;
    let mut in_indented = false;
    let mut prev_blank = true;
    while i < source.len() {
        if at_line_start {
            let line_end = source[i..].find('\n').map_or(source.len(), |offset| i + offset);
            let line = &source[i..line_end];
            if let Some((fence_char, fence_len)) = fence {
                if closes_fence(line, fence_char, fence_len) {
                    fence = None;
                }
                i = if line_end < source.len() { line_end + 1 } else { line_end };
                prev_blank = false;
                in_indented = false;
                continue;
            }
            if line.trim().is_empty() {
                i = if line_end < source.len() { line_end + 1 } else { line_end };
                prev_blank = true;
                in_indented = false;
                continue;
            }
            if let Some((fence_char, fence_len)) = opens_fence(line) {
                fence = Some((fence_char, fence_len));
                i = if line_end < source.len() { line_end + 1 } else { line_end };
                prev_blank = false;
                in_indented = false;
                continue;
            }
            if (line.starts_with("    ") || line.starts_with('\t')) && (prev_blank || in_indented) {
                in_indented = true;
                i = if line_end < source.len() { line_end + 1 } else { line_end };
                prev_blank = false;
                continue;
            }
            in_indented = false;
            prev_blank = false;
            at_line_start = false;
        }
        let rest = &source[i..];
        let Some(ch) = rest.chars().next() else { break; };
        match ch {
            '\\' => {
                let mut skip = 1;
                if let Some(next) = rest[1..].chars().next() {
                    if next.is_ascii_punctuation() {
                        skip += next.len_utf8();
                    }
                }
                i += skip;
            }
            '`' => {
                let count = rest.bytes().take_while(|&byte| byte == b'`').count();
                let after_open = i + count;
                if let Some(end) = closing_backticks(source, after_open, count) {
                    i = end;
                } else {
                    i = after_open;
                }
            }
            '*' => {
                let len = rest.bytes().take_while(|&byte| byte == b'*').count();
                let start = i;
                let end = start + len;
                let prev = source[..start].chars().next_back();
                let next = source[end..].chars().next();
                let prev_ws = prev.is_none_or(char::is_whitespace);
                let next_ws = next.is_none_or(char::is_whitespace);
                let prev_punct = prev.is_some_and(is_markdown_punctuation);
                let next_punct = next.is_some_and(is_markdown_punctuation);
                let left_flanking = !next_ws && (!next_punct || prev_ws || prev_punct);
                let right_flanking = !prev_ws && (!prev_punct || next_ws || next_punct);
                runs.push(StarRun {
                    start,
                    end,
                    len,
                    left_flanking,
                    right_flanking,
                    fix_open: !left_flanking && !next_ws && next_punct,
                    fix_close: !right_flanking && !prev_ws && prev_punct,
                });
                i = end;
            }
            ']' if bytes.get(i + 1) == Some(&b'(') => {
                if let Some(end) = skip_link_destination(source, i + 2) {
                    i = end;
                } else {
                    i += 1;
                }
            }
            '<' => {
                if let Some(end) = skip_angle_content(source, i) {
                    i = end;
                } else {
                    i += 1;
                }
            }
            '\n' => {
                i += 1;
                at_line_start = true;
            }
            '\r' => {
                i += 1;
            }
            _ => {
                i += ch.len_utf8();
            }
        }
    }
    runs
}

fn opens_fence(line: &str) -> Option<(u8, usize)> {
    let text = strip_quote_prefix(line);
    let bytes = text.as_bytes();
    let &first = bytes.first()?;
    if first != b'`' && first != b'~' {
        return None;
    }
    let len = bytes.iter().take_while(|&&byte| byte == first).count();
    if len < 3 {
        return None;
    }
    if first == b'`' && text[len..].contains('`') {
        return None;
    }
    Some((first, len))
}

fn closes_fence(line: &str, fence_char: u8, fence_len: usize) -> bool {
    let text = strip_quote_prefix(line);
    let run = text
        .bytes()
        .take_while(|&byte| byte == fence_char)
        .count();
    run >= fence_len && text[run..].trim().is_empty()
}

fn strip_quote_prefix(line: &str) -> &str {
    let mut text = line.trim_start();
    while let Some(rest) = text.strip_prefix('>') {
        text = rest.trim_start();
    }
    text
}

fn closing_backticks(source: &str, from: usize, count: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    let mut i = from;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let run = bytes[i..].iter().take_while(|&&byte| byte == b'`').count();
            if run == count {
                return Some(i + run);
            }
            i += run;
        } else {
            i += 1;
        }
    }
    None
}

fn skip_link_destination(source: &str, from: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    let mut i = from;
    let mut depth = 0usize;
    let mut angle = false;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => {
                i += 2;
                continue;
            }
            b'<' if i == from => angle = true,
            b'>' if angle => angle = false,
            b'(' if !angle => depth += 1,
            b')' if !angle => {
                if depth == 0 {
                    return Some(i + 1);
                }
                depth -= 1;
            }
            b'\n' | b'\r' if !angle => return None,
            _ => {}
        }
        i += 1;
    }
    None
}

fn skip_angle_content(source: &str, start: usize) -> Option<usize> {
    let rest = &source[start + 1..];
    let end = rest.find('>')?;
    if end > 512 {
        return None;
    }
    let inner = &rest[..end];
    if inner.is_empty() || inner.contains('\n') || inner.contains('\r') {
        return None;
    }
    let first = inner.chars().next()?;
    let autolink = inner.contains("://") || (inner.contains('@') && !inner.contains(' '));
    if first.is_ascii_alphabetic() || matches!(first, '/' | '!' | '?') || autolink {
        Some(start + 1 + end + 1)
    } else {
        None
    }
}

fn is_markdown_punctuation(ch: char) -> bool {
    if ch.is_ascii() {
        return ch.is_ascii_punctuation();
    }
    matches!(
        ch as u32,
        0x00A1
            | 0x00A7
            | 0x00AB
            | 0x00B6
            | 0x00B7
            | 0x00BB
            | 0x00BF
            | 0x2010..=0x2027
            | 0x2030..=0x205E
            | 0x2E00..=0x2E7F
            | 0x3001..=0x303F
            | 0xFE10..=0xFE1F
            | 0xFE30..=0xFE6F
            | 0xFF01..=0xFF0F
            | 0xFF1A..=0xFF20
            | 0xFF3B..=0xFF40
            | 0xFF5B..=0xFF65
            | 0xFFE0..=0xFFE6
    )
}

fn render_spans(
    ui: &mut egui::Ui,
    spans: &[Span],
    size: f32,
    line_height: f32,
    quote: bool,
    bold_family: Option<&FontFamily>,
    force_bold: bool,
) {
    let palette = design::current_palette(ui);
    let mut job = LayoutJob::default();
    for span in spans {
        if span.text.is_empty() { continue; }
        let color = if span.strike {
            palette.text_tertiary
        } else if span.code || span.link.is_some() {
            palette.accent
        } else if quote && !span.strong {
            palette.text_secondary
        } else {
            palette.text
        };
        let font_id = if span.code {
            FontId::monospace(size * 0.9)
        } else if (span.strong || force_bold) && bold_family.is_some() {
            FontId::new(size, bold_family.cloned().unwrap_or(FontFamily::Proportional))
        } else {
            FontId::proportional(size)
        };
        let mut format = TextFormat {
            font_id,
            line_height: Some(line_height),
            color,
            ..Default::default()
        };
        format.italics = span.emphasis;
        if span.code {
            format.background = palette.elevated;
            format.background_margin = Margin { left: 5, right: 5, top: 1, bottom: 1 };
            format.background_corner_radius = CornerRadius::same(3);
        }
        if span.link.is_some() {
            format.underline = Stroke::new(1.0, palette.accent);
        }
        if span.strike {
            format.strikethrough = Stroke::new(1.0, palette.text_tertiary);
        }
        job.append(&span.text, 0.0, format);
    }
    if job.is_empty() { return; }
    job.wrap.max_width = ui.available_width().max(1.0);
    ui.add(egui::Label::new(job).wrap().selectable(true));
}

fn render_block(
    ui: &mut egui::Ui,
    block: &Block,
    index: usize,
    palette: design::Palette,
    bold_family: Option<&FontFamily>,
) {
    match block {
        Block::Paragraph(spans) => render_spans(ui, spans, BASE_SIZE, BASE_LINE_HEIGHT, false, bold_family, false),
        Block::Heading(level, spans) => {
            let size = heading_size(*level);
            ui.add_space(2.0);
            render_spans(ui, spans, size, size * 1.4, false, bold_family, true);
            ui.add_space(1.0);
        }
        Block::Code(text) => {
            egui::Frame::new()
                .fill(palette.elevated)
                .stroke(Stroke::new(1.0, palette.border))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(12))
                .show(ui, |ui| {
                    egui::ScrollArea::horizontal()
                        .id_salt(("md-code", index))
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(text)
                                        .monospace()
                                        .size(BASE_SIZE * 0.85)
                                        .color(palette.text)
                                        .line_height(Some(20.8)),
                                )
                                .wrap_mode(egui::TextWrapMode::Extend)
                                .selectable(true),
                            );
                        });
                });
        }
        Block::Quote(spans) => {
            let response = egui::Frame::new()
                .inner_margin(Margin { left: 15, right: 0, top: 0, bottom: 0 })
                .show(ui, |ui| {
                    render_spans(ui, spans, BASE_SIZE, BASE_LINE_HEIGHT, true, bold_family, false);
                })
                .response;
            let bar = egui::Rect::from_min_size(response.rect.min, egui::vec2(3.0, response.rect.height()));
            ui.painter().rect_filled(bar, CornerRadius::ZERO, palette.accent);
        }
        Block::List(rows) => {
            for row in rows {
                let response = egui::Frame::new()
                    .inner_margin(Margin { left: 21, right: 0, top: 0, bottom: 0 })
                    .show(ui, |ui| {
                        render_spans(ui, row, BASE_SIZE, BASE_LINE_HEIGHT, false, bold_family, false);
                    })
                    .response;
                ui.painter().circle_filled(
                    egui::pos2(response.rect.left() + 6.0, response.rect.top() + BASE_LINE_HEIGHT * 0.5),
                    2.0,
                    palette.text,
                );
                ui.add_space(1.5);
            }
        }
        Block::Table(rows) => render_table(ui, rows, index, palette, bold_family),
        Block::Rule => {
            ui.add_space(12.0);
            let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), Sense::hover());
            ui.painter().hline(rect.x_range(), rect.center().y, Stroke::new(1.0, palette.border));
            ui.add_space(12.0);
        }
        Block::Unsafe(text) => {
            ui.add(egui::Label::new(RichText::new("HTML 与图片不会加载").size(12.0).color(palette.text_tertiary)).wrap().selectable(false));
            if !text.trim().is_empty() {
                ui.add(
                    egui::Label::new(RichText::new(text.clone()).monospace().size(12.0).color(palette.text_tertiary))
                        .wrap()
                        .selectable(true),
                );
            }
        }
    }
}

fn render_table(
    ui: &mut egui::Ui,
    rows: &[Vec<Vec<Span>>],
    index: usize,
    palette: design::Palette,
    bold_family: Option<&FontFamily>,
) {
    if rows.is_empty() { return; }
    let cols = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
    let width = ui.available_width().max(1.0);
    let col_width = (width / cols as f32).max(1.0);
    let table = egui::Grid::new(("md-table", index))
        .num_columns(cols)
        .spacing(egui::vec2(0.0, 0.0))
        .min_col_width(col_width)
        .max_col_width(col_width)
        .show(ui, |ui| {
            for (row_index, row) in rows.iter().enumerate() {
                let header = row_index == 0;
                let fill = if header || (row_index > 0 && row_index % 2 == 0) {
                    palette.elevated
                } else {
                    Color32::TRANSPARENT
                };
                for col in 0..cols {
                    let response = egui::Frame::new()
                        .fill(fill)
                        .inner_margin(Margin::symmetric(10, 6))
                        .show(ui, |ui| {
                            ui.set_min_width((col_width - 20.0).max(0.0));
                            if let Some(spans) = row.get(col) {
                                render_spans(ui, spans, TABLE_SIZE, TABLE_SIZE * 1.7, false, bold_family, false);
                            }
                        })
                        .response;
                    let rect = response.rect;
                    ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, palette.border));
                    ui.painter().vline(rect.right() - 0.5, rect.y_range(), Stroke::new(1.0, palette.border));
                }
                ui.end_row();
            }
        });
    ui.painter().rect_stroke(table.response.rect, CornerRadius::ZERO, Stroke::new(1.0, palette.border), egui::StrokeKind::Inside);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_common_markdown_and_rejects_embedded_content() {
        let blocks = parse("# 标题\n\n**加粗** *斜体* `代码`\n\n- 项目\n\n| A | B |\n| - | - |\n| 甲 | 乙 |\n\n```rs\n代码\n```\n\n![图](https://example.com/a.png)");
        assert!(matches!(blocks.first(), Some(Block::Heading(1, _))));
        assert!(matches!(blocks.last(), Some(Block::Unsafe(_))));
        assert!(blocks.iter().any(|block| matches!(block, Block::Paragraph(spans) if spans.iter().any(|span| span.code))));
    }
    #[test]
    fn incremental_append_keeps_completed_prefix() {
        let mut view=MarkdownView::default();
        view.update("第一段\n\n");
        view.update("第一段\n\n第二段\n\n");
        assert_eq!(view.block_count(),2);
        assert_eq!(view.source,"第一段\n\n第二段\n\n");
    }

    #[test]
    fn structured_append_reparses_the_complete_markdown_source() {
        let mut view=MarkdownView::default();
        view.update("- 一\n");
        view.update("- 一\n- 二\n");
        assert_eq!(view.block_count(),1);
        assert!(matches!(view.blocks.first(),Some(Block::List(rows)) if rows.len()==2));
    }

    #[test]
    fn parsing_handles_unicode_resize_and_visible_range() {
        let mut view=MarkdownView::default();
        let text="# 中文标题\n\n普通话 English `Rust`\n\n".repeat(400);
        view.update(&text);
        let ctx=egui::Context::default();
        let mut output=ctx.run_ui(egui::RawInput{screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(480.0,260.0))),..Default::default()},|ui| {
            view.show_viewport(ui,ui.clip_rect(),true,&text);
        });
        output.textures_delta.clear();
        assert_eq!(view.block_count(),800);
        assert!(view.rendered_blocks()<view.block_count());
    }

    fn paragraph_spans(block: &Block) -> &[Span] {
        match block {
            Block::Paragraph(spans) => spans,
            other => panic!("expected paragraph, got {}", match other {
                Block::Heading(..) => "heading",
                Block::Code(_) => "code",
                Block::Quote(_) => "quote",
                Block::List(_) => "list",
                Block::Table(_) => "table",
                Block::Rule => "rule",
                Block::Unsafe(_) => "unsafe",
                Block::Paragraph(_) => unreachable!(),
            }),
        }
    }

    #[test]
    fn cjk_punctuation_adjacent_bold_and_emphasis_parse() {
        for (source, expected_strong) in [
            ("**普通**", "普通"),
            ("一道**“冰糖雪梨”**。", "“冰糖雪梨”"),
            ("**“冰糖雪梨”**很甜", "“冰糖雪梨”"),
            ("一道**“冰糖雪梨”**很甜", "“冰糖雪梨”"),
        ] {
            let blocks = parse(source);
            let spans = paragraph_spans(&blocks[0]);
            let strong: String = spans.iter().filter(|span| span.strong).map(|span| span.text.as_str()).collect();
            let all: String = spans.iter().map(|span| span.text.as_str()).collect();
            assert_eq!(strong, expected_strong, "{source}");
            assert_eq!(all, source.replace("**", ""), "{source}");
            assert!(!all.contains('*'), "{source}");
            assert!(!all.contains('\u{200A}'), "{source}");
        }

        let italic = parse("*“斜体”*");
        let spans = paragraph_spans(&italic[0]);
        let italic_text: String = spans.iter().filter(|span| span.emphasis).map(|span| span.text.as_str()).collect();
        assert_eq!(italic_text, "“斜体”");

        let unmatched = parse("a**b");
        let spans = paragraph_spans(&unmatched[0]);
        let unmatched_text: String = spans.iter().map(|span| span.text.as_str()).collect();
        assert_eq!(unmatched_text, "a**b");
        assert!(spans.iter().all(|span| !span.strong));

        let escaped = parse(r"\*\*不是加粗\*\*");
        let spans = paragraph_spans(&escaped[0]);
        let escaped_text: String = spans.iter().map(|span| span.text.as_str()).collect();
        assert_eq!(escaped_text, "**不是加粗**");
        assert!(spans.iter().all(|span| !span.strong));

        let code = parse("`**x**`\n\n```\n**“代码”**\n```");
        assert!(matches!(&code[0], Block::Paragraph(spans) if spans.iter().any(|span| span.code && span.text == "**x**")));
        assert!(matches!(&code[1], Block::Code(text) if text.contains("**“代码”**")));

        let link = parse("[**“链接”**](https://example.com)");
        let spans = paragraph_spans(&link[0]);
        assert!(spans.iter().any(|span| {
            span.strong && span.link.as_deref() == Some("https://example.com") && span.text == "“链接”"
        }));
    }

    #[test]
    fn strong_rendering_without_bold_font_family_does_not_panic() {
        let mut view = MarkdownView::default();
        let text = "**加粗** 和 **“冰糖雪梨”**很甜\n\n# 标题\n\n- 列表 **加粗**\n";
        view.update(text);
        let ctx = egui::Context::default();
        assert!(resolve_bold_family(&ctx).is_none());
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(480.0, 260.0))),
                ..Default::default()
            },
            |ui| {
                view.show_viewport(ui, ui.clip_rect(), true, text);
            },
        );
        output.textures_delta.clear();
        assert!(view.rendered_blocks() > 0);

        let bold_ctx = egui::Context::default();
        let mut definitions = egui::FontDefinitions::default();
        let chain = definitions
            .families
            .get(&FontFamily::Proportional)
            .cloned()
            .unwrap_or_default();
        assert!(!chain.is_empty());
        definitions
            .families
            .insert(FontFamily::Name(BOLD_FAMILY.into()), chain);
        bold_ctx.set_fonts(definitions);
        assert!(resolve_bold_family(&bold_ctx).is_some());
        let mut output = bold_ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(480.0, 260.0))),
                ..Default::default()
            },
            |ui| {
                view.show_viewport(ui, ui.clip_rect(), true, text);
            },
        );
        output.textures_delta.clear();
        assert!(view.rendered_blocks() > 0);
    }

    #[test]
    fn content_height_tracks_measured_blocks_and_final_gap() {
        let mut view = MarkdownView::default();
        let text = "第一段\n\n第二段中文测试\n\n";
        let ctx = egui::Context::default();
        let height = std::rc::Rc::new(std::cell::Cell::new(0.0f32));
        let captured = height.clone();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(480.0, 800.0))),
                ..Default::default()
            },
            |ui| {
                view.show_viewport(ui, ui.clip_rect(), true, text);
                captured.set(ui.min_rect().height());
            },
        );
        output.textures_delta.clear();
        assert_eq!(view.block_count(), 2);
        assert!(view.heights.iter().all(|&height| height > 0.0));
        let expected = view.heights.iter().sum::<f32>() + 2.0 * BLOCK_GAP;
        assert!((height.get() - expected).abs() < 0.01, "{} vs {expected}", height.get());
    }

    #[test]
    fn scrolling_keeps_visible_blocks_rendered() {
        let mut view = MarkdownView::default();
        let text = "这是用来测试滚动裁剪的段落，包含中文和 English 文本。\n\n".repeat(160);
        let ctx = egui::Context::default();
        let input = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(480.0, 260.0))),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input(), |ui| {
            egui::ScrollArea::vertical()
                .id_salt("md-scroll-test")
                .auto_shrink([false, false])
                .show_viewport(ui, |ui, viewport| {
                    view.show_viewport(ui, viewport, true, &text);
                });
        });
        output.textures_delta.clear();
        assert_eq!(view.block_count(), 160);
        assert!(view.rendered_indices().contains(&0));

        let offset = 1800.0;
        let mut output = ctx.run_ui(input(), |ui| {
            egui::ScrollArea::vertical()
                .id_salt("md-scroll-test")
                .auto_shrink([false, false])
                .vertical_scroll_offset(offset)
                .show_viewport(ui, |ui, viewport| {
                    view.show_viewport(ui, viewport, true, &text);
                });
        });
        output.textures_delta.clear();
        let rendered = view.rendered_indices().to_vec();
        assert!(!rendered.is_empty());
        let mut y = 0.0;
        let mut visible_hit = false;
        for index in 0..view.block_count() {
            let height = if view.heights[index] > 0.0 {
                view.heights[index]
            } else {
                estimate_height(&view.blocks[index], view.width)
            };
            if rendered.contains(&index) && y + height >= offset - 60.0 && y <= offset + 320.0 {
                visible_hit = true;
                break;
            }
            y += height + BLOCK_GAP;
        }
        assert!(visible_hit, "scrolled viewport did not render visible blocks: {rendered:?}");
    }

    #[test]
    fn streaming_list_rebuild_keeps_prefix_height_cache() {
        let mut view = MarkdownView::default();
        view.update("前置段落\n\n- 一\n");
        assert_eq!(view.block_count(), 2);
        view.heights[0] = 37.5;
        view.update("前置段落\n\n- 一\n- 二\n");
        assert_eq!(view.block_count(), 2);
        assert_eq!(view.heights[0], 37.5);
        assert!(matches!(view.blocks.last(), Some(Block::List(rows)) if rows.len() == 2));
        assert_eq!(view.heights[1], 0.0);
    }

    #[test]
    fn breaks_stay_inside_list_rows() {
        let blocks = parse("- 第一行\n  第二行\n");
        assert_eq!(blocks.len(), 1);
        let Block::List(rows) = &blocks[0] else { panic!("expected list"); };
        assert_eq!(rows.len(), 1);
        let text: String = rows[0].iter().map(|span| span.text.as_str()).collect();
        assert_eq!(text, "第一行\n第二行");
    }
}
