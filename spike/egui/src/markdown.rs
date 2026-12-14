use eframe::egui::{self, Ui};
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use url::Url;

pub const DEMO: &str = r#"# 会议纪要 · MiMo ASR

**实时转写** 与 *English*、`Rust`、~~旧稿~~混排。核对原始录音[^1]。

> 本次评审聚焦中文标点、长句断行和术语一致性。

- [x] 校对人名
- [ ] 整理行动项

| 模块 | 复核记录 |
| --- | --- |
| 听写 | 模型输出了一段比较长的中文文本，请核对每行末尾的标点与下一行的衔接是否自然。 |
| 摘要 | Meeting notes and action items |

```rust
fn main() {
    println!("你好，世界！");
}
```

[MiMo 控制台](https://platform.xiaomimimo.com/) · [DeepSeek 控制台](https://platform.deepseek.com/)

[^1]: 仅使用本地样例文本。
"#;

fn allowed(raw: &str) -> Option<String> {
    if raw.len() > 2048
        || raw.contains(['\\', '\0'])
        || raw.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    let (scheme, rest) = raw.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    if !scheme.eq_ignore_ascii_case("https")
        || authority.is_empty()
        || authority.contains(['@', '%'])
    {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || !matches!(
            url.host_str()?,
            "platform.xiaomimimo.com" | "platform.deepseek.com"
        )
    {
        return None;
    }
    Some(url.into())
}

pub fn guard_links(ctx: &egui::Context) {
    ctx.output_mut(|out| {
        out.commands.retain_mut(|command| {
            if let egui::OutputCommand::OpenUrl(open) = command {
                let Some(safe) = allowed(&open.url) else {
                    return false;
                };
                open.url = safe;
            }
            true
        })
    });
}

enum Part {
    Markdown(String),
    Plain(String),
    Table(Vec<Vec<String>>),
}

fn options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_DEFINITION_LIST
}

fn parse(text: &str) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut rows = Vec::new();
    let mut offset = 0;
    let mut table = false;
    for (event, span) in Parser::new_ext(text, options()).into_offset_iter() {
        match event {
            // Never feed an image or HTML node to the viewer, including reference images.
            Event::Start(Tag::Image { .. } | Tag::HtmlBlock)
            | Event::Html(_)
            | Event::InlineHtml(_) => return vec![Part::Plain(text.to_owned())],
            Event::Start(Tag::Link { dest_url, .. }) if allowed(&dest_url).is_none() => {
                return vec![Part::Plain(text.to_owned())];
            }
            Event::Start(Tag::Table(_)) => {
                if offset < span.start {
                    parts.push(Part::Markdown(text[offset..span.start].to_owned()));
                }
                table = true;
            }
            Event::Start(Tag::TableHead | Tag::TableRow) if table => rows.push(Vec::new()),
            Event::Start(Tag::TableCell) if table => rows.last_mut().unwrap().push(String::new()),
            Event::Text(value) | Event::Code(value) if table => rows
                .last_mut()
                .unwrap()
                .last_mut()
                .unwrap()
                .push_str(&value),
            Event::End(TagEnd::Table) => {
                parts.push(Part::Table(std::mem::take(&mut rows)));
                offset = span.end;
                table = false;
            }
            _ => {}
        }
    }
    if offset < text.len() {
        parts.push(Part::Markdown(text[offset..].to_owned()));
    }
    parts
}

#[derive(Default)]
pub struct Preview {
    parts: Vec<Part>,
    pub cache: CommonMarkCache,
}

impl Preview {
    pub fn update(&mut self, text: &str) {
        self.parts = parse(text);
    }

