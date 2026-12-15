use eframe::egui::{self, Color32, RichText};
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};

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
struct Span { text: String, strong: bool, emphasis: bool, code: bool, link: Option<String> }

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
        if !formatted {
            ui.add(egui::Label::new(source).wrap().selectable(true));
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
                let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("md", index)).max_rect(rect).layout(egui::Layout::top_down(egui::Align::Min)));
                render_block(&mut child, &self.blocks[index]);
                let actual=child.min_rect().height().max(18.0);
                if (actual-estimate).abs()>1.0 { self.heights[index]=actual; }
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
        Block::Paragraph(s) | Block::Quote(s) => (span_len(s), 1.0, 4.0),
        Block::Heading(level, s) => (span_len(s), 1.0, if *level < 3 { 38.0 } else { 30.0 }),
        Block::Code(s) => (0, s.lines().count().max(1) as f32, 16.0),
        Block::Unsafe(s) => (s.chars().count(), s.lines().count().max(1) as f32, 16.0),
        Block::List(rows) => (rows.iter().map(|r| span_len(r)).sum(), rows.len().max(1) as f32, 4.0),
        Block::Table(rows) => (rows.iter().flatten().map(|c| span_len(c)).sum(), rows.len().max(1) as f32, 10.0),
        Block::Rule => (0, 1.0, 8.0),
    };
    let chars_per_line = (width / 8.0).max(12.0);
    let wrapped = (chars as f32 / chars_per_line).ceil().max(1.0);
    (wrapped.max(lines) * 22.0 + extra).max(22.0)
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
                if let Some(code) = &mut code { code.push_str(&value); }
                else if cell { if let Some(span) = table.last_mut().and_then(|r| r.last_mut()) { push_span(span, value.as_ref(), strong > 0, emphasis > 0, false, link.clone()); } }
                else if !list.is_empty() { if let Some(row) = list.last_mut() { push_span(row, value.as_ref(), strong > 0, emphasis > 0, false, link.clone()); } }
                else { push_span(&mut spans, value.as_ref(), strong > 0, emphasis > 0, false, link.clone()); }
            }
            Event::Code(value) => {
                if let Some(code) = &mut code { code.push_str(&value); }
                else if cell { if let Some(span) = table.last_mut().and_then(|r| r.last_mut()) { push_span(span, value.as_ref(), strong > 0, emphasis > 0, true, link.clone()); } }
                else if !list.is_empty() { if let Some(row) = list.last_mut() { push_span(row, value.as_ref(), strong > 0, emphasis > 0, true, link.clone()); } }
                else { push_span(&mut spans, value.as_ref(), strong > 0, emphasis > 0, true, link.clone()); }
            }
            Event::TaskListMarker(checked) => {
                if let Some(row) = list.last_mut() { push_span(row, if checked { "☑ " } else { "☐ " }, false, false, false, None); }
            }
            Event::SoftBreak | Event::HardBreak => {
                if let Some(code) = &mut code { code.push('\n'); } else { push_span(&mut spans, "\n", false, false, false, None); }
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

fn push_span(spans: &mut Vec<Span>, text: &str, strong: bool, emphasis: bool, code: bool, link: Option<String>) {
    if let Some(last) = spans.last_mut().filter(|s| s.strong == strong && s.emphasis == emphasis && s.code == code && s.link.as_deref() == link.as_deref()) { last.text.push_str(text); }
    else { spans.push(Span { text: text.to_owned(), strong, emphasis, code, link }); }
}
fn take(spans: &mut Vec<Span>) -> Vec<Span> { std::mem::take(spans) }
fn flush(blocks: &mut Vec<Block>, spans: &mut Vec<Span>) { if spans.iter().any(|s| !s.text.trim().is_empty()) { blocks.push(Block::Paragraph(take(spans))); } else { spans.clear(); } }

fn render_spans(ui: &mut egui::Ui, spans: &[Span], size: Option<f32>, quote: bool) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for span in spans {
            let mut text = RichText::new(span.text.clone());
            if span.strong { text=text.strong(); }
            if span.emphasis { text=text.italics(); }
            if span.code { text=text.monospace(); }
            if let Some(size) = size { text = text.size(size); }
            if span.link.is_some() { text = text.underline().color(Color32::from_rgb(99, 157, 235)); }
            if quote { text = text.color(ui.visuals().weak_text_color()); }
            ui.add(egui::Label::new(text).wrap().selectable(true));
        }
    });
}

fn render_block(ui: &mut egui::Ui, block: &Block) {
    match block {
        Block::Paragraph(spans) => { render_spans(ui, spans, None, false); }
        Block::Heading(level, spans) => {
            let size = match level { 1 => 24.0, 2 => 20.0, 3 => 17.0, _ => 15.0 };
            render_spans(ui, spans, Some(size), false);
        }
        Block::Code(text) => { egui::Frame::new().fill(ui.visuals().faint_bg_color).inner_margin(8.0).show(ui, |ui| { egui::ScrollArea::horizontal().max_width(ui.available_width()).show(ui, |ui| { ui.add(egui::Label::new(RichText::new(text).monospace()).wrap_mode(egui::TextWrapMode::Extend).selectable(true)); }); }); }
        Block::Quote(spans) => { render_spans(ui, spans, None, true); }
        Block::List(rows) => for row in rows { ui.horizontal_top(|ui| { ui.label("•"); render_spans(ui, row, None, false); }); },
        Block::Table(rows) => for row in rows.iter() { ui.horizontal_top(|ui| { for cell in row { ui.allocate_ui_with_layout(egui::vec2((ui.available_width()/row.len().max(1) as f32).min(340.0), 20.0), egui::Layout::top_down(egui::Align::Min), |ui| { render_spans(ui, cell, None, false); }); } }); ui.separator(); },
        Block::Rule => { ui.separator(); }
        Block::Unsafe(text) => { ui.weak("HTML 与图片不会加载"); ui.add(egui::Label::new(text).wrap().selectable(true)); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_common_markdown_and_rejects_embedded_content() {
        let blocks = parse("# 标题\n\n**加粗** *斜体* `代码`\n\n- 项目\n\n| A | B |\n| - | - |\n| 甲 | 乙 |\n\n```rs\n代码\n```\n\n![图](https://example.com/a.png)");
        assert!(matches!(blocks.first(), Some(Block::Heading(1, _))));
        assert!(matches!(blocks.last(), Some(Block::Unsafe(_))));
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
