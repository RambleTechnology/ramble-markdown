//! 用户设置与持久化
//!
//! 存储位置：`%APPDATA%\ramble-markdown\settings.json`，获取不到 APPDATA 时
//! 退化为 exe 所在目录（与 recent.txt 同目录）。改动即时落盘，重启保留。
//! 不引入 serde derive：直接用 serde_json::Value 读写，字段缺失时回退默认值。
//!
//! 字号分两类：
//! - `ui_font_size`：界面（顶部工具栏、二级菜单、底部状态栏、查找栏）
//! - `text_font_size`：正文（编辑区、预览区、目录）

use std::path::PathBuf;

/// 主题选择（三态）
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ThemeChoice {
    /// 跟随系统
    System,
    Dark,
    Light,
}

/// 用户设置
#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub theme: ThemeChoice,
    /// 界面字号（工具栏 / 菜单 / 状态栏）
    pub ui_font_size: f32,
    /// 正文字号（编辑 / 预览 / 目录）
    pub text_font_size: f32,
    /// 默认界面缩放（0.5–2.0）
    pub zoom: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeChoice::System,
            ui_font_size: 11.0,
            text_font_size: 13.5,
            zoom: 1.0,
        }
    }
}

impl Settings {
    /// 界面字号范围
    pub const UI_FONT_MIN: f32 = 9.0;
    pub const UI_FONT_MAX: f32 = 14.0;
    /// 正文字号范围
    pub const TEXT_FONT_MIN: f32 = 12.0;
    pub const TEXT_FONT_MAX: f32 = 22.0;
    /// 界面缩放范围（滑块上限 200%）
    pub const ZOOM_MIN: f32 = 0.5;
    pub const ZOOM_MAX: f32 = 2.0;

    /// 结合系统深浅解析出实际是否深色
    pub fn resolved_dark(&self, system_dark: bool) -> bool {
        match self.theme {
            ThemeChoice::System => system_dark,
            ThemeChoice::Dark => true,
            ThemeChoice::Light => false,
        }
    }

    /// 收敛到合法范围（加载外部文件时防脏数据）
    pub fn clamped(mut self) -> Self {
        self.ui_font_size = self.ui_font_size.clamp(Self::UI_FONT_MIN, Self::UI_FONT_MAX);
        self.text_font_size = self.text_font_size.clamp(Self::TEXT_FONT_MIN, Self::TEXT_FONT_MAX);
        self.zoom = self.zoom.clamp(Self::ZOOM_MIN, Self::ZOOM_MAX);
        self
    }

    pub fn load() -> Self {
        let Some(file) = config_file() else {
            return Self::default();
        };
        let Ok(text) = std::fs::read_to_string(file) else {
            return Self::default();
        };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
            return Self::default();
        };
        let theme = match v.get("theme").and_then(|t| t.as_str()) {
            Some("dark") => ThemeChoice::Dark,
            Some("light") => ThemeChoice::Light,
            _ => ThemeChoice::System,
        };
        let d = Self::default();
        let num = |key: &str, fallback: f32| {
            v.get(key).and_then(|x| x.as_f64()).unwrap_or(fallback as f64) as f32
        };
        // 兼容旧版单字号字段 font_size → 归入正文字号
        let text_fs = num("text_font_size", num("font_size", d.text_font_size));
        Self {
            theme,
            ui_font_size: num("ui_font_size", d.ui_font_size),
            text_font_size: text_fs,
            zoom: num("zoom", d.zoom),
        }
        .clamped()
    }

    pub fn save(&self) {
        let Some(file) = config_file() else { return };
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let theme = match self.theme {
            ThemeChoice::System => "system",
            ThemeChoice::Dark => "dark",
            ThemeChoice::Light => "light",
        };
        let v = serde_json::json!({
            "theme": theme,
            "ui_font_size": self.ui_font_size,
            "text_font_size": self.text_font_size,
            "zoom": self.zoom,
        });
        let _ = std::fs::write(file, serde_json::to_string_pretty(&v).unwrap_or_default());
    }
}

fn config_file() -> Option<PathBuf> {
    if let Some(appdata) = std::env::var_os("APPDATA") {
        return Some(PathBuf::from(appdata).join("ramble-markdown").join("settings.json"));
    }
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join("settings.json")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_system_and_sane_ranges() {
        let s = Settings::default();
        assert_eq!(s.theme, ThemeChoice::System);
        assert!(s.ui_font_size >= Settings::UI_FONT_MIN && s.ui_font_size <= Settings::UI_FONT_MAX);
        assert!(s.text_font_size >= Settings::TEXT_FONT_MIN && s.text_font_size <= Settings::TEXT_FONT_MAX);
        assert!(s.zoom >= Settings::ZOOM_MIN && s.zoom <= Settings::ZOOM_MAX);
    }

    #[test]
    fn resolved_dark_follows_choice() {
        let mut s = Settings::default();
        s.theme = ThemeChoice::System;
        assert!(s.resolved_dark(true));
        assert!(!s.resolved_dark(false));
        s.theme = ThemeChoice::Dark;
        assert!(s.resolved_dark(false));
        s.theme = ThemeChoice::Light;
        assert!(!s.resolved_dark(true));
    }

    #[test]
    fn clamped_bounds_dirty_values() {
        let s = Settings {
            theme: ThemeChoice::Dark,
            ui_font_size: 99.0,
            text_font_size: 99.0,
            zoom: 0.01,
        }
        .clamped();
        assert_eq!(s.ui_font_size, Settings::UI_FONT_MAX);
        assert_eq!(s.text_font_size, Settings::TEXT_FONT_MAX);
        assert_eq!(s.zoom, Settings::ZOOM_MIN);
    }

    #[test]
    fn zoom_max_is_two() {
        assert_eq!(Settings::ZOOM_MAX, 2.0);
    }
}