//! 用户设置与持久化
//!
//! 存储位置：`%APPDATA%\ramble-markdown\settings.json`，获取不到 APPDATA 时
//! 退化为 exe 所在目录（与 recent.txt 同目录）。改动即时落盘，重启保留。
//! 不引入 serde derive：直接用 serde_json::Value 读写，字段缺失时回退默认值。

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
    /// 正文字号（编辑区 Monospace 与预览 Body 的基准）
    pub font_size: f32,
    /// 默认界面缩放（0.5–3.0）
    pub zoom: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeChoice::System,
            font_size: 13.5,
            zoom: 1.0,
        }
    }
}

impl Settings {
    /// 字号 / 缩放的合法范围
    pub const FONT_MIN: f32 = 12.0;
    pub const FONT_MAX: f32 = 22.0;
    pub const ZOOM_MIN: f32 = 0.5;
    pub const ZOOM_MAX: f32 = 3.0;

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
        self.font_size = self.font_size.clamp(Self::FONT_MIN, Self::FONT_MAX);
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
        Self {
            theme,
            font_size: v.get("font_size").and_then(|x| x.as_f64()).unwrap_or(d.font_size as f64) as f32,
            zoom: v.get("zoom").and_then(|x| x.as_f64()).unwrap_or(d.zoom as f64) as f32,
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
            "font_size": self.font_size,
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
        assert!(s.font_size >= Settings::FONT_MIN && s.font_size <= Settings::FONT_MAX);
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
            font_size: 99.0,
            zoom: 0.01,
        }
        .clamped();
        assert_eq!(s.font_size, Settings::FONT_MAX);
        assert_eq!(s.zoom, Settings::ZOOM_MIN);
    }
}