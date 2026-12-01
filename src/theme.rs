use gpui::{Rgba, rgb};

pub fn bg() -> Rgba {
    rgb(0x1a1a1c)
}
pub fn card() -> Rgba {
    rgb(0x2a2a2c)
}
pub fn border() -> Rgba {
    rgb(0x3a3a3c)
}
pub fn text() -> Rgba {
    rgb(0xf5f5f7)
}
pub fn muted() -> Rgba {
    rgb(0x8e8e93)
}
pub fn accent() -> Rgba {
    rgb(0x0a84ff)
}
pub fn link() -> Rgba {
    rgb(0x64d2ff)
}
pub fn danger() -> Rgba {
    rgb(0xff453a)
}
pub fn ok() -> Rgba {
    rgb(0x30d158)
}
pub fn field() -> Rgba {
    rgb(0x3a3a3c)
}
pub fn bar() -> Rgba {
    rgb(0x141416)
}

pub fn provider_color(name: &str) -> Rgba {
    match name {
        "DeepL" => rgb(0x0f2b46),
        "OpenAI" => rgb(0x10a37f),
        "LibreTranslate" => rgb(0xe85d04),
        "Google" => rgb(0x4285f4),
        "Youdao" => rgb(0xe31c23),
        "Dictionary" => rgb(0x007aff),
        _ => rgb(0x636366),
    }
}

pub const POPUP_WIDTH: f32 = 400.0;
pub const POPUP_HEIGHT: f32 = 580.0;
/// ~5 lines of `text_sm` (0.875rem × φ line-height at 16px rem).
pub const RESULT_BODY_MAX_H: f32 = 115.0;
pub const QUERY_TEXT_BASE: f32 = 20.0;
pub const QUERY_TEXT_COMPACT: f32 = 18.0;
pub const QUERY_TEXT_DENSE: f32 = 15.0;
pub const RESULT_TEXT_BASE: f32 = 14.0;
pub const RESULT_TEXT_COMPACT: f32 = 12.0;
pub const RESULT_TEXT_DENSE: f32 = 11.0;
pub const SETTINGS_WIDTH: f32 = 760.0;
pub const SETTINGS_HEIGHT: f32 = 560.0;
pub const SETTINGS_SIDEBAR: f32 = 168.0;
