#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Ramble Markdown —— 轻量级 Markdown 编辑与实时预览桌面应用
//!
//! 模块划分：
//! - `assets`：本地图片路径解析与图片管线配置
//! - `theme`：VSCode 风格配色、字体加载
//! - `pane`：编辑区 / 预览区渲染（含滚动随动所需的返回值）
//! - `mermaid`：mermaid 图表渲染与磁盘缓存
//! - `find`：查找 / 替换
//! - `recent`：最近打开文件持久化
//! - `svg_loader`：按 MIME / 内容识别 SVG 的图片加载器
//! - `toc`：预览目录（标题提取与导航）

mod assets;
mod find;
mod icons;
mod mermaid;
mod pane;
mod recent;
mod settings;
mod svg_loader;
mod table;
mod theme;
mod toc;

use eframe::egui;
use egui_commonmark::CommonMarkCache;
use find::FindState;
use icons::{icon_button, Icon};
use mermaid::MermaidCache;
use recent::RecentFiles;
use settings::{Settings, ThemeChoice};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// 视图模式
#[derive(Clone, Copy, PartialEq)]
enum ViewMode {
    /// 分栏：编辑 + 预览
    Split,
    /// 仅编辑
    Editor,
    /// 仅预览
    Preview,
}

/// 待确认的未保存操作
#[derive(Clone, PartialEq)]
enum PendingAction {
    New,
    Open(PathBuf),
    Exit,
}

struct RambleApp {
    /// Markdown 源文本（编辑区内容，保持原始输入）
    source: String,
    /// 交给预览区渲染的文本（mermaid 代码块已替换为图片引用，复用同一缓冲区）
    prepared: String,
    /// prepared 是否需要重新生成
    needs_prepare: bool,
    /// 预览里相对图片路径的基准 URI（文档所在目录）
    uri_base: String,
    /// 当前文件路径
    path: Option<PathBuf>,
    /// 是否有未保存的修改
    dirty: bool,
    /// markdown 渲染缓存（语法高亮、图片等）
    cache: CommonMarkCache,
    /// mermaid 渲染缓存
    mermaid: MermaidCache,
    /// 查找替换状态
    find: FindState,
    /// 预览目录（从 prepared 中提取的标题）
    toc: Vec<toc::Heading>,
    /// 每个标题在预览内容中的纵坐标（上一帧测量）
    toc_positions: Vec<f32>,
    /// 是否显示预览目录面板
    toc_open: bool,
    /// 最近打开文件
    recent: RecentFiles,
    /// 错误提示
    error: Option<String>,
    /// 等待用户确认的操作
    pending: Option<PendingAction>,
    /// 用户已确认放弃未保存内容，真正退出中（避免重复拦截关闭事件）
    quitting: bool,
    /// 视图模式
    mode: ViewMode,
    /// 当前主题（None = 尚未初始化）
    dark: Option<bool>,
    /// 启动时捕获的系统深浅（供「跟随系统」使用）
    system_dark: bool,
    /// 已应用的样式（dark, ui_font, text_font），避免每帧重复设置 visuals
    styled: Option<(bool, f32, f32)>,
    /// 用户设置（主题/字号/缩放，持久化）
    settings: Settings,
    /// 设置面板是否打开
    settings_open: bool,
    /// 上次写入窗口标题的内容（避免每帧重复分配并调用系统接口）
    title_cache: String,
    // ── 缓存与内存控制 ────────────────────────────
    /// 字数统计缓存
    stats_text: String,
    stats_dirty: bool,
    /// 下一帧释放上一份文档的图片纹理
    release_images: bool,
    // ── 滚动随动状态 ──────────────────────────────
    last_ed_offset: Option<f32>,
    last_pv_offset: Option<f32>,
    ed_max: f32,
    pv_max: f32,
    apply_pv: Option<f32>,
    apply_ed: Option<f32>,
}

impl RambleApp {
    fn new() -> Self {
        // 支持命令行传入文件：ramble-markdown.exe README.md
        let initial = std::env::args().nth(1).map(PathBuf::from);
        let mut app = Self {
            source: String::new(),
            prepared: String::new(),
            needs_prepare: true,
            uri_base: assets::image_base(None),
            path: None,
            dirty: false,
            cache: CommonMarkCache::default(),
            mermaid: MermaidCache::new(),
            find: FindState::new(),
            toc: Vec::new(),
            toc_positions: Vec::new(),
            toc_open: true,
            recent: RecentFiles::load(),
            error: None,
            pending: None,
            quitting: false,
            // 默认打开为预览模式（仅预览），仍可切换到分栏 / 仅编辑
            mode: ViewMode::Preview,
            dark: None,
            system_dark: false,
            styled: None,
            settings: Settings::load(),
            settings_open: false,
            title_cache: String::new(),
            stats_text: String::new(),
            stats_dirty: true,
            release_images: false,
            last_ed_offset: None,
            last_pv_offset: None,
            ed_max: 0.0,
            pv_max: 0.0,
            apply_pv: None,
            apply_ed: None,
        };
        if let Some(p) = initial {
            app.load(&p);
        }
        app
    }

