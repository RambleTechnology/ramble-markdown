//! 编辑区与预览区的渲染
//!
//! 两个函数都返回 `(当前滚动偏移, 最大可滚动距离, 是否用户滚动)`，
//! 供 main 里的滚动随动逻辑使用。

use eframe::egui;
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};

use crate::table;
use crate::toc;

/// 预览区最大阅读宽度（再宽的行会显得难读）
const MAX_CONTENT_WIDTH: f32 = 860.0;

/// 编辑器 TextEdit 的固定 Id（查找跳转需要用它读写光标状态）
pub fn editor_id() -> egui::Id {
    egui::Id::new("ramble_editor")
}

/// 编辑区：返回 (当前偏移, 最大偏移, 是否用户滚动, 内容是否修改, 跳转是否已应用)
pub fn editor_ui(
    ui: &mut egui::Ui,
    source: &mut String,
    forced: Option<f32>,
    last_offset: &mut Option<f32>,
    jump: Option<(usize, usize)>,
    highlight: Option<(usize, usize)>,
) -> (f32, f32, bool, bool, bool, Option<f32>) {
    let id = editor_id();

    // 应用查找跳转：只设置选区并滚动过去，不抢焦点。
    // 否则在查找框里每输入一个字符，焦点都会被抢回编辑器，导致无法继续输入中文。
    let mut jump_applied = false;
    if let Some((from, to)) = jump {
        let mut state = egui::text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
        state.cursor.set_char_range(Some(egui::text_selection::CCursorRange::two(
            egui::text::CCursor::new(from),
            egui::text::CCursor::new(to),
        )));
        state.store(ui.ctx(), id);
        jump_applied = true;
    }

    let mut sa = egui::ScrollArea::vertical()
        .id_salt("editor_scroll")
        .auto_shrink(false);
    if let Some(y) = forced {
        sa = sa.vertical_scroll_offset(y);
    }
    // 自定义排版：把行高放大到字号的 1.5 倍，长文阅读不至于太紧凑
    let font_id = egui::TextStyle::Monospace.resolve(ui.style());
    let line_height = (font_id.size * 1.5).round();
    let mut layouter = move |ui: &egui::Ui, text: &dyn egui::TextBuffer, wrap: f32| {
        let mut job = egui::text::LayoutJob::single_section(
            text.as_str().to_owned(),
            egui::text::TextFormat {
                font_id: font_id.clone(),
                line_height: Some(line_height),
                color: ui.visuals().text_color(),
                ..Default::default()
            },
        );
        job.wrap.max_width = wrap;
        // 保留行尾空白，否则输入空格时视觉反馈很怪
        job.keep_trailing_whitespace = true;
        ui.fonts_mut(|f| f.layout_job(job))
    };
    let mut jump_rect: Option<egui::Rect> = None;
    let out = sa.show(ui, |ui| {
        // 内边距让文字不贴边；同时只依赖 TextEdit 的 changed() 判断修改，
        // 不再每帧克隆整篇文档（大文档下这是最大的一笔无谓内存开销）
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(14, 10))
            .show(ui, |ui| {
                let out = egui::TextEdit::multiline(source)
                    .id(id)
                    .font(egui::TextStyle::Monospace)
                    .layouter(&mut layouter)
                    .desired_width(ui.available_width())
                    .desired_rows(200)
                    .show(ui);
                if let Some((from, to)) = highlight {
                    let start = out
                        .galley
                        .pos_from_cursor(egui::text::CCursor::new(from));
                    let end = out.galley.pos_from_cursor(egui::text::CCursor::new(to));
                    let rect = egui::Rect::from_min_max(start.min, end.max)
                        .translate(out.galley_pos.to_vec2());
                    // 编辑器没有焦点时，egui 不会画选区；这里补一个黄色高亮，
                    // 保证在查找框里输入时也能看到当前匹配。
                    if !out.response.response.has_focus() {
                        let dark = ui.visuals().dark_mode;
                        let fill = if dark {
                            egui::Color32::from_rgba_unmultiplied(255, 200, 60, 70)
                        } else {
                            egui::Color32::from_rgba_unmultiplied(255, 214, 64, 90)
                        };
                        let line = if dark {
                            egui::Color32::from_rgb(255, 210, 90)
                        } else {
                            egui::Color32::from_rgb(196, 145, 0)
                        };
                        let r = rect.expand(1.0);
                        ui.painter().rect_filled(r, 2.0, fill);
                        ui.painter().rect_stroke(
                            r,
                            2.0,
                            egui::Stroke::new(1.0, line),
                            egui::StrokeKind::Inside,
                        );
                    }
                    if jump_applied {
                        jump_rect = Some(rect);
                    }
                }
                out.response.response.changed()
            })
            .inner
    });

    let y = out.state.offset.y;
    let max = (out.content_size.y - out.inner_rect.height()).max(0.0);
    let user = forced.is_none() && last_offset.map(|l| (l - y).abs() > 1.0).unwrap_or(false);
    *last_offset = Some(y);
    // 下一帧直接把编辑区滚到匹配位置（滚动目标在内容布局完成后才能算出来）
    let scroll_to = jump_rect.map(|rect| {
        (y + (rect.center().y - out.inner_rect.center().y)).clamp(0.0, max)
    });
    (y, max, user, out.inner, jump_applied, scroll_to)
}

