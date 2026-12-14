//! 预览内的表格渲染
//!
//! egui_commonmark 内置表格用 `egui::Grid`：列宽由内容撑开、单元格不换行，
//! 列多一点就超出预览宽度被裁掉。这里自己排版：按可用宽度分配列宽，单元格内自动换行。

use eframe::egui;
use egui::text::{LayoutJob, TextFormat};
use egui::TextStyle;

/// 列间距
const COL_GAP: f32 = 16.0;
/// 行间距
const ROW_GAP: f32 = 14.0;
/// 单元格上下留白
const CELL_PAD: f32 = 7.0;
/// 单列最小宽度
const MIN_COL_W: f32 = 56.0;

pub struct Table {
    pub header: Vec<String>,
    pub aligns: Vec<egui::Align>,
    pub rows: Vec<Vec<String>>,
}

/// 解析 GFM 表格；不是表格返回 None（由调用方回退到通用渲染）
pub fn parse(md: &str) -> Option<Table> {
    let lines: Vec<&str> = md.lines().filter(|l| !l.trim().is_empty()).collect();
    if lines.len() < 2 {
        return None;
    }
    let header = split_row(lines[0])?;
    let aligns = parse_aligns(lines[1])?;
    if header.len() != aligns.len() || header.is_empty() {
        return None;
    }
    let mut rows = Vec::new();
    for line in &lines[2..] {
        if !line.trim_start().starts_with('|') {
            break;
        }
        let mut cells = split_row(line)?;
        cells.resize(header.len(), String::new());
        rows.push(cells);
    }
    Some(Table {
        header,
        aligns,
        rows,
    })
}

fn split_row(line: &str) -> Option<Vec<String>> {
    let t = line.trim();
    if !t.starts_with('|') {
        return None;
    }
    let inner = t.trim_start_matches('|').trim_end_matches('|');
    Some(inner.split('|').map(|c| c.trim().to_string()).collect())
}

fn parse_aligns(line: &str) -> Option<Vec<egui::Align>> {
    let cells = split_row(line)?;
    cells
        .into_iter()
        .map(|c| {
            let left = c.starts_with(':');
            let right = c.ends_with(':');
            let core = c.trim_matches(':');
            if core.is_empty() || !core.chars().all(|ch| ch == '-') {
                return None;
            }
            Some(match (left, right) {
                (true, true) => egui::Align::Center,
                (false, true) => egui::Align::Max,
                _ => egui::Align::Min,
            })
        })
        .collect()
}

/// 绘制表格：交给 egui 自带的 Grid 排版（条纹、行距都是原生样式）。
///
/// 每个单元格用可选择的 Label 渲染，支持鼠标拖拽选中并复制文本。
/// Galley 在分配好的精确空间内按对齐方式渲染，既不会溢出也不会压缩文字显示。
pub fn ui(ui: &mut egui::Ui, t: &Table, width: f32) {
    let cap_size = ui
        .style()
        .text_styles
        .get(&TextStyle::Body)
        .map(|f| f.size)
        .unwrap_or(13.5);
    let caps = column_caps(t, width, cap_size);

    egui::Grid::new(ui.id().with("ramble_md_table"))
        .striped(true)
        .spacing(egui::vec2(COL_GAP, ROW_GAP))
        .show(ui, |ui| {
            let rows = std::iter::once(&t.header).chain(t.rows.iter());
            for (r, cells) in rows.enumerate() {
                for (i, cap) in caps.iter().enumerate() {
                    let text = cells.get(i).map(String::as_str).unwrap_or("");
                    let align = t.aligns.get(i).copied().unwrap_or(egui::Align::Min);
                    let job = cell_job(ui, text, r == 0, *cap);
                    // galley 排版结果会被 epaint 按内容哈希缓存，同一内容下一帧零开销
                    let galley = ui.fonts_mut(|f| f.layout_job(job));
                    let size = egui::vec2(*cap, galley.size().y + CELL_PAD * 2.0);
                    // 用可选择的 Label 渲染 galley，支持鼠标拖拽选中复制
                    // size 内额外的 CELL_PAD*2 留白让 galley 在格子里自然垂直居中
                    ui.add_sized(
                        size,
                        egui::Label::new(galley)
                            .selectable(true)
                            .halign(align),
                    );
                }
                ui.end_row();
            }
        });
    ui.add_space(2.0);
}

