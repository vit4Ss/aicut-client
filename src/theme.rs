//! Design tokens from the approved Pixso v2 design (aicut-design/tools/kit2.py `THEMES`).
//! Only `accent` marks selection and the primary action; everything else is neutral grey.

use gpui::{rgb, rgba, Rgba};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeMode {
    Dark,
    Light,
}

#[derive(Clone, Copy, Debug)]
#[allow(dead_code)] // tokens used by screens that land in later versions
pub struct Theme {
    pub mode: ThemeMode,
    pub bg: Rgba,
    pub chrome: Rgba,
    pub panel: Rgba,
    pub raised: Rgba,
    pub raised2: Rgba,
    /// Soft highlight laid over things under the pointer (fades in, see ui::HoverFx).
    pub hover_tint: Rgba,
    pub line: Rgba,
    /// Primary text.
    pub text: Rgba,
    /// Secondary text (labels, supporting info). ≥ 4.5:1 on every surface.
    pub text2: Rgba,
    /// Tertiary text (timecodes, hints, placeholders). ≥ 4.5:1 on every surface incl. control fills.
    pub text3: Rgba,
    pub accent: Rgba,
    pub accent_soft: Rgba,
    pub on_accent: Rgba,
    pub green: Rgba,
    pub amber: Rgba,
    pub amber_soft: Rgba,
    /// Video preview stage.
    pub stage: Rgba,
    /// Modal surfaces.
    pub pop_bg: Rgba,
    pub pop_ctl: Rgba,
    pub pop_line: Rgba,
    pub dim: Rgba,
    /// AICut logo tile (brand colour, never used for buttons).
    pub brand: Rgba,
}

impl Theme {
    pub fn dark() -> Self {
        Self {
            mode: ThemeMode::Dark,
            bg: rgb(0x131313),
            chrome: rgb(0x0e0e0e),
            panel: rgb(0x1a1a1a),
            raised: rgb(0x232323),
            raised2: rgb(0x2c2c2c),
            hover_tint: gpui::rgba(0xffffff1a),
            line: rgb(0x272727),
            text: rgb(0xf2f2f2),
            text2: rgb(0xb5b5b5),
            text3: rgb(0x949494),
            accent: rgb(0x3b7cf6),
            accent_soft: rgba(0x3b7cf629),
            on_accent: rgb(0xffffff),
            green: rgb(0x3dbe7a),
            amber: rgb(0xe8a23a),
            amber_soft: rgba(0xe8a23a0f),
            stage: rgb(0x0a0a0a),
            pop_bg: rgb(0x1e1e1e),
            pop_ctl: rgb(0x2c2c2c),
            pop_line: rgba(0xffffff14),
            dim: rgba(0x00000094),
            brand: rgb(0xf5691e),
        }
    }

    pub fn light() -> Self {
        Self {
            mode: ThemeMode::Light,
            bg: rgb(0xf5f5f4),
            chrome: rgb(0xffffff),
            panel: rgb(0xffffff),
            raised: rgb(0xf0f0ef),
            raised2: rgb(0xe6e6e4),
            hover_tint: gpui::rgba(0x00000012),
            line: rgb(0xe5e5e3),
            text: rgb(0x191919),
            text2: rgb(0x4d4d4d),
            text3: rgb(0x666666),
            accent: rgb(0x2563eb),
            accent_soft: rgba(0x2563eb17),
            on_accent: rgb(0xffffff),
            green: rgb(0x1f9d5c),
            amber: rgb(0xc27c0e),
            amber_soft: rgba(0xc27c0e14),
            stage: rgb(0x161616),
            pop_bg: rgb(0xffffff),
            pop_ctl: rgb(0xf0f0ef),
            pop_line: rgb(0xe5e5e3),
            dim: rgba(0x14141461),
            brand: rgb(0xf5691e),
        }
    }

    pub fn of(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Dark => Self::dark(),
            ThemeMode::Light => Self::light(),
        }
    }
}

/// UI font. Windows ships Microsoft YaHei UI; Linux dev builds fall back to Noto Sans CJK.
pub fn ui_font() -> &'static str {
    if cfg!(target_os = "windows") {
        "Microsoft YaHei UI"
    } else {
        "Noto Sans CJK SC"
    }
}