/// 预览渲染结果
pub struct PreviewResult {
    /// 当前滚动偏移
    pub y: f32,
    /// 最大可滚动距离
    pub max: f32,
    /// 本帧是否由用户滚动触发
    pub user: bool,
    /// 每个标题在内容坐标系中的纵坐标（顺序与传入的 headings 一致）
    pub heading_y: Vec<f32>,
}

/// 预览区
pub fn preview_ui(
    ui: &mut egui::Ui,
    cache: &mut CommonMarkCache,
    markdown: &str,
    uri_base: &str,
    forced: Option<f32>,
    last_offset: &mut Option<f32>,
    headings: &[toc::Heading],
) -> PreviewResult {
    ui.style_mut().url_in_tooltip = true;
    let mut sa = egui::ScrollArea::vertical()
        .id_salt("preview_scroll")
        .auto_shrink(false);
    if let Some(y) = forced {
        sa = sa.vertical_scroll_offset(y);
    }
    // 记录各标题首次出现时的屏幕坐标，渲染结束后换算成内容坐标
    let mut head_screen_y = vec![0.0f32; headings.len()];
    let out = sa.show(ui, |ui| {
        if markdown.trim().is_empty() {
            empty_state(ui);
            return;
        }

        // 内容居中并限制最大行宽，阅读体验接近 Typora / VSCode Markdown 预览
        // 左右至少留出 32px 缩进，避免文字/图片贴住分栏线与滚动条
        const SIDE_PADDING: f32 = 32.0;
        let avail = ui.available_width();
        let width = (avail - SIDE_PADDING * 2.0)
            .max(80.0)
            .min(MAX_CONTENT_WIDTH);
        let pad = ((avail - width) * 0.5).max(0.0);
        ui.add_space(18.0);
        ui.horizontal(|ui| {
            ui.add_space(pad);
            ui.vertical(|ui| {
                // 按标题切段渲染：渲染某段之前的光标位置，就是该标题的位置，
                // 目录点击后据此滚动到对应位置
                for (head, is_table, range) in preview_chunks(markdown, headings) {
                    if let Some(i) = head {
                        head_screen_y[i] = ui.cursor().top();
                    }
                    let text = &markdown[range.clone()];
                    // 每块用独立 id 作用域：否则多个表格会共用同一个 Grid 状态，
                    // 列宽互相串用，表现为单元格文字重叠
                    ui.push_id(("md_chunk", range.start), |ui| {
                        if is_table {
                            match table::parse(text) {
                                // 自绘表格：列宽按可用宽度分配，单元格内换行，不会超出预览被裁掉
                                Some(t) => table::ui(ui, &t, width),
                                None => {
                                    CommonMarkViewer::new()
                                        .default_implicit_uri_scheme(uri_base.to_owned())
                                        .indentation_spaces(3)
                                        .show(ui, cache, text);
                                }
                            }
                        } else {
                            ui.allocate_ui_with_layout(
                                egui::vec2(width, 0.0),
                                egui::Layout::top_down(egui::Align::Min),
                                |ui| {
                                    CommonMarkViewer::new()
                                        .max_image_width(Some(width.max(1.0) as usize))
                                        // 图片相对路径以文档所在目录为基准
                                        .default_implicit_uri_scheme(uri_base.to_owned())
                                        .indentation_spaces(3)
                                        .show(ui, cache, text);
                                },
                            );
                        }
                    });
                }
            });
        });
        ui.add_space(96.0);
    });
    let y = out.state.offset.y;
    let max = (out.content_size.y - out.inner_rect.height()).max(0.0);
    let user = forced.is_none() && last_offset.map(|l| (l - y).abs() > 1.0).unwrap_or(false);
    *last_offset = Some(y);
    // 屏幕坐标 → 内容坐标（内容原点随滚动偏移移动）
    let content_top = out.inner_rect.top() - out.state.offset.y;
    let heading_y = head_screen_y
        .into_iter()
        .map(|sy| (sy - content_top).max(0.0))
        .collect();
    PreviewResult {
        y,
        max,
        user,
        heading_y,
    }
}

/// 把文档切成预览渲染块，返回 (标题序号, 是否表格, 字节区间)
///
/// 标题之外的正文（首个标题之前的导语、末尾没有标题的部分）序号为 None，
/// 照常渲染但不产生目录项。表格单独切出来，便于放进横向滚动容器。
fn preview_chunks(
    md: &str,
    headings: &[toc::Heading],
) -> Vec<(Option<usize>, bool, std::ops::Range<usize>)> {
    // 先按标题分段
    let mut segs: Vec<(Option<usize>, std::ops::Range<usize>)> = Vec::new();
    let mut prev = 0usize;
    for (i, h) in headings.iter().enumerate() {
        let start = h.start.min(md.len());
        let end = headings
            .get(i + 1)
            .map(|n| n.start.min(md.len()))
            .unwrap_or(md.len());
        if start > prev {
            segs.push((None, prev..start));
        }
        segs.push((Some(i), start..end.max(start)));
        prev = end;
    }
    if prev < md.len() {
        segs.push((None, prev..md.len()));
    }

    // 段内再按表格切分；标题序号归到该段的第一个块上
    let mut out = Vec::with_capacity(segs.len());
    for (head, seg) in segs {
        let mut first = true;
        for (is_table, range) in split_tables(md, seg) {
            out.push((if first { head } else { None }, is_table, range));
            first = false;
        }
    }
    out
}

