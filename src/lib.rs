//! 岛仔：Windows 顶部「灵动岛」。
//!
//! - `app` / `pages`：与平台无关的界面与动效（外壳与录制器共用）
//! - `anim` / `paint` / `shape` / `theme`：弹簧、矢量绘制、面板轮廓、配色字体
//! - `model` / `lyrics` / `smtc` / `icons`：数据、歌词、系统媒体、文件图标
//! - `native` / `tray`：仅 Windows 的窗口区域、命中穿透与托盘
//! - `touch`：触摸手势（纵向拖动展开、左右滑动翻页）

// egui 的尺寸/描边 API 接收 f32，上游界面代码沿用 f64 字面量（如 `Stroke::new(1.5, …)`），
// Rust 1.100 起报 future-incompatible（未来会变硬错误）。彻底修法是给字面量加 `_f32`，
// 这里先压住，避免每次合并后都被同一类噪音淹没。
#![allow(float_literal_f32_fallback)]

#[cfg(any(feature="sdk-js",feature="sdk-wasm"))]
#[path="../spike/mod.rs"]
pub mod sdk_spike;
pub mod display_layout;
pub mod taskbar_lane;
pub mod clock_zone;
mod timezones;
pub mod follow_display;
pub mod diagnostics_tool;
pub mod rtl_text;
mod mail_privacy;
#[cfg(windows)]
mod plugin_notice;
#[cfg(windows)]
mod plugin_notice_settings;
#[cfg(windows)]
mod plugin_notice_ui;
#[cfg(all(windows, feature = "sdk-js"))]
mod codex_live_ui;
pub mod poll_clock;
pub mod resources;
pub mod anim;
pub mod oled_shift;
pub mod app;
mod hover_navigation;
#[cfg(windows)]
pub mod mcp;
pub mod messenger;
mod message_light;
pub mod child_process;
#[cfg(all(windows, feature = "sdk-js"))]
pub mod christmas_desktop;
mod settings_window;
pub mod bt;
mod bluetooth_ui;
pub mod calendar;
mod calendar_ui;
mod local_calendar;
mod lunar_calendar;
mod calendar_editor;
pub mod glass;
mod animated_skin;
pub mod skin_paint;
pub mod icons;
pub mod input;
pub mod touch;
pub mod lyrics;
#[cfg(feature="sdk-js")]
mod lyrics_style;
#[cfg(feature="sdk-js")]
pub(crate) mod music_bar;
pub(crate) mod meeting_link;
pub mod office;
mod weather_skin;
pub mod mail;
pub mod microsoft_oauth;
pub mod mail_format;
mod mail_reader;
pub mod mail_manage;
mod mail_manage_ui;
pub mod clipboard;
#[cfg(windows)]
mod shelf_smart;
#[cfg(windows)]
pub use shelf_smart::run_shelf_reader;
pub mod side_dock;
mod task_picker;
pub mod model;
pub mod locale;
pub mod renderer;
#[cfg(all(windows, feature = "sdk-material"))]
pub mod material;
pub mod otp;
pub mod twofa;
mod twofa_ui;
pub mod quota;
#[cfg(feature = "sdk-js")]
mod quota_plugin;
#[cfg(feature = "sdk-js")]
mod plugin_canvas;
#[cfg(feature = "sdk-js")]
mod plugin_canvas_ui;
#[cfg(feature = "sdk-js")]
mod plugin_setting_catalog;
#[cfg(feature = "sdk-js")]
mod plugin_status;
#[cfg(feature = "sdk-js")]
mod plugin_status_ui;
mod quota_ui;
pub mod weather;
mod weather_ui;
mod time_island;
mod weather_source_ui;
mod qweather;
mod pages;
#[cfg(windows)]
mod shelf_tools;
mod extras;
mod pet;
mod pet_expressions;
mod bar_layout;
pub mod performance;
mod performance_ui;
mod resident_settings;
mod resident_date;
mod avoidance;
mod focus_bar;
#[cfg(windows)]
pub mod backdrop;
#[cfg(windows)]
pub mod composition;
#[cfg(windows)]
pub mod layered;
#[cfg(windows)]
pub mod system;
pub mod paint;
pub mod shape;
mod fluid;
pub mod smtc;
pub mod music_volume;
mod music_launcher;
pub mod theme;
pub mod settings_theme;
mod updates;
mod supporters;
#[cfg(windows)]
pub use updates::record_install_size;

#[cfg(windows)]
pub mod native;
#[cfg(windows)]
mod window_bounds;
#[cfg(windows)]
mod crop_front_buffer;
#[cfg(windows)]
pub mod wechat;
#[cfg(windows)]
pub mod tray;

#[cfg(test)]
mod ui_tests;
#[cfg(test)]
#[path = "bin/daozai-record/raster.rs"]
mod preview_raster;
mod settings_search_focus;