    pub fn show(&mut self, ui: &mut Ui) {
        show_parts(ui, &self.parts, &mut self.cache);
    }
}
fn show_parts(ui: &mut Ui, parts: &[Part], cache: &mut CommonMarkCache) {
    for (index, part) in parts.iter().enumerate() {
        ui.push_id(index, |ui| match part {
            Part::Markdown(text) => {
                CommonMarkViewer::new().show(ui, cache, text);
            }
            Part::Plain(text) => {
                ui.weak("含图片、HTML 或未授权链接，已切换为纯文本");
                ui.add(egui::Label::new(text).wrap());
            }
            Part::Table(rows) => {
                for (i, row) in rows.iter().enumerate() {
                    if row.is_empty() {
                        continue;
                    }
                    ui.columns(row.len(), |cols| {
                        for (col, cell) in cols.iter_mut().zip(row) {
                            let text = egui::RichText::new(cell);
                            col.add(
                                egui::Label::new(if i == 0 { text.strong() } else { text }).wrap(),
                            );
                        }
                    });
                    ui.separator();
                }
            }
        });
    }
}

struct Block {
    parts: Vec<Part>,
    bottom: f32,
}

#[derive(Default)]
pub struct Transcript {
    blocks: Vec<Block>,
    layout_key: Option<(f32, f32)>,
}

impl Transcript {
    pub fn len(&self) -> usize {
        self.blocks.len()
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        chunk: Option<String>,
        cache: &mut CommonMarkCache,
    ) -> usize {
        if let Some(text) = chunk {
            self.blocks.push(Block {
                parts: parse(&text),
                bottom: f32::INFINITY,
            });
        }
        egui::ScrollArea::vertical()
            .id_salt("transcript")
            .stick_to_bottom(true)
            .show_viewport(ui, |ui, viewport| {
                let key = (ui.available_width(), ui.ctx().pixels_per_point());
                let resized = self.layout_key != Some(key);
                self.layout_key = Some(key);
                let origin = ui.min_rect().min;
                let first = if resized {
                    0
                } else {
                    self.blocks.partition_point(|b| b.bottom < viewport.top())
                };
                let mut y = if first == 0 {
                    0.0
                } else {
                    self.blocks[first - 1].bottom
                };
                let mut rendered = 0;
                for (i, block) in self.blocks.iter_mut().enumerate().skip(first) {
                    // Measure new blocks even when scrolled up. Skip all other offscreen blocks.
                    if !resized && y > viewport.bottom() && block.bottom.is_finite() {
                        y = block.bottom;
                        continue;
                    }
                    let rect = egui::Rect::from_min_size(
                        origin + egui::vec2(0.0, y),
                        egui::vec2(key.0, f32::INFINITY),
                    );
                    let mut child = ui.new_child(
                        egui::UiBuilder::new()
                            .id_salt(i)
                            .max_rect(rect)
                            .layout(egui::Layout::top_down(egui::Align::Min)),
                    );
                    show_parts(&mut child, &block.parts, cache);
                    y += child.min_size().y + 12.0;
                    block.bottom = y;
                    rendered += 1;
                }
                ui.set_min_height(y);
                rendered
            })
            .inner
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn links_follow_project_policy() {
        assert_eq!(
            allowed("https://PLATFORM.deepseek.com:443/test").as_deref(),
            Some("https://platform.deepseek.com/test")
        );
        assert!(allowed("https://platform.xiaomimimo.com/").is_some());
        for raw in [
            "http://platform.deepseek.com/",
            "javascript:alert(1)",
            "file:///C:/data",
            "https://x@platform.deepseek.com",
            "https://platform.deepseek.com:444/",
            "https://platform.deepseek.com.evil.test/",
            " https://platform.deepseek.com/",
            "//platform.deepseek.com/",
        ] {
            assert!(allowed(raw).is_none());
        }
    }

    #[test]
    fn active_content_falls_back_to_plain_text() {
        for raw in [
            "<img src='https://example.org'>",
            "![图][a]\n\n[a]: file:///C:/data",
            "[链接](data:text/plain,x)",
            "内联 <b>HTML</b>",
        ] {
            assert!(matches!(parse(raw).as_slice(), [Part::Plain(_)]));
        }
        assert!(matches!(parse("`<img>`").as_slice(), [Part::Markdown(_)]));
    }

    #[test]
    fn demo_keeps_table_and_footnote() {
        let parts = parse(DEMO);
        assert!(
            matches!(parts.as_slice(), [Part::Markdown(_), Part::Table(rows), Part::Markdown(text)] if rows.len() == 3 && rows[1][1].chars().count() > 30 && text.contains("[^1]:"))
        );
    }
}