/// 在一个区间内按 Markdown 表格块切分，返回 (是否表格, 区间)
fn split_tables(
    md: &str,
    seg: std::ops::Range<usize>,
) -> Vec<(bool, std::ops::Range<usize>)> {
    let mut out: Vec<(bool, std::ops::Range<usize>)> = Vec::new();
    let mut fence = false;
    let mut block_start = seg.start;
    let mut block_is_table = false;
    let mut pos = seg.start;

    while pos < seg.end {
        let line_end = md[pos..seg.end]
            .find('\n')
            .map(|i| pos + i + 1)
            .unwrap_or(seg.end);
        let line = md[pos..line_end].trim();
        if line.starts_with("```") || line.starts_with("~~~") {
            fence = !fence;
        }
        let is_table = !fence && line.starts_with('|');
        if is_table != block_is_table {
            if pos > block_start {
                out.push((block_is_table, block_start..pos));
            }
            block_start = pos;
            block_is_table = is_table;
        }
        pos = line_end;
    }
    if seg.end > block_start {
        out.push((block_is_table, block_start..seg.end));
    }
    out
}

fn empty_state(ui: &mut egui::Ui) {
    let weak = ui.visuals().weak_text_color();
    ui.add_space(120.0);
    ui.vertical_centered(|ui| {
        ui.label(
            egui::RichText::new("Ramble")
                .size(26.0)
                .strong()
                .color(ui.visuals().weak_text_color()),
        );
        ui.label(egui::RichText::new("Markdown").size(13.0).color(weak));
        ui.add_space(14.0);
        ui.label(
            egui::RichText::new("Ctrl+O 打开文档，或把 .md 文件拖进窗口")
                .size(12.0)
                .color(weak),
        );
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new("支持本地图片与 mermaid 流程图")
                .size(12.0)
                .color(weak),
        );
    });
    ui.add_space(120.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 切段后必须完整覆盖原文，且每个标题段的起点与标题偏移一致
    #[test]
    fn chunks_cover_whole_document() {
        let md = "导语\n\n# 一\n正文一\n\n## 二\n正文二\n\n结尾\n";
        let hs = toc::headings(md);
        assert_eq!(hs.len(), 2);
        let chunks = preview_chunks(md, &hs);

        let mut pos = 0;
        for (head, _is_table, range) in &chunks {
            assert_eq!(range.start, pos, "区间必须首尾相接");
            if let Some(i) = head {
                assert_eq!(range.start, hs[*i].start);
                assert!(md[range.clone()].starts_with('#'));
            }
            pos = range.end;
        }
        assert_eq!(pos, md.len(), "必须覆盖到文档末尾");
        // 首个标题前有导语段
        assert_eq!(chunks[0].0, None);
    }

    #[test]
    fn chunks_without_headings() {
        let md = "只有正文\n第二行\n";
        let chunks = preview_chunks(md, &[]);
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].0, None);
        assert_eq!(chunks[0].1, false);
        assert_eq!(chunks[0].2, 0..md.len());
    }

    #[test]
    fn chunks_with_heading_at_start() {
        let md = "# 开头\n正文\n";
        let hs = toc::headings(md);
        let chunks = preview_chunks(md, &hs);
        // 没有导语，第一块就是标题段
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].0, Some(0));
        assert_eq!(chunks[0].2, 0..md.len());
    }

    /// 表格块必须被单独切出，且不破坏前后正文
    #[test]
    fn table_block_is_split_out() {
        let md = "# 标题\n\n前言\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n\n后记\n";
        let hs = toc::headings(md);
        let chunks = preview_chunks(md, &hs);
        let tables: Vec<_> = chunks.iter().filter(|c| c.1).collect();
        assert_eq!(tables.len(), 1);
        let t = &md[tables[0].2.clone()];
        assert!(t.starts_with("| a | b |"));
        assert!(t.contains("| 1 | 2 |"));
        // 表格块之外的内容仍按顺序覆盖全文
        let mut pos = 0;
        for (_, _, r) in &chunks {
            assert_eq!(r.start, pos);
            pos = r.end;
        }
        assert_eq!(pos, md.len());
    }

    /// 代码块里以 | 开头的行不能被当成表格
    #[test]
    fn pipes_inside_fence_are_not_tables() {
        let md = "```\n| not | table |\n```\n";
        let chunks = preview_chunks(md, &[]);
        assert!(chunks.iter().all(|c| !c.1));
    }
}