/// 估算一段文字的可见宽度（纯字符扫描，不做字体排版，避免每帧生成大量 galley）
fn visible_width(s: &str, size: f32) -> f32 {
    let mut w = 0.0f32;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            // 行内标记本身不占宽度
            '`' => {}
            '*' if chars.peek() == Some(&'*') => {
                chars.next();
            }
            ']' if chars.peek() == Some(&'(') => {
                // 跳过链接地址，只算标题文字
                let mut depth = 0;
                for ch in chars.by_ref() {
                    match ch {
                        '(' => depth += 1,
                        ')' => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {
                w += if c.is_ascii() {
                    size * 0.55
                } else {
                    size
                };
            }
        }
    }
    // 估算略有误差，留一点余量，避免本来放得下的文字被挤成两行
    w * 1.08
}

/// 每列的宽度上限：短列保持自然宽度，只压缩最宽的列（长列换行）
fn column_caps(t: &Table, space: f32, size: f32) -> Vec<f32> {
    let n = t.header.len();
    let mut caps: Vec<f32> = (0..n)
        .map(|c| {
            let mut m = MIN_COL_W;
            for cell in std::iter::once(&t.header[c]).chain(t.rows.iter().map(|r| &r[c])) {
                m = m.max(visible_width(cell, size));
            }
            m
        })
        .collect();

    let gaps = COL_GAP * (n.saturating_sub(1)) as f32;
    let space = (space - gaps).max(MIN_COL_W * n as f32);
    if caps.iter().sum::<f32>() <= space {
        return caps;
    }

    // 从最宽的列开始分配：每列最多拿「剩余空间 / 剩余列数」，
    // 这样短列能保留完整宽度，只有长列被压窄换行
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|a, b| caps[*b].total_cmp(&caps[*a]));
    let mut rem = space;
    let mut k = n;
    let mut clamped: Vec<usize> = Vec::new();
    for &i in &order {
        let share = rem / k as f32;
        if caps[i] > share {
            caps[i] = share;
            clamped.push(i);
        }
        rem -= caps[i];
        k -= 1;
    }
    // 压窄后可能还有富余，按比例还给被压窄的列
    if rem > 1.0 && !clamped.is_empty() {
        let weight: f32 = clamped.iter().map(|&i| caps[i]).sum::<f32>().max(1.0);
        for &i in &clamped {
            caps[i] += rem * caps[i] / weight;
        }
    }
    caps
}

/// 单元格文本 → 带换行宽度的排版任务（支持行内代码、加粗、链接文字）
fn cell_job(ui: &egui::Ui, text: &str, header: bool, wrap: f32) -> LayoutJob {
    let style = ui.style();
    let body = TextStyle::Body.resolve(style);
    let mono = TextStyle::Monospace.resolve(style);
    let color = if header {
        style.visuals.strong_text_color()
    } else {
        style.visuals.text_color()
    };
    // 单元格内换行时的行距：字号 × 1.7，换行段落读起来不挤
    let line_height = Some(body.size * 1.7);
    let mut normal = TextFormat::simple(body.clone(), color);
    let mut code = TextFormat {
        font_id: mono,
        color,
        background: style.visuals.extreme_bg_color,
        ..Default::default()
    };
    let mut link = TextFormat::simple(body, style.visuals.hyperlink_color);
    for fmt in [&mut normal, &mut code, &mut link] {
        fmt.line_height = line_height;
    }

    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap;
    // 直接边扫描边写入排版任务，不产生中间字符串列表（每帧每格都跑，能省就省）
    scan_inline(text, |piece, kind| {
        let format = match kind {
            Kind::Normal => &normal,
            Kind::Code => &code,
            Kind::Link => &link,
        };
        job.append(piece, 0.0, format.clone());
    });
    job
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Normal,
    Code,
    Link,
}

/// 极简行内标记扫描：只处理 `代码`、**加粗**、[链接](地址)
fn scan_inline(text: &str, mut emit: impl FnMut(&str, Kind)) {
    let mut buf = String::new();
    let mut kind = Kind::Normal;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '`' => {
                if !buf.is_empty() {
                    emit(&buf, kind);
                    buf.clear();
                }
                kind = if kind == Kind::Code {
                    Kind::Normal
                } else {
                    Kind::Code
                };
            }
            '*' if chars.peek() == Some(&'*') => {
                // 加粗只有一档字重，这里仅去掉标记
                chars.next();
                if !buf.is_empty() {
                    emit(&buf, kind);
                    buf.clear();
                }
            }
            '[' => {
                if !buf.is_empty() {
                    emit(&buf, kind);
                    buf.clear();
                }
                // 链接文字需要单独缓冲（链接在表格里很少见）
                let mut label = String::new();
                let mut depth = 1;
                for ch in chars.by_ref() {
                    match ch {
                        '[' => {
                            depth += 1;
                            label.push(ch);
                        }
                        ']' => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                            label.push(ch);
                        }
                        _ => label.push(ch),
                    }
                }
                if chars.peek() == Some(&'(') {
                    let mut d = 0;
                    for ch in chars.by_ref() {
                        match ch {
                            '(' => d += 1,
                            ')' => {
                                d -= 1;
                                if d == 0 {
                                    break;
                                }
                            }
                            _ => {}
                        }
                    }
                }
                emit(&label, Kind::Link);
            }
            _ => buf.push(c),
        }
    }
    if !buf.is_empty() {
        emit(&buf, kind);
    }
}

/// 去掉行内标记后的纯文本（测试用）
#[cfg(test)]
fn plain_text(s: &str) -> String {
    let mut out = String::new();
    scan_inline(s, |piece, _| out.push_str(piece));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_header_align_and_rows() {
        let md = "| 能力 | 协议 | 说明 |\n| --- | :---: | ---: |\n| 设备列表查询 | HTTPS | 按范围 |\n";
        let t = parse(md).unwrap();
        assert_eq!(t.header, vec!["能力", "协议", "说明"]);
        assert_eq!(t.aligns, vec![egui::Align::Min, egui::Align::Center, egui::Align::Max]);
        assert_eq!(t.rows.len(), 1);
        assert_eq!(t.rows[0][1], "HTTPS");
    }

    #[test]
    fn pads_short_rows() {
        let md = "| a | b |\n| --- | --- |\n| 1 |\n";
        let t = parse(md).unwrap();
        assert_eq!(t.rows[0], vec!["1", ""]);
    }

    #[test]
    fn rejects_non_table() {
        assert!(parse("普通段落\n不是表格\n").is_none());
        assert!(parse("| a | b |\n| nope | --- |\n").is_none());
    }

    #[test]
    fn inline_markup_is_split() {
        assert_eq!(plain_text("获取**一个**`REST`接口"), "获取一个REST接口");
        assert_eq!(plain_text("[文档](https://a.b)说明"), "文档说明");
    }

    #[test]
    fn caps_fit_available_space() {
        let md = "| 能力 | 协议 | 说明 |\n| --- | --- | --- |\n| 设备列表查询 | HTTPS + REST | 按当前登录用户可见范围，返回可查询的无人机 / 机场设备 SN 及状态 |\n";
        let t = parse(md).unwrap();
        let caps = column_caps(&t, 420.0, 13.5);
        let total: f32 = caps.iter().sum::<f32>() + COL_GAP * 2.0;
        assert!(total <= 420.5, "分配后总宽度 {total} 不得超过可用宽度");
        // 短列不该被长列挤成豆腐块
        assert!(caps[0] > 60.0, "首列被压得过窄: {caps:?}");
        assert!(caps[2] > caps[0], "最长的列应拿到更多宽度: {caps:?}");
    }

    #[test]
    fn narrow_space_keeps_min_width() {
        let md = "| a | b | c | d |\n| --- | --- | --- | --- |\n| 很长很长很长 | 很长很长很长 | 很长很长很长 | 很长很长很长 |\n";
        let t = parse(md).unwrap();
        let caps = column_caps(&t, 200.0, 13.5);
        assert!(caps.iter().all(|w| *w >= MIN_COL_W * 0.99));
    }
}