    fn file_name(&self) -> String {
        self.path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "未命名.md".into())
    }

    fn title(&self) -> String {
        format!(
            "{}{} — Ramble Markdown",
            elide_middle(&self.file_name(), 44),
            if self.dirty { " *" } else { "" }
        )
    }

    /// 内容或主题变化后统一标记，保证预览与统计按需更新
    fn touch(&mut self) {
        self.dirty = true;
        self.needs_prepare = true;
        self.stats_dirty = true;
    }

    /// 重新生成预览文本（mermaid 图表在此渲染，未改动的图表走磁盘缓存）
    fn prepare(&mut self) {
        let dark = self.dark.unwrap_or(true);
        self.mermaid.expand(&self.source, dark, &mut self.prepared);
        // 目录必须从 prepared 提取：mermaid 块替换后行长度会变，
        // 只有与最终渲染的文本同源，标题偏移量才准确
        self.toc = toc::headings(&self.prepared);
        self.toc_positions.clear();
        self.needs_prepare = false;
    }

    fn load(&mut self, p: &Path) {
        match std::fs::read_to_string(p) {
            Ok(mut s) => {
                // 去掉 UTF-8 BOM：否则首行的 `#` 不会被视为标题标记，
                // Windows 记事本 / PowerShell 保存的文件都会带 BOM
                if s.starts_with('\u{feff}') {
                    s.drain(..3);
                }
                self.source = s;
                self.path = Some(p.to_path_buf());
                self.uri_base = assets::image_base(self.path.as_deref());
                self.dirty = false;
                self.error = None;
                self.needs_prepare = true;
                self.stats_dirty = true;
                // 切文档时释放上一篇文档的图片纹理与预览缓冲
                self.release_images = true;
                self.prepared.clear();
                self.prepared.shrink_to_fit();
                self.recent.add(p);
                self.find.close();
                self.reset_scroll_sync();
            }
            Err(e) => self.error = Some(format!("打开失败: {e}")),
        }
    }

    fn write_to(&mut self, p: &Path) {
        match std::fs::write(p, &self.source) {
            Ok(()) => {
                self.path = Some(p.to_path_buf());
                self.uri_base = assets::image_base(self.path.as_deref());
                self.dirty = false;
                self.error = None;
                self.recent.add(p);
            }
            Err(e) => self.error = Some(format!("保存失败: {e}")),
        }
    }

    /// 保存：有路径直接写，没有则走另存为对话框（返回是否完成保存动作）
    fn save(&mut self) -> bool {
        if let Some(p) = self.path.clone() {
            self.write_to(&p);
            true
        } else {
            self.save_as()
        }
    }

    fn save_as(&mut self) -> bool {
        let default_name = self.file_name();
        match rfd::FileDialog::new()
            .add_filter("Markdown", &["md", "markdown", "txt"])
            .set_file_name(&default_name)
            .save_file()
        {
            Some(p) => {
                self.write_to(&p);
                true
            }
            None => false,
        }
    }

    fn open_dialog(&mut self) {
        if let Some(p) = rfd::FileDialog::new()
            .add_filter("Markdown", &["md", "markdown", "txt"])
            .add_filter("所有文件", &["*"])
            .pick_file()
        {
            self.open_path(p);
        }
    }

    /// 打开文件（带未保存确认）
    fn open_path(&mut self, p: PathBuf) {
        if self.dirty {
            self.pending = Some(PendingAction::Open(p));
        } else {
            self.load(&p);
        }
    }

    fn request_new(&mut self) {
        if self.dirty {
            self.pending = Some(PendingAction::New);
        } else {
            self.do_new();
        }
    }

    fn do_new(&mut self) {
        self.source.clear();
        self.prepared.clear();
        self.prepared.shrink_to_fit();
        self.path = None;
        self.uri_base = assets::image_base(None);
        self.dirty = false;
        self.error = None;
        self.needs_prepare = true;
        self.stats_dirty = true;
        self.release_images = true;
        self.find.close();
        self.reset_scroll_sync();
    }

    /// 未保存确认后真正执行挂起的动作
    fn complete_pending(&mut self, action: PendingAction, ctx: &egui::Context) {
        match action {
            PendingAction::New => self.do_new(),
            PendingAction::Open(p) => self.load(&p),
            PendingAction::Exit => {
                // 标记为正在退出，否则 Close 触发的 CloseRequested 会再次被拦截，
                // 导致"不保存"看起来没有反应
                self.quitting = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    /// 切换视图模式时重置滚动同步状态
    fn set_mode(&mut self, mode: ViewMode) {
        if self.mode != mode {
            self.mode = mode;
            self.reset_scroll_sync();
        }
    }

    fn reset_scroll_sync(&mut self) {
        self.last_ed_offset = None;
        self.last_pv_offset = None;
        self.apply_ed = None;
        self.apply_pv = None;
    }

    fn toggle_theme(&mut self, ctx: &egui::Context, dark: bool) {
        self.set_theme_choice(
            ctx,
            if dark { ThemeChoice::Light } else { ThemeChoice::Dark },
        );
    }

    /// 写入主题选择并立即应用 + 落盘
    fn set_theme_choice(&mut self, ctx: &egui::Context, choice: ThemeChoice) {
        self.settings.theme = choice;
        self.settings.save();
        self.apply_settings(ctx);
    }

    /// 把设置（主题/缩放）应用到上下文；字号由 styled 比对在下一帧生效
    fn apply_settings(&mut self, ctx: &egui::Context) {
        let dark = self.settings.resolved_dark(self.system_dark);
        self.dark = Some(dark);
        ctx.set_theme(if dark { egui::Theme::Dark } else { egui::Theme::Light });
        ctx.set_zoom_factor(self.settings.zoom);
        // 图表配色随主题变化，需要重新渲染；旧纹理同时释放
        self.needs_prepare = true;
        self.release_images = true;
    }

    /// 设置界面缩放（clamp + 落盘）
    fn set_zoom(&mut self, ctx: &egui::Context, z: f32) {
        let z = z.clamp(Settings::ZOOM_MIN, Settings::ZOOM_MAX);
        self.settings.zoom = z;
        self.settings.save();
        ctx.set_zoom_factor(z);
    }

    /// 按倍率缩放界面
    fn zoom_by(&mut self, ctx: &egui::Context, factor: f32) {
        let z = ctx.zoom_factor() * factor;
        self.set_zoom(ctx, z);
    }

    /// 文档统计（按需计算并缓存，避免每帧扫描全文）
    fn stats(&mut self) -> &str {
        if self.stats_dirty {
            let chars = self.source.chars().count();
            let lines = if self.source.is_empty() {
                0
            } else {
                self.source.lines().count()
            };
            let mut words = 0usize;
            let mut in_word = false;
            for ch in self.source.chars() {
                if ch.is_alphanumeric() {
                    if !in_word {
                        words += 1;
                    }
                    in_word = true;
                } else {
                    in_word = false;
                }
            }
            self.stats_text.clear();
            let _ = write!(self.stats_text, "{words} 词 · {chars} 字符 · {lines} 行");
            self.stats_dirty = false;
        }
        &self.stats_text
    }

    fn mode_hint(&self) -> &'static str {
        match self.mode {
            ViewMode::Split => "分栏",
            ViewMode::Editor => "仅编辑",
            ViewMode::Preview => "仅预览",
        }
    }

    /// 当前阅读位置对应的目录项（最后一个位于视口上方的标题）
    fn current_heading(&self) -> Option<usize> {
        let off = self.last_pv_offset?;
        self.toc_positions
            .iter()
            .enumerate()
            .filter(|(_, y)| **y <= off + 24.0)
            .map(|(i, _)| i)
            .next_back()
    }

    /// 把预览滚动到指定字节偏移所在的段落（按包含它的最近标题定位）。
    /// 预览独占模式下没有编辑器，查找跳转只能落在预览上。
    /// 注意：标题偏移基于 prepared 文本，与查找用的 source 在含 mermaid 时
    /// 可能略有偏差，最坏情况定位到相邻段落，可接受。
    fn preview_y_for_offset(&self, byte: usize) -> f32 {
        // 首个标题之前的内容：滚到顶部附近（与预览初始留白一致）
        let mut y = 18.0;
        for (i, h) in self.toc.iter().enumerate() {
            if h.start > byte {
                break;
            }
            if let Some(pos) = self.toc_positions.get(i) {
                y = *pos;
            }
        }
        y
    }

    /// 预览区右侧的目录面板；点击标题把预览滚动到对应位置
    fn toc_panel(&mut self, ui: &mut egui::Ui, p: &theme::Palette) {
        if !self.toc_open || self.toc.is_empty() {
            return;
        }
        let current = self.current_heading();
        let tf = self.settings.text_font_size;
        let mut jump: Option<usize> = None;
        egui::Panel::right("toc_panel")
            .resizable(true)
            .default_size(210.0)
            .size_range(150.0..=360.0)
            .frame(
                egui::Frame::new()
                    .fill(p.panel_bg)
                    .inner_margin(egui::Margin::symmetric(10, 8))
                    .stroke(egui::Stroke::new(1.0, p.border)),
            )
            .show(ui, |ui| {
                ui.label(
                    egui::RichText::new("目录")
                        .size(tf - 1.0)
                        .strong()
                        .color(p.weak_text),
                );
                ui.add_space(4.0);
                egui::ScrollArea::vertical()
                    .id_salt("toc_scroll")
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        for (i, h) in self.toc.iter().enumerate() {
                            let indent = (h.level.saturating_sub(1)) as f32 * 10.0;
                            ui.horizontal(|ui| {
                                ui.add_space(indent);
                                let mut text = egui::RichText::new(&h.title).size(if h.level <= 2 {
                                    tf - 1.0
                                } else {
                                    tf - 1.5
                                });
                                text = if Some(i) == current {
                                    text.color(p.accent).strong()
                                } else {
                                    text.color(p.text)
                                };
                                let resp = ui.add(egui::Button::new(text).frame(false).wrap());
                                if resp.clicked() {
                                    jump = Some(i);
                                }
                            });
                        }
                    });
            });
        if let Some(i) = jump {
            if let Some(y) = self.toc_positions.get(i).copied() {
                self.apply_pv = Some((y - 8.0).max(0.0));
            }
        }
    }
}

