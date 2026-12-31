//! 工具栏单线图标（codicon 风格）
//!
//! 不引入图标字体 / 图片资源：直接用 egui painter 以 currentColor 描边绘制，
//! 随主题自动变色、矢量缩放不糊、零额外依赖与内存。
//! 每个图标在一个 16×16 的逻辑盒内绘制，按钮外壳负责 hover / 选中底色。

use eframe::egui;

use crate::theme::Palette;

/// 可用图标
#[derive(Clone, Copy, PartialEq)]
pub enum Icon {
    /// 放大镜（查找）
    Search,
    /// 大纲列表（目录）
    Toc,
    /// 太阳（切到浅色）
    Sun,
    /// 月亮（切到深色）
    Moon,
    /// 滑杆（设置）
    Settings,
}

/// 图标按钮：rest 透明、hover 浅底、选中 accent 底；返回点击响应
pub fn icon_button(
    ui: &mut egui::Ui,
    p: &Palette,
    icon: Icon,
    selected: bool,
    tooltip: &str,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::click());
    let resp = resp.on_hover_text(tooltip);
    let bg = if selected {
        Some(p.accent_soft)
    } else if resp.hovered() {
        Some(p.hover)
    } else {
        None
    };
    if let Some(fill) = bg {
        ui.painter().rect_filled(rect, 4.0, fill);
    }
    let color = if selected { p.accent } else { p.text };
    let stroke = egui::Stroke::new(1.25, color);
    paint_icon(ui.painter(), rect.shrink(3.5), icon, stroke);
    resp
}

/// 在 16×16 盒内描边绘制图标
fn paint_icon(painter: &egui::Painter, rect: egui::Rect, icon: Icon, stroke: egui::Stroke) {
    // 图标逻辑坐标为 16×16，按实际盒宽等比缩放
    let s = rect.width() / 16.0;
    let pt = |x: f32, y: f32| rect.min + egui::vec2(x * s, y * s);
    match icon {
        Icon::Search => {
            painter.circle_stroke(pt(7.0, 7.0), 4.2 * s, stroke);
            painter.line_segment([pt(10.2, 10.2), pt(14.0, 14.0)], stroke);
        }
        Icon::Toc => {
            painter.line_segment([pt(2.0, 4.0), pt(14.0, 4.0)], stroke);
            painter.line_segment([pt(2.0, 8.0), pt(11.0, 8.0)], stroke);
            painter.line_segment([pt(2.0, 12.0), pt(14.0, 12.0)], stroke);
        }
        Icon::Sun => {
            painter.circle_stroke(pt(8.0, 8.0), 3.0 * s, stroke);
            for i in 0..8 {
                let a = std::f32::consts::TAU * i as f32 / 8.0;
                let (sine, cos) = a.sin_cos();
                painter.line_segment(
                    [
                        pt(8.0 + cos * 4.6, 8.0 + sine * 4.6),
                        pt(8.0 + cos * 6.6, 8.0 + sine * 6.6),
                    ],
                    stroke,
                );
            }
        }
        Icon::Settings => {
            // 三条滑杆 + 旋钮，区别于目录的纯横线
            for (y, kx) in [(4.0f32, 9.0f32), (8.0, 5.0), (12.0, 11.0)] {
                painter.line_segment([pt(2.0, y), pt(14.0, y)], stroke);
                painter.circle_stroke(pt(kx, y), 1.8 * s, stroke);
            }
        }
        Icon::Moon => {
            // 月牙 = 外弧 + 内弧 两条三次贝塞尔采样成闭合折线描边
            let mut pts = Vec::with_capacity(34);
            let (a, b) = (pt(10.5, 2.0), pt(10.5, 14.0));
            for i in 0..=16 {
                let t = i as f32 / 16.0;
                pts.push(cubic(a, pt(2.5, 3.0), pt(2.5, 13.0), b, t));
            }
            for i in 1..=16 {
                let t = i as f32 / 16.0;
                pts.push(cubic(b, pt(6.0, 11.5), pt(6.0, 4.5), a, t));
            }
            painter.add(egui::epaint::PathShape::closed_line(pts, stroke));
        }
    }
}

/// 三次贝塞尔插值
fn cubic(p0: egui::Pos2, p1: egui::Pos2, p2: egui::Pos2, p3: egui::Pos2, t: f32) -> egui::Pos2 {
    let u = 1.0 - t;
    let w0 = u * u * u;
    let w1 = 3.0 * u * u * t;
    let w2 = 3.0 * u * t * t;
    let w3 = t * t * t;
    egui::pos2(
        w0 * p0.x + w1 * p1.x + w2 * p2.x + w3 * p3.x,
        w0 * p0.y + w1 * p1.y + w2 * p2.y + w3 * p3.y,
    )
}