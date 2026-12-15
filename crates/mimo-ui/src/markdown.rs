use crate::design;
use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{self, Color32, CornerRadius, FontId, Margin, RichText, Sense, Stroke};
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};

const BASE_SIZE: f32 = 14.0;
const BASE_LINE_HEIGHT: f32 = 14.0 * 1.75;
const TABLE_SIZE: f32 = 13.0;

#[derive(Default)]
pub struct MarkdownView {
    source: String,
    blocks: Vec<Block>,
    rendered_len: usize,
    committed_len: usize,
    committed_blocks: usize,
    width: f32,
    heights: Vec<f32>,
}

#[derive(Clone)]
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

#[derive(Clone)]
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
        self.heights.resize(self.blocks.len(),0.0);
        self.rendered_len = 0;
    }

    fn rebuild(&mut self, source:&str, safe:bool) {
        self.blocks.clear();
        self.heights.clear();
        if safe {
            self.committed_len=complete_boundary(source);
            self.blocks.extend(parse(&source[..self.committed_len]));
            self.committed_blocks=self.blocks.len();
            self.blocks.extend(parse(&source[self.committed_len..]));
        } else {
            self.blocks=parse(source);
            self.committed_len=0;
            self.committed_blocks=0;
        }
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
        let mut y = 0.0;
        let mut rendered = 0usize;
        let count = self.blocks.len();
        for index in 0..count {
            let estimate = if self.heights[index] > 0.0 { self.heights[index] } else { estimate_height(&self.blocks[index], width) };
            let top = origin.y + y;
            let bottom = top + estimate;
            if bottom >= viewport.top() && top <= viewport.bottom() {
                let rect = egui::Rect::from_min_size(origin + egui::vec2(0.0, y), egui::vec2(width, estimate.max(18.0)));
                let mut child = ui.new_child(
                    egui::UiBuilder::new()
                        .id_salt(("md", index))
                        .max_rect(rect)
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                render_block(&mut child, &self.blocks[index], index, palette);
                let actual = child.min_rect().height().max(18.0);
                if (actual - estimate).abs() > 1.0 { self.heights[index] = actual; }
                rendered += 1;
            }
            y += estimate + 8.0;
        }
        ui.set_min_height(y);
        self.rendered_len = rendered;
    }

    #[cfg(test)]
    pub fn rendered_blocks(&self) -> usize { self.rendered_len }

    #[cfg(test)]
    pub fn block_count(&self) -> usize { self.blocks.len() }
}

fn estimate_height(block: &Block, width: f32) -> f32 {
    let (chars, lines, extra) = match block {
        Block::Paragraph(s) => (span_len(s), 1.0, 2.0),
        Block::Quote(s) => (span_len(s), 1.0, 4.0),
        Block::Heading(level, s) => (span_len(s), 1.0, if *level <= 2 { 34.0 } else { 26.0 }),
        Block::Code(s) => (0, s.lines().count().max(1) as f32, 28.0),
        Block::Unsafe(s) => (s.chars().count(), s.lines().count().max(1) as f32, 20.0),
        Block::List(rows) => (rows.iter().map(|r| span_len(r)).sum(), rows.len().max(1) as f32, 4.0),
        Block::Table(rows) => (rows.iter().flatten().map(|c| span_len(c)).sum(), rows.len().max(1) as f32, 12.0),
        Block::Rule => (0, 1.0, 20.0),
    };
    let chars_per_line = (width / 8.0).max(12.0);
    let wrapped = (chars as f32 / chars_per_line).ceil().max(1.0);
    let line_height = match block {
        Block::Heading(1, _) => 18.2 * 1.4,
        Block::Heading(2, _) => 16.1 * 1.4,
        Block::Heading(3, _) => 14.7 * 1.4,
        Block::Table(_) => TABLE_SIZE * 1.7,
        _ => BASE_LINE_HEIGHT,
    };
    (wrapped.max(lines) * line_height + extra).max(22.0)
}

fn span_len(spans: &[Span]) -> usize { spans.iter().map(|s| s.text.chars().count()).sum() }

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
    for event in Parser::new_ext(source, options()) {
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
                if let Some(code) = &mut code { code.push_str(&value); }
                else if cell { if let Some(span) = table.last_mut().and_then(|r| r.last_mut()) { push_span(span, value.as_ref(), strong > 0, emphasis > 0, false, is_strike, link.clone()); } }
                else if !list.is_empty() { if let Some(row) = list.last_mut() { push_span(row, value.as_ref(), strong > 0, emphasis > 0, false, is_strike, link.clone()); } }
                else { push_span(&mut spans, value.as_ref(), strong > 0, emphasis > 0, false, is_strike, link.clone()); }
            }
            Event::Code(value) => {
                let is_strike = strike > 0;
                if let Some(code) = &mut code { code.push_str(&value); }
                else if cell { if let Some(span) = table.last_mut().and_then(|r| r.last_mut()) { push_span(span, value.as_ref(), strong > 0, emphasis > 0, true, is_strike, link.clone()); } }
                else if !list.is_empty() { if let Some(row) = list.last_mut() { push_span(row, value.as_ref(), strong > 0, emphasis > 0, true, is_strike, link.clone()); } }
                else { push_span(&mut spans, value.as_ref(), strong > 0, emphasis > 0, true, is_strike, link.clone()); }
            }
            Event::TaskListMarker(checked) => {
                let marker = if checked { "[x] " } else { "[ ] " };
                if let Some(row) = list.last_mut() { push_span(row, marker, false, false, false, false, None); }
            }
            Event::SoftBreak | Event::HardBreak => {
                if let Some(code) = &mut code { code.push('\n'); } else { push_span(&mut spans, "\n", false, false, false, false, None); }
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

fn render_spans(ui: &mut egui::Ui, spans: &[Span], size: f32, line_height: f32, quote: bool) {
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

fn render_block(ui: &mut egui::Ui, block: &Block, index: usize, palette: design::Palette) {
    match block {
        Block::Paragraph(spans) => render_spans(ui, spans, BASE_SIZE, BASE_LINE_HEIGHT, false),
        Block::Heading(level, spans) => {
            let size = match level {
                1 => BASE_SIZE * 1.3,
                2 => BASE_SIZE * 1.15,
                3 => BASE_SIZE * 1.05,
                _ => BASE_SIZE,
            };
            ui.add_space(2.0);
            render_spans(ui, spans, size, size * 1.4, false);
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
                    render_spans(ui, spans, BASE_SIZE, BASE_LINE_HEIGHT, true);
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
                        render_spans(ui, row, BASE_SIZE, BASE_LINE_HEIGHT, false);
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
        Block::Table(rows) => render_table(ui, rows, index, palette),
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

fn render_table(ui: &mut egui::Ui, rows: &[Vec<Vec<Span>>], index: usize, palette: design::Palette) {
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
                                render_spans(ui, spans, TABLE_SIZE, TABLE_SIZE * 1.7, false);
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
}