impl eframe::App for RambleApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();

        // 主题初始化（跟随系统）与应用全局样式
        if self.dark.is_none() {
            self.system_dark = ctx.theme() == egui::Theme::Dark;
            self.dark = Some(self.settings.resolved_dark(self.system_dark));
            ctx.set_zoom_factor(self.settings.zoom);
            assets::configure(&ctx);
        }
        let dark = self.dark.unwrap_or(true);
        let uf = self.settings.ui_font_size;
        let tf = self.settings.text_font_size;
        if self.styled != Some((dark, uf, tf)) {
            theme::apply_style(&ctx, dark, uf, tf);
            self.styled = Some((dark, uf, tf));
        }
        let p = theme::palette(dark);
        // 二级菜单 / 状态栏小字 = 界面字号 - 1
        let sf = uf - 1.0;

        // 切换文档 / 主题后释放图片纹理，避免显存与像素缓存长期叠加
        if self.release_images {
            ctx.forget_all_images();
            self.release_images = false;
        }

        // 预览文本（含 mermaid 渲染）按需生成
        if self.needs_prepare {
            self.prepare();
        }

        let title = self.title();
        if title != self.title_cache {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title_cache = title;
        }

        // 关闭窗口时检查未保存更改（quitting 表示用户已确认放弃，不再拦截）
        let close_requested = ctx.input(|i| i.viewport().close_requested());
        if close_requested
            && self.dirty
            && !self.quitting
            && self.pending != Some(PendingAction::Exit)
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.pending = Some(PendingAction::Exit);
        }

        // 拖拽文件打开
        let dropped = ctx.input(|i| i.raw.dropped_files.first().and_then(|f| f.path.clone()));
        if let Some(pp) = dropped {
            self.open_path(pp);
        }

        // ── 快捷键 ──────────────────────────────────────────────
        let (key_n, key_o, key_s, key_f, key_h, key_f3, key_esc, zoom_in, zoom_out, zoom_reset) =
            ctx.input(|i| {
                (
                    i.modifiers.command && i.key_pressed(egui::Key::N),
                    i.modifiers.command && i.key_pressed(egui::Key::O),
                    i.modifiers.command && i.key_pressed(egui::Key::S),
                    i.modifiers.command && i.key_pressed(egui::Key::F),
                    i.modifiers.command && i.key_pressed(egui::Key::H),
                    i.key_pressed(egui::Key::F3),
                    i.key_pressed(egui::Key::Escape),
                    i.modifiers.command
                        && (i.key_pressed(egui::Key::Plus) || i.key_pressed(egui::Key::Equals)),
                    i.modifiers.command && i.key_pressed(egui::Key::Minus),
                    i.modifiers.command && i.key_pressed(egui::Key::Num0),
                )
            });
        // Shift+Alt+F：格式化 JSON（选区 / 当前行 / json 围栏 / 整个文档）。
        // 必须在检测到按键的同一帧吞掉随之产生的 Text("F") 事件：
        // egui 的 TextEdit 不过滤带修饰键的文本事件，否则 'F' 会被插入编辑器。
        let format_json = ctx.input_mut(|i| {
            let pressed =
                i.modifiers.shift && i.modifiers.alt && i.key_pressed(egui::Key::F);
            if pressed {
                i.events.retain(|e| {
                    !matches!(e, egui::Event::Text(t) if t == "F" || t == "f")
                });
            }
            pressed
        });
        if key_n {
            self.request_new();
        }
        if key_o {
            self.open_dialog();
        }
        if key_s {
            self.save();
        }
        if key_f {
            self.find.open = true;
            self.find.replace_visible = false;
            self.find.focus_input = true;
        }
        if key_h {
            self.find.open = true;
            self.find.replace_visible = true;
            self.find.focus_input = true;
        }
        if key_f3 {
            let shift = ctx.input(|i| i.modifiers.shift);
            if shift {
                self.find.find_prev(&self.source);
            } else {
                self.find.find_next(&self.source);
            }
        }
        // Ctrl+= / Ctrl+- / Ctrl+0 缩放界面
        if zoom_in {
            self.zoom_by(&ctx, 1.1);
        }
        if zoom_out {
            self.zoom_by(&ctx, 1.0 / 1.1);
        }
        if zoom_reset {
            self.set_zoom(&ctx, 1.0);
        }
        if key_esc {
            if self.find.open {
                self.find.close();
            } else if self.pending.is_some() {
                // Esc 关闭未保存确认弹窗（等同「取消」）
                self.pending = None;
            } else if self.settings_open {
                self.settings_open = false;
            }
        }
        // Shift+Alt+F：格式化选区或当前行的 JSON
        if format_json {
            match format_json_in_source(&ctx, &mut self.source) {
                Ok(_) => {
                    self.touch();
                    ctx.request_repaint();
                }
                Err(e) => {
                    self.error = Some(format!("JSON 格式化失败: {e}"));
                }
            }
        }

        // 最近文件菜单的延迟动作
        let mut open_recent: Option<PathBuf> = None;
        let mut dead_recent: Option<PathBuf> = None;
        let mut clear_recent = false;
        let mut request_zoom: Option<f32> = None;

        // ── 顶部工具栏 ──────────────────────────────────────────
        egui::Panel::top("toolbar")
            .frame(
                egui::Frame::new()
                    .fill(p.toolbar_bg)
                    .inner_margin(egui::Margin::symmetric(10, 4))
                    .stroke(egui::Stroke::new(1.0, p.border)),
            )
            .show(ui, |ui| {
                // 交叉轴居中：菜单按钮 / 分段控件 / 图标高度不同，居中对齐保证同一水平线
                ui.with_layout(
                    egui::Layout::left_to_right(egui::Align::Center)
                        .with_cross_align(egui::Align::Center),
                    |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.spacing_mut().interact_size.y = 16.0;
                    // 品牌仅保留圆点（名称已在窗口标题）
                    let (dot, _) = ui.allocate_exact_size(egui::vec2(6.0, 6.0), egui::Sense::hover());
                    ui.painter().circle_filled(dot.center(), 3.0, p.accent);
                    ui.add_space(6.0);

                    // ── 菜单条：文件操作收进下拉 ──
                    ui.menu_button(egui::RichText::new("文件(F)").size(uf), |ui| {
                        if menu_entry(ui, &p, sf, "新建", "Ctrl+N").clicked() {
                            self.request_new();
                            ui.close();
                        }
                        if menu_entry(ui, &p, sf, "打开…", "Ctrl+O").clicked() {
                            self.open_dialog();
                            ui.close();
                        }
                        if menu_entry(ui, &p, sf, "保存", "Ctrl+S").clicked() {
                            self.save();
                            ui.close();
                        }
                        if menu_entry(ui, &p, sf, "另存为…", "").clicked() {
                            self.save_as();
                            ui.close();
                        }
                        ui.separator();
                        let recent_count = self.recent.items().len();
                        ui.menu_button(
                            egui::RichText::new(format!("最近打开 ({recent_count})")).size(sf),
                            |ui| {
                                if recent_count == 0 {
                                    ui.label(egui::RichText::new("暂无记录").size(sf).weak());
                                }
                                for rp in self.recent.items() {
                                    let full = rp
                                        .file_name()
                                        .map(|n| n.to_string_lossy().to_string())
                                        .unwrap_or_else(|| rp.display().to_string());
                                    // 超长文件名仅展示前 10 字符 + ...，完整路径靠 hover
                                    let name = ellipsize(&full, 10);
                                    let label = if rp.exists() {
                                        egui::RichText::new(name).size(sf)
                                    } else {
                                        egui::RichText::new(format!("{name}（已不存在）"))
                                            .size(sf)
                                            .weak()
                                    };
                                    if ui
                                        .button(label)
                                        .on_hover_text(rp.display().to_string())
                                        .clicked()
                                    {
                                        if rp.exists() {
                                            open_recent = Some(rp.clone());
                                        } else {
                                            dead_recent = Some(rp.clone());
                                        }
                                        ui.close();
                                    }
                                }
                                if recent_count > 0 {
                                    ui.separator();
                                    if ui
                                        .button(egui::RichText::new("清除列表").size(sf))
                                        .clicked()
                                    {
                                        clear_recent = true;
                                        ui.close();
                                    }
                                }
                            },
                        );
                        ui.separator();
                        if menu_entry(ui, &p, sf, "退出", "").clicked() {
                            if self.dirty {
                                self.pending = Some(PendingAction::Exit);
                            } else {
                                self.quitting = true;
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                            ui.close();
                        }
                    });
                    ui.menu_button(egui::RichText::new("编辑(E)").size(uf), |ui| {
                        if menu_entry(ui, &p, sf, "查找", "Ctrl+F").clicked() {
                            self.find.open = true;
                            self.find.replace_visible = false;
                            self.find.focus_input = true;
                            ui.close();
                        }
                        if menu_entry(ui, &p, sf, "替换", "Ctrl+H").clicked() {
                            self.find.open = true;
                            self.find.replace_visible = true;
                            self.find.focus_input = true;
                            ui.close();
                        }
                        ui.separator();
                        if menu_entry(ui, &p, sf, "格式化 JSON", "Shift+Alt+F").clicked() {
                            match format_json_in_source(&ctx, &mut self.source) {
                                Ok(_) => {
                                    self.touch();
                                    ctx.request_repaint();
                                }
                                Err(e) => self.error = Some(format!("JSON 格式化失败: {e}")),
                            }
                            ui.close();
                        }
                    });
                    ui.menu_button(egui::RichText::new("视图(V)").size(uf), |ui| {
                        if menu_entry(ui, &p, sf, "放大", "Ctrl+=").clicked() {
                            self.zoom_by(&ctx, 1.1);
                            ui.close();
                        }
                        if menu_entry(ui, &p, sf, "缩小", "Ctrl+-").clicked() {
                            self.zoom_by(&ctx, 1.0 / 1.1);
                            ui.close();
                        }
                        if menu_entry(ui, &p, sf, "重置缩放", "Ctrl+0").clicked() {
                            request_zoom = Some(1.0);
                            ui.close();
                        }
                        ui.separator();
                        let toc_open = self.toc_open;
                        if menu_entry(ui, &p, sf, if toc_open { "隐藏目录" } else { "显示目录" }, "")
                            .clicked()
                        {
                            self.toc_open = !toc_open;
                            ui.close();
                        }
                        if menu_entry(ui, &p, sf, if dark { "浅色主题" } else { "深色主题" }, "")
                            .clicked()
                        {
                            self.toggle_theme(&ctx, dark);
                            ui.close();
                        }
                        ui.separator();
                        if menu_entry(ui, &p, sf, "设置…", "").clicked() {
                            self.settings_open = true;
                            ui.close();
                        }
                    });

                    ui.add_space(10.0);
                    // ── 视图模式：连体分段控件 ──
                    egui::Frame::new()
                        .fill(p.hover)
                        .corner_radius(egui::CornerRadius::same(6))
                        .inner_margin(egui::Margin::symmetric(2, 0))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                if mode_button(ui, &p, "分栏", self.mode == ViewMode::Split).clicked() {
                                    self.set_mode(ViewMode::Split);
                                }
                                if mode_button(ui, &p, "编辑", self.mode == ViewMode::Editor).clicked() {
                                    self.set_mode(ViewMode::Editor);
                                }
                                if mode_button(ui, &p, "预览", self.mode == ViewMode::Preview).clicked() {
                                    self.set_mode(ViewMode::Preview);
                                }
                            });
                        });

                    // ── 右侧：图标开关 + 文件名（缩放比例已在状态栏） ──
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        if icon_button(
                            ui,
                            &p,
                            if dark { Icon::Sun } else { Icon::Moon },
                            false,
                            "切换明暗主题",
                        )
                        .clicked()
                        {
                            self.toggle_theme(&ctx, dark);
                        }
                        if self.mode != ViewMode::Editor {
                            let toc_open = self.toc_open;
                            if icon_button(ui, &p, Icon::Toc, toc_open, "显示/隐藏预览目录")
                                .clicked()
                            {
                                self.toc_open = !toc_open;
                            }
                        }
                        let find_open = self.find.open;
                        if icon_button(ui, &p, Icon::Search, find_open, "查找 (Ctrl+F)").clicked() {
                            if find_open {
                                self.find.close();
                            } else {
                                self.find.open = true;
                                self.find.focus_input = true;
                                self.find.jump_first(&self.source);
                            }
                        }
                        ui.add_space(8.0);
                        if let Some(err) = &self.error {
                            ui.label(egui::RichText::new(err).color(p.error).size(sf))
                                .on_hover_text(err.clone());
                        }
                        if let Some(pp) = &self.path {
                            let name = elide_middle(&self.file_name(), 30);
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(name).color(p.weak_text).size(sf),
                                )
                                .truncate(),
                            )
                            .on_hover_text(pp.display().to_string());
                        }
                    });
                });
            });

        if let Some(z) = request_zoom {
            self.set_zoom(&ctx, z);
        }
        if let Some(pth) = open_recent {
            self.open_path(pth);
        }
        if let Some(pth) = dead_recent {
            // 文件已被移动/删除：提示并从列表中清理
            self.error = Some(format!("文件不存在: {}", pth.display()));
            self.recent.remove(&pth);
        }
        if clear_recent {
            self.recent.clear();
        }

        // ── 底部状态栏（VSCode 蓝条） ────────────────────────────
        egui::Panel::bottom("statusbar")
            .frame(
                egui::Frame::new()
                    .fill(p.status_bg)
                    .inner_margin(egui::Margin::symmetric(12, 4)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let white = p.accent_text;
                    let (dot, _) =
                        ui.allocate_exact_size(egui::vec2(7.0, 7.0), egui::Sense::hover());
                    ui.painter().circle_filled(
                        dot.center(),
                        3.5,
                        if self.dirty {
                            egui::Color32::from_rgb(0xff, 0xd7, 0x66)
                        } else {
                            p.success
                        },
                    );
                    ui.label(
                        egui::RichText::new(if self.dirty { "未保存" } else { "已保存" })
                            .size(sf)
                            .color(white),
                    );
                    ui.separator();
                    let stats = self.stats().to_owned();
                    ui.label(egui::RichText::new(stats).size(sf).color(white));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // 右下角版本标识
                        ui.label(
                            egui::RichText::new(concat!("v", env!("CARGO_PKG_VERSION")))
                                .size(sf)
                                .color(egui::Color32::from_rgba_unmultiplied(255, 255, 255, 190)),
                        )
                        .on_hover_text("Ramble Markdown 版本");
                        ui.separator();
                        let zoom = (ctx.zoom_factor() * 100.0).round() as i32;
                        ui.label(
                            egui::RichText::new(format!(
                                "{} · {zoom}% · Ctrl+F 查找",
                                self.mode_hint()
                            ))
                            .size(sf)
                            .color(white),
                        );
                    });
                });
            });

        // ── 查找 / 替换栏 ───────────────────────────────────────
        if self.find.open {
            egui::Panel::bottom("findbar")
                .frame(
                    egui::Frame::new()
                        .fill(p.panel_bg)
                    .inner_margin(egui::Margin::symmetric(10, 2))
                        .stroke(egui::Stroke::new(1.0, p.border)),
                )
                .show(ui, |ui| {
                    let changed = self.find.ui(ui, &mut self.source, p.error, uf);
                    if changed {
                        self.touch();
                        ctx.request_repaint();
                    }
                });
        }

        // ── 主内容区 ────────────────────────────────────────────
        let jump = self.find.pending_jump;
        let highlight = self.find.highlight;
        match self.mode {
            ViewMode::Split => {
                egui::Panel::left("editor_panel")
                    .resizable(true)
                    .default_size(560.0)
                    .size_range(180.0..=2400.0)
                    .frame(egui::Frame::new().fill(p.editor_bg))
                    .show(ui, |ui| {
                        let forced = self.apply_ed.take();
                        let (y, max, user, changed, jumped, scroll_to) = pane::editor_ui(
                            ui,
                            &mut self.source,
                            forced,
                            &mut self.last_ed_offset,
                            jump,
                            highlight,
                        );
                        if jumped {
                            self.find.pending_jump = None;
                        }
                        if let Some(target) = scroll_to {
                            self.apply_ed = Some(target);
                            ctx.request_repaint();
                        }
                        if changed {
                            self.touch();
                            ctx.request_repaint();
                        }
                        self.ed_max = max;
                        if user {
                            let ratio = if max > 0.0 { y / max } else { 0.0 };
                            self.apply_pv = Some(ratio * self.pv_max);
                        }
                    });
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(p.preview_bg))
                    .show(ui, |ui| {
                        self.toc_panel(ui, &p);
                        let forced = self.apply_pv.take();
                        let res = pane::preview_ui(
                            ui,
                            &mut self.cache,
                            &self.prepared,
                            &self.uri_base,
                            forced,
                            &mut self.last_pv_offset,
                            &self.toc,
                        );
                        self.pv_max = res.max;
                        self.toc_positions = res.heading_y;
                        if res.user {
                            let ratio = if res.max > 0.0 { res.y / res.max } else { 0.0 };
                            self.apply_ed = Some(ratio * self.ed_max);
                        }
                    });
            }
            ViewMode::Editor => {
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(p.editor_bg))
                    .show(ui, |ui| {
                        let forced = self.apply_ed.take();
                        let (_y, _max, _user, changed, jumped, scroll_to) = pane::editor_ui(
                            ui,
                            &mut self.source,
                            forced,
                            &mut self.last_ed_offset,
                            jump,
                            highlight,
                        );
                        if jumped {
                            self.find.pending_jump = None;
                        }
                        if let Some(target) = scroll_to {
                            self.apply_ed = Some(target);
                            ctx.request_repaint();
                        }
                        if changed {
                            self.touch();
                            ctx.request_repaint();
                        }
                    });
            }
            ViewMode::Preview => {
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(p.preview_bg))
                    .show(ui, |ui| {
                        self.toc_panel(ui, &p);
                        let forced = self.apply_pv.take();
                        let res = pane::preview_ui(
                            ui,
                            &mut self.cache,
                            &self.prepared,
                            &self.uri_base,
                            forced,
                            &mut self.last_pv_offset,
                            &self.toc,
                        );
                        self.pv_max = res.max;
                        self.toc_positions = res.heading_y;
                    });
                // 预览独占模式下没有编辑器，查找跳转落到预览：
                // 滚到匹配所在段落（按包含它的标题定位）
                if self.find.pending_jump.is_some() {
                    let byte = self.find.pending_jump_byte.take().unwrap_or(0);
                    self.find.pending_jump = None;
                    let y = self.preview_y_for_offset(byte);
                    self.apply_pv = Some(y);
                    ctx.request_repaint();
                }
            }
        }

        // ── 未保存更改确认对话框 ────────────────────────────────
        if let Some(action) = self.pending.clone() {
            let mut done: Option<Option<bool>> = None;
            // 弹窗期间收回编辑器焦点，避免遮罩后面继续接收键盘输入
            ctx.memory_mut(|m| m.surrender_focus(pane::editor_id()));
            // 半透明遮罩：全屏压暗并吞掉点击（Middle 高于面板层，低于 Foreground 的卡片）
            let screen = ctx.input(|i| i.viewport().inner_rect).unwrap_or_else(|| {
                egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0))
            });
            egui::Area::new(egui::Id::new("md_modal_scrim"))
                .order(egui::Order::Middle)
                .fixed_pos(screen.min)
                .interactable(true)
                .show(&ctx, |ui| {
                    let (rect, _) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
                    let dark = ui.visuals().dark_mode;
                    ui.painter().rect_filled(
                        rect,
                        0.0,
                        egui::Color32::from_black_alpha(if dark { 110 } else { 70 }),
                    );
                });
            // 居中卡片
            egui::Area::new(egui::Id::new("md_modal_card"))
                .order(egui::Order::Foreground)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .interactable(true)
                .show(&ctx, |ui| {
                    egui::Frame::new()
                        .fill(p.toolbar_bg)
                        .stroke(egui::Stroke::new(1.0, p.border))
                        .corner_radius(egui::CornerRadius::same(12))
                        .inner_margin(egui::Margin::same(22))
                        .shadow(ui.style().visuals.window_shadow)
                        .show(ui, |ui| {
                            ui.set_width(430.0);
                            // 标题行：警示圆点 + 标题
                            ui.horizontal(|ui| {
                                let (dot_rect, _) = ui.allocate_exact_size(
                                    egui::vec2(14.0, 22.0),
                                    egui::Sense::hover(),
                                );
                                ui.painter().circle_filled(dot_rect.center(), 4.0, p.error);
                                ui.label(egui::RichText::new("未保存的更改").strong().size(17.0));
                            });
                            ui.add_space(8.0);
                            ui.label(
                                egui::RichText::new("当前文档有未保存的更改，要先保存吗？")
                                    .color(p.weak_text)
                                    .size(14.0),
                            );
                            ui.add_space(16.0);
                            // 细分隔线
                            let (rect, _) = ui.allocate_exact_size(
                                egui::vec2(ui.available_width(), 1.0),
                                egui::Sense::hover(),
                            );
                            ui.painter().line_segment(
                                [rect.left_center(), rect.right_center()],
                                egui::Stroke::new(1.0, p.border),
                            );
                            ui.add_space(14.0);
                            // 按钮行：主操作（保存）在最右，次按钮向左排开
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.add_space(2.0);
                                    let save = ui.add(
                                        egui::Button::new(
                                            egui::RichText::new("保存并继续").color(p.accent_text),
                                        )
                                        .fill(p.accent)
                                        .min_size(egui::vec2(112.0, 34.0)),
                                    );
                                    if save.clicked() {
                                        done = Some(Some(true));
                                    }
                                    ui.add_space(6.0);
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                egui::RichText::new("不保存").color(p.text),
                                            )
                                            .fill(p.hover)
                                            .min_size(egui::vec2(84.0, 34.0)),
                                        )
                                        .clicked()
                                    {
                                        done = Some(Some(false));
                                    }
                                    ui.add_space(6.0);
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                egui::RichText::new("取消").color(p.text),
                                            )
                                            .fill(p.hover)
                                            .min_size(egui::vec2(84.0, 34.0)),
                                        )
                                        .clicked()
                                    {
                                        done = Some(None);
                                    }
                                },
                            );
                        });
                });
            match done {
                Some(Some(true)) => {
                    let saved = self.save();
                    if saved {
                        self.pending = None;
                        if !self.dirty {
                            self.complete_pending(action, &ctx);
                        }
                    }
                }
                Some(Some(false)) => {
                    self.pending = None;
                    self.complete_pending(action, &ctx);
                }
                Some(None) => {
                    self.pending = None;
                }
                None => {}
            }
        }

        // ── 设置面板 ────────────────────────────────────────────
        if self.settings_open {
            let mut close = false;
            let mut reset = false;
            let screen = ctx.input(|i| i.viewport().inner_rect).unwrap_or_else(|| {
                egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0))
            });
            egui::Area::new(egui::Id::new("settings_scrim"))
                .order(egui::Order::Middle)
                .fixed_pos(screen.min)
                .interactable(true)
                .show(&ctx, |ui| {
                    let (rect, resp) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
                    let dark = ui.visuals().dark_mode;
                    ui.painter().rect_filled(
                        rect,
                        0.0,
                        egui::Color32::from_black_alpha(if dark { 110 } else { 70 }),
                    );
                    if resp.clicked() {
                        close = true;
                    }
                });
            egui::Area::new(egui::Id::new("settings_card"))
                .order(egui::Order::Foreground)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .interactable(true)
                .show(&ctx, |ui| {
                    egui::Frame::new()
                        .fill(p.toolbar_bg)
                        .stroke(egui::Stroke::new(1.0, p.border))
                        .corner_radius(egui::CornerRadius::same(12))
                        .inner_margin(egui::Margin::same(16))
                        .shadow(ui.style().visuals.window_shadow)
                        .show(ui, |ui| {
                            // 弹窗内统一紧凑字号，避免滑杆/按钮偏大
                            let st = ui.style_mut();
                            for ts in [
                                egui::TextStyle::Body,
                                egui::TextStyle::Button,
                                egui::TextStyle::Small,
                            ] {
                                st.text_styles.insert(ts, egui::FontId::proportional(uf));
                            }
                            // 全局 VSCode 样式把 inactive.bg_fill 设为透明（按钮 rest 透明），
                            // 而滑杆轨道正是用该色绘制 → 弹窗内局部恢复可见轨道色
                            st.visuals.widgets.inactive.bg_fill =
                                egui::Color32::from_gray(if dark { 0x3a } else { 0xd0 });
                            st.spacing.slider_rail_height = 4.0;
                            ui.set_width(340.0);
                            ui.label(egui::RichText::new("设置").strong().size(15.0));
                            ui.add_space(10.0);
                            ui.label(egui::RichText::new("主题").size(uf).color(p.weak_text));
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                for (choice, label) in [
                                    (ThemeChoice::System, "跟随系统"),
                                    (ThemeChoice::Dark, "深色"),
                                    (ThemeChoice::Light, "浅色"),
                                ] {
                                    if mode_button(ui, &p, label, self.settings.theme == choice)
                                        .clicked()
                                    {
                                        self.set_theme_choice(&ctx, choice);
                                    }
                                }
                            });
                            ui.add_space(10.0);
                            ui.label(egui::RichText::new("界面字号").size(uf).color(p.weak_text));
                            let mut ufs = self.settings.ui_font_size;
                            let r_uf = ui.add(
                                egui::Slider::new(&mut ufs, Settings::UI_FONT_MIN..=Settings::UI_FONT_MAX)
                                    .step_by(0.5)
                                    .trailing_fill(true),
                            );
                            // 拖动结束（或单击轨道）才应用，避免拖动中界面实时变形
                            if (r_uf.drag_stopped() || (r_uf.changed() && !r_uf.dragged()))
                                && ufs != self.settings.ui_font_size
                            {
                                self.settings.ui_font_size = ufs;
                                self.settings.save();
                            }
                            ui.add_space(6.0);
                            ui.label(egui::RichText::new("正文字号").size(uf).color(p.weak_text));
                            let mut tfs = self.settings.text_font_size;
                            let r_tf = ui.add(
                                egui::Slider::new(&mut tfs, Settings::TEXT_FONT_MIN..=Settings::TEXT_FONT_MAX)
                                    .step_by(0.5)
                                    .trailing_fill(true),
                            );
                            if (r_tf.drag_stopped() || (r_tf.changed() && !r_tf.dragged()))
                                && tfs != self.settings.text_font_size
                            {
                                self.settings.text_font_size = tfs;
                                self.settings.save();
                            }
                            ui.add_space(6.0);
                            ui.label(egui::RichText::new("界面缩放").size(uf).color(p.weak_text));
                            // 步进器而非滑块：点一下 ±10%，避免拖动缩放自身形成的反馈回路
                            ui.horizontal(|ui| {
                                if ui.button("−").on_hover_text("缩小 10%").clicked() {
                                    self.set_zoom(&ctx, self.settings.zoom - 0.1);
                                }
                                ui.label(
                                    egui::RichText::new(format!("{:.0}%", self.settings.zoom * 100.0))
                                        .size(uf),
                                );
                                if ui.button("＋").on_hover_text("放大 10%").clicked() {
                                    self.set_zoom(&ctx, self.settings.zoom + 0.1);
                                }
                            });
                            ui.add_space(12.0);
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui
                                    .add(egui::Button::new("关闭").fill(egui::Color32::TRANSPARENT))
                                    .clicked()
                                {
                                    close = true;
                                }
                                ui.add_space(6.0);
                                if ui
                                    .add(
                                        egui::Button::new("恢复默认")
                                            .fill(egui::Color32::TRANSPARENT),
                                    )
                                    .clicked()
                                {
                                    reset = true;
                                }
                            });
                        });
                });
            if reset {
                self.settings = Settings::default();
                self.settings.save();
                self.apply_settings(&ctx);
            }
            if close {
                self.settings_open = false;
            }
        }

        // 只在预览落后或需要把滚动随动写回对侧时再重绘，空闲时不再空转
        if self.needs_prepare || self.apply_ed.is_some() || self.apply_pv.is_some() {
            ctx.request_repaint();
        }
    }
}

/// 长名称中间省略，保留头尾，避免标题栏 / 工具栏被超长文件名撑爆。
fn elide_middle(s: &str, max_chars: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max_chars {
        return s.to_owned();
    }
    let keep = max_chars.saturating_sub(1);
    let head = keep.div_ceil(2);
    let tail = keep - head;
    let mut out: String = chars[..head].iter().collect();
    out.push('…');
    out.extend(chars[chars.len() - tail..].iter());
    out
}

/// 超过 max 个字符时截断为前 max 字符 + "..."
fn ellipsize(s: &str, max: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max {
        return s.to_owned();
    }
    let mut out: String = chars[..max].iter().collect();
    out.push_str("...");
    out
}

/// 分段控件内的模式按钮：rest 透明、选中 accent 填充（VSCode 风格，不用描边）
fn mode_button(
    ui: &mut egui::Ui,
    p: &theme::Palette,
    label: &str,
    selected: bool,
) -> egui::Response {
    // 显式用 Button 字号（=界面字号），与菜单触发「文件/编辑/视图」一致
    let sz = egui::TextStyle::Button.resolve(ui.style()).size;
    ui.add(
        egui::Button::new(
            egui::RichText::new(label)
                .size(sz)
                .color(if selected { p.accent } else { p.text }),
        )
        .fill(if selected {
            p.accent_soft
        } else {
            egui::Color32::TRANSPARENT
        })
        .stroke(egui::Stroke::NONE)
        .min_size(egui::vec2(38.0, 16.0)),
    )
}

/// 菜单条目：左对齐文字 + 右对齐快捷键，hover 浅底，整行可点击
fn menu_entry(
    ui: &mut egui::Ui,
    p: &theme::Palette,
    size: f32,
    label: &str,
    shortcut: &str,
) -> egui::Response {
    // 显式传入字号（界面字号-1），不依赖弹窗 style 快照，保证随界面字号联动
    let font = egui::FontId::proportional(size);
    let sfont = egui::FontId::proportional(size);
    let lw = ui.fonts_mut(|f| f.layout_no_wrap(label.to_owned(), font.clone(), p.text).size().x);
    let sw = if shortcut.is_empty() {
        0.0
    } else {
        ui.fonts_mut(|f| f.layout_no_wrap(shortcut.to_owned(), sfont.clone(), p.weak_text).size().x)
    };
    let gap = if shortcut.is_empty() { 0.0 } else { 24.0 };
    let width = (8.0 + lw + gap + sw + 8.0).ceil();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, 20.0), egui::Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, 4.0, p.hover);
    }
    ui.painter().text(
        rect.left_center() + egui::vec2(8.0, 0.0),
        egui::Align2::LEFT_CENTER,
        label,
        font.clone(),
        p.text,
    );
    if !shortcut.is_empty() {
        ui.painter().text(
            rect.right_center() - egui::vec2(8.0, 0.0),
            egui::Align2::RIGHT_CENTER,
            shortcut,
            sfont.clone(),
            p.weak_text,
        );
    }
    resp
}

/// 从内嵌 PNG 解码出窗口图标（任务栏 / Alt+Tab 使用）。
fn window_icon() -> Option<egui::IconData> {
    let img = image::load_from_memory(include_bytes!("../assets/icon256.png"))
        .ok()?
        .to_rgba8();
    let (width, height) = img.dimensions();
    Some(egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    })
}

/// 从编辑器提取 JSON 并格式化后写回 source。
/// 提取优先级：选区 → 光标所在行 → 光标所在 ```json 围栏 → 整个文档。
/// 成功后把光标移到格式化区域的开头（文本已变化，旧的选区偏移会失真）。
fn format_json_in_source(ctx: &egui::Context, source: &mut String) -> Result<(), String> {
    let id = pane::editor_id();
    let state = egui::text_edit::TextEditState::load(ctx, id);
    let char_range = state.as_ref().and_then(|s| s.cursor.char_range());

    // CCursorRange 的 index 是 CharIndex（字符偏移），需要转成字节偏移才能切片 String
    let candidates: Vec<(usize, usize)> = match char_range {
        Some(range) if range.primary.index != range.secondary.index => {
            // 有选区：只格式化选区
            let lo = range.primary.index.min(range.secondary.index);
            let hi = range.primary.index.max(range.secondary.index);
            vec![(char_to_byte(source, lo), char_to_byte(source, hi))]
        }
        Some(range) => {
            // 无选区：依次尝试 当前行 → json 围栏 → 整个文档
            let pos = char_to_byte(source, range.primary.index);
            let line_start = source[..pos].rfind('\n').map(|p| p + 1).unwrap_or(0);
            let line_end = source[pos..].find('\n').map(|p| pos + p).unwrap_or(source.len());
            let mut spans = vec![(line_start, line_end)];
            if let Some((fs, fe)) = json_fence_span(source, pos) {
                spans.push((fs, fe));
            }
            spans.push((0, source.len()));
            spans
        }
        None => vec![(0, source.len())],
    };

    for (start, end) in candidates {
        if try_format_span(source, start, end) {
            // 光标放到格式化区域开头，避免旧偏移在新文本里指错位置
            if let Some(mut st) = state {
                let start_char = source[..start].chars().count();
                let ccursor = egui::text::CCursor::new(start_char);
                st.cursor
                    .set_char_range(Some(egui::text_selection::CCursorRange::one(ccursor)));
                egui::text_edit::TextEditState::store(st, ctx, id);
            }
            return Ok(());
        }
    }
    Err("未找到可格式化的 JSON（已尝试：选区 / 当前行 / json 围栏 / 整个文档）".to_string())
}

/// 尝试格式化 source 的一个字节区间；成功则原地替换并返回 true
fn try_format_span(source: &mut String, start: usize, end: usize) -> bool {
    if end <= start {
        return false;
    }
    let original = &source[start..end];
    if original.trim().is_empty() {
        return false;
    }
    match format_json_string(original) {
        Ok(formatted) => {
            source.replace_range(start..end, &formatted);
            true
        }
        Err(_) => false,
    }
}

/// 光标所在的 ```json 围栏的内容字节范围（不含围栏行本身）。
/// 语言标记为 `json` 或留空都视为候选；未闭合的围栏取到文末。
fn json_fence_span(source: &str, cursor: usize) -> Option<(usize, usize)> {
    let mut pos = 0usize;
    // (语言, 开围栏行起点, 内容起点)
    let mut open: Option<(String, usize, usize)> = None;
    for line in source.split_inclusive('\n') {
        let line_start = pos;
        let line_end = pos + line.len();
        let t = line.trim();
        if t.starts_with("```") || t.starts_with("~~~") {
            if let Some((lang, fence_line, content_start)) = open.take() {
                // 闭围栏：光标位于两道围栏行之间（含）即视为围栏内
                if (lang == "json" || lang.is_empty())
                    && cursor >= fence_line
                    && cursor <= line_start
                {
                    return Some((content_start, line_start));
                }
            } else {
                let lang = t.trim_start_matches(['`', '~']).trim().to_lowercase();
                open = Some((lang, line_start, line_end));
            }
        }
        pos = line_end;
    }
    // 未闭合围栏（正在输入中）：光标在其后即取到文末
    if let Some((lang, fence_line, content_start)) = open {
        if (lang == "json" || lang.is_empty()) && cursor >= fence_line {
            return Some((content_start, source.len()));
        }
    }
    None
}

/// 字符偏移 → 字节偏移（遍历 char_indices 直到匹配的字符位置）
fn char_to_byte(s: &str, char_index: egui::text::CharIndex) -> usize {
    let target = char_index.0;
    let mut count = 0;
    for (byte, _) in s.char_indices() {
        if count == target {
            return byte;
        }
        count += 1;
    }
    s.len()
}

/// 解析并格式化 JSON 字符串
fn format_json_string(input: &str) -> Result<String, String> {
    let value: serde_json::Value = serde_json::from_str(input)
        .map_err(|e| format!("解析失败: {e}"))?;
    serde_json::to_string_pretty(&value)
        .map_err(|e| format!("输出失败: {e}"))
}

fn main() -> eframe::Result {
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([1280.0, 820.0])
        .with_min_inner_size([720.0, 480.0]);
    if let Some(icon) = window_icon() {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "Ramble Markdown",
        options,
        Box::new(|cc| {
            theme::load_cjk_fonts(&cc.egui_ctx);
            cc.egui_ctx
                .add_image_loader(Arc::new(svg_loader::SvgMimeLoader::new()));
            Ok(Box::new(RambleApp::new()))
        }),
    )
}
