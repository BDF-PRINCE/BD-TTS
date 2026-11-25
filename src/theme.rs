//! Theme tokens: every colour the UI may use lives in [`Theme`].
//!
//! Widgets never hardcode colours; they read from the theme stored in the app
//! state and pass it into the helpers in [`crate::ui::widgets`].

use eframe::egui::{self, Color32, CornerRadius, Stroke};
use serde::{Deserialize, Serialize};

/// Spacing scale, in points. Every gap in the UI comes from these values.
pub const SPACE_1: f32 = 4.0;
pub const SPACE_2: f32 = 8.0;
pub const SPACE_3: f32 = 12.0;
pub const SPACE_4: f32 = 16.0;
pub const SPACE_5: f32 = 20.0;

/// Corner radii: controls are 8, cards are 12.
pub const RADIUS_CONTROL: u8 = 8;
pub const RADIUS_CARD: u8 = 12;
/// Card inner padding: deliberate but not airy. Cards sit inside a page that
/// already has its own margin, so 12 pt on each side is enough separation.
pub const CARD_PADDING: i8 = 12;
/// Outer padding of the content column.
pub const PAGE_PADDING: i8 = 16;
/// Height of a control row. 40 pt keeps buttons comfortable at every scale.
pub const CONTROL_HEIGHT: f32 = 40.0;
/// Height of every page header (sidebar and content alike), so the two
/// dividers that close them sit on exactly the same y.
pub const HEADER_HEIGHT: f32 = 64.0;

/// Type scale, in points.
pub const TEXT_BODY: f32 = 14.0;
pub const TEXT_SECONDARY: f32 = 12.5;
pub const TEXT_SECTION: f32 = 16.0;
pub const TEXT_PAGE_TITLE: f32 = 22.0;
/// The editor is the UI font at 15.5 with 1.5 line spacing.
pub const TEXT_EDITOR: f32 = 15.5;
pub const EDITOR_LINE_HEIGHT: f32 = 1.5;

/// The 13 selectable palettes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum ThemeId {
    Light,
    #[default]
    Dark,
    Sepia,
    Dracula,
    Catppuccin,
    Nord,
    Gruvbox,
    Everforest,
    SolarizedDark,
    TokyoNight,
    RosePine,
    OneDark,
    Monokai,
}

impl ThemeId {
    pub const ALL: [ThemeId; 13] = [
        ThemeId::Light,
        ThemeId::Dark,
        ThemeId::Sepia,
        ThemeId::Dracula,
        ThemeId::Catppuccin,
        ThemeId::Nord,
        ThemeId::Gruvbox,
        ThemeId::Everforest,
        ThemeId::SolarizedDark,
        ThemeId::TokyoNight,
        ThemeId::RosePine,
        ThemeId::OneDark,
        ThemeId::Monokai,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ThemeId::Light => "Light",
            ThemeId::Dark => "Dark",
            ThemeId::Sepia => "Sepia",
            ThemeId::Dracula => "Dracula",
            ThemeId::Catppuccin => "Catppuccin",
            ThemeId::Nord => "Nord",
            ThemeId::Gruvbox => "Gruvbox",
            ThemeId::Everforest => "Everforest",
            ThemeId::SolarizedDark => "Solarized Dark",
            ThemeId::TokyoNight => "Tokyo Night",
            ThemeId::RosePine => "Rosé Pine",
            ThemeId::OneDark => "One Dark",
            ThemeId::Monokai => "Monokai",
        }
    }

    /// Palette for this theme, with the user accent override applied.
    pub fn theme(self, accent: Option<Color32>) -> Theme {
        let mut t = palette(self);
        if let Some(accent) = accent {
            t.set_accent(accent, t.is_dark);
        }
        t
    }
}

/// Every colour the interface uses. Flat, restrained, no gradients.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Theme {
    pub bg_primary: Color32,
    pub bg_secondary: Color32,
    pub bg_tertiary: Color32,
    pub bg_sidebar: Color32,
    pub card_bg: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub accent_contrast: Color32,
    pub border: Color32,
    pub danger: Color32,
    pub ok: Color32,
    pub warn: Color32,
    /// "Working" state: the blue dot while the engine generates audio.
    pub info: Color32,

    // Derived tokens: filled in by [`palette`] from the base colours above.
    /// Hover fill for surfaces, nav items and inputs.
    pub surface_hover: Color32,
    /// Labels and quiet secondary information.
    pub text_muted: Color32,
    /// Empty-state text inside the editor.
    pub placeholder: Color32,
    /// Tinted accent background: the active nav pill and selected segments.
    pub accent_bg: Color32,
    /// Filled primary button.
    pub accent_solid: Color32,
    /// Label colour on top of [`Theme::accent_solid`].
    pub accent_solid_text: Color32,
    /// The accent, nudged until it reads on the accent tint (nav labels, icons).
    pub accent_text: Color32,

    pub is_dark: bool,
}

/// Base for the palette literals: the derived tokens are overwritten by
/// [`palette`], so they only need a value here to keep the literals short.
const PLACEHOLDER: Theme = Theme {
    bg_primary: Color32::BLACK,
    bg_secondary: Color32::BLACK,
    bg_tertiary: Color32::BLACK,
    bg_sidebar: Color32::BLACK,
    card_bg: Color32::BLACK,
    text_primary: Color32::BLACK,
    text_secondary: Color32::BLACK,
    accent: Color32::BLACK,
    accent_hover: Color32::BLACK,
    accent_contrast: Color32::BLACK,
    border: Color32::BLACK,
    danger: Color32::BLACK,
    ok: Color32::BLACK,
    warn: Color32::BLACK,
    info: Color32::BLACK,
    surface_hover: Color32::BLACK,
    text_muted: Color32::BLACK,
    placeholder: Color32::BLACK,
    accent_bg: Color32::BLACK,
    accent_solid: Color32::BLACK,
    accent_solid_text: Color32::BLACK,
    accent_text: Color32::BLACK,
    is_dark: true,
};

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

impl Theme {
    /// Replaces the accent, deriving every dependent token from it.
    ///
    /// `accent_bg`, `accent_solid` and `accent_solid_text` are re-derived too,
    /// so an override never leaves a second, older accent on screen: the nav
    /// pill, the switch, the selected segment and the primary button all stay
    /// one colour.
    pub fn set_accent(&mut self, accent: Color32, is_dark: bool) {
        self.accent = accent;
        // 15% toward black on light themes, white on dark themes.
        let toward = if is_dark {
            Color32::WHITE
        } else {
            Color32::BLACK
        };
        self.accent_hover = mix(accent, toward, 0.15);
        self.accent_contrast = best_contrast(accent, self.bg_primary);
        self.accent_bg = mix(accent, self.bg_primary, if is_dark { 0.86 } else { 0.90 });
        self.accent_solid = accent;
        self.accent_solid_text = best_contrast(accent, self.bg_primary);
        self.accent_text = readable_on(accent, self.accent_bg, is_dark);
    }
}

/// Linear blend: `t` of `b` into `a`.
pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let f = |x: u8, y: u8| {
        (x as f32 + (y as f32 - x as f32) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
}

/// WCAG relative luminance.
pub fn relative_luminance(c: Color32) -> f32 {
    fn channel(v: u8) -> f32 {
        let s = v as f32 / 255.0;
        if s <= 0.039_28 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    }
    0.2126 * channel(c.r()) + 0.7152 * channel(c.g()) + 0.0722 * channel(c.b())
}

/// WCAG contrast ratio between two opaque colours.
pub fn contrast_ratio(a: Color32, b: Color32) -> f32 {
    let (la, lb) = (relative_luminance(a), relative_luminance(b));
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// Black or white, whichever reads better on `bg`.
pub fn best_contrast(bg: Color32, _hint: Color32) -> Color32 {
    if contrast_ratio(bg, Color32::WHITE) >= contrast_ratio(bg, Color32::BLACK) {
        Color32::WHITE
    } else {
        Color32::BLACK
    }
}

/// The named accents offered in Settings, as `(name, RGB)`.
///
/// The list is short and spread around the hue wheel; the test below rejects
/// near-duplicates, so no two chips read as the same colour. "Theme default"
/// (the palette accent) is shown separately and is not repeated here.
pub const ACCENTS: [(&str, [u8; 3]); 9] = [
    ("Teal", [0x14, 0xB8, 0xA6]),
    ("Sky", [0x38, 0xBD, 0xF8]),
    ("Indigo", [0x63, 0x66, 0xF1]),
    ("Violet", [0xA7, 0x8B, 0xFA]),
    ("Rose", [0xF4, 0x72, 0xB6]),
    ("Crimson", [0xE1, 0x1D, 0x48]),
    ("Amber", [0xF5, 0x9E, 0x0B]),
    ("Lime", [0x84, 0xCC, 0x16]),
    ("Slate", [0x94, 0xA3, 0xB8]),
];

/// Rough perceptual distance between two RGB colours (the "redmean" metric),
/// used by the test that keeps the accent swatches distinguishable.
#[cfg(test)]
fn color_distance(a: [u8; 3], b: [u8; 3]) -> f32 {
    let mean_red = (a[0] as f32 + b[0] as f32) / 2.0;
    let dr = a[0] as f32 - b[0] as f32;
    let dg = a[1] as f32 - b[1] as f32;
    let db = a[2] as f32 - b[2] as f32;
    ((2.0 + mean_red / 256.0) * dr * dr
        + 4.0 * dg * dg
        + (2.0 + (255.0 - mean_red) / 256.0) * db * db)
        .sqrt()
}

fn palette(id: ThemeId) -> Theme {
    let mut theme = raw_palette(id);
    theme.accent_contrast = best_contrast(theme.accent, theme.bg_primary);
    theme.surface_hover = if theme.is_dark {
        mix(theme.card_bg, Color32::WHITE, 0.05)
    } else {
        mix(theme.card_bg, Color32::BLACK, 0.04)
    };
    // Muted text is one quiet step below secondary, but never below AA on a
    // card: palettes that cannot afford the step keep the secondary colour.
    let muted = mix(theme.text_secondary, theme.bg_primary, 0.12);
    theme.text_muted = if contrast_ratio(muted, theme.card_bg) >= 4.6 {
        muted
    } else {
        theme.text_secondary
    };
    theme.placeholder = mix(theme.text_muted, theme.bg_primary, 0.18);
    // A quiet tint, but far enough from the page colour that the accent label
    // drawn on it still clears 4.5:1 on every palette.
    theme.accent_bg = mix(theme.accent, theme.bg_primary, 0.86);
    theme.accent_solid = theme.accent;
    theme.accent_solid_text = best_contrast(theme.accent_solid, theme.bg_primary);
    // One blue for the "working" status dot, lightened on dark palettes.
    theme.info = if theme.is_dark {
        rgb(0x60, 0xA5, 0xFA)
    } else {
        rgb(0x25, 0x63, 0xEB)
    };
    if id == ThemeId::Dark {
        // The design tokens for the default look: charcoal surfaces, one
        // restrained electric blue, high-contrast text, muted supporting text.
        // The other palettes derive these from their own accent instead.
        // Neutral charcoal: no blue tint in any of the three surface steps.
        theme.text_muted = rgb(0x8F, 0x8F, 0x8F);
        theme.placeholder = rgb(0x79, 0x79, 0x79);
        theme.surface_hover = rgb(0x33, 0x33, 0x33);
        theme.accent_bg = rgb(0x24, 0x2B, 0x38);
        theme.accent_solid = rgb(0x4C, 0x8D, 0xFF);
        theme.accent_solid_text = rgb(0x06, 0x0F, 0x20);
    }
    theme.accent_text = readable_on(theme.accent, theme.accent_bg, theme.is_dark);
    // State dots and state text have to stay visible on the card surface: icons
    // and borders need 3:1, error text needs the full 4.5:1.
    theme.ok = at_least(theme.ok, theme.card_bg, theme.is_dark, 3.0);
    theme.warn = at_least(theme.warn, theme.card_bg, theme.is_dark, 3.0);
    theme.info = at_least(theme.info, theme.card_bg, theme.is_dark, 3.0);
    theme.danger = at_least(theme.danger, theme.card_bg, theme.is_dark, 4.5);
    theme
}

/// `fg`, lightened (on dark themes) or darkened (on light ones) until it clears
/// 4.5:1 against `bg`.
///
/// The nav pill is an accent tint, and on a few palettes the raw accent is too
/// close to it; this keeps one accent hue while staying readable.
pub fn readable_on(fg: Color32, bg: Color32, is_dark: bool) -> Color32 {
    at_least(fg, bg, is_dark, 4.5)
}

/// `fg`, nudged toward the light (on dark themes) or the dark (on light ones)
/// until it reaches `min_ratio` against `bg`.
pub fn at_least(fg: Color32, bg: Color32, is_dark: bool, min_ratio: f32) -> Color32 {
    let toward = if is_dark {
        Color32::WHITE
    } else {
        Color32::BLACK
    };
    let mut out = fg;
    for step in 1..=20 {
        if contrast_ratio(out, bg) >= min_ratio {
            return out;
        }
        out = mix(fg, toward, step as f32 * 0.05);
    }
    out
}

fn raw_palette(id: ThemeId) -> Theme {
    match id {
        ThemeId::Light => Theme {
            bg_primary: rgb(0xFF, 0xFF, 0xFF),
            bg_secondary: rgb(0xF4, 0xF5, 0xF7),
            bg_tertiary: rgb(0xE9, 0xEB, 0xEF),
            bg_sidebar: rgb(0xF7, 0xF8, 0xFA),
            card_bg: rgb(0xFA, 0xFB, 0xFC),
            text_primary: rgb(0x14, 0x16, 0x1A),
            text_secondary: rgb(0x51, 0x58, 0x63),
            accent: rgb(0x1F, 0x5F, 0xB8),
            accent_hover: rgb(0x1A, 0x51, 0x9C),
            accent_contrast: Color32::WHITE,
            border: rgb(0x8B, 0x93, 0x9F),
            danger: rgb(0xB4, 0x1D, 0x1D),
            ok: rgb(0x1B, 0x74, 0x3E),
            warn: rgb(0x8A, 0x5A, 0x00),
            is_dark: false,
            ..PLACEHOLDER
        },
        ThemeId::Dark => Theme {
            // 0.2.0: neutral charcoal. Page, sidebar and card are three clearly
            // distinct steps, and no step carries a blue tint.
            bg_primary: rgb(0x1E, 0x1E, 0x1E),
            bg_secondary: rgb(0x23, 0x23, 0x23),
            bg_tertiary: rgb(0x2F, 0x2F, 0x2F),
            bg_sidebar: rgb(0x19, 0x19, 0x19),
            card_bg: rgb(0x27, 0x27, 0x27),
            text_primary: rgb(0xE8, 0xE8, 0xE8),
            text_secondary: rgb(0xA8, 0xA8, 0xA8),
            accent: rgb(0x4C, 0x8D, 0xFF),
            accent_hover: rgb(0x6B, 0xA1, 0xFF),
            accent_contrast: rgb(0x05, 0x0B, 0x18),
            // White at 9 % over the card surface (0x272727) is about 0x373737.
            border: rgb(0x37, 0x37, 0x37),
            danger: rgb(0xF8, 0x71, 0x71),
            ok: rgb(0x3D, 0xD5, 0x98),
            warn: rgb(0xFB, 0xBF, 0x24),
            is_dark: true,
            ..PLACEHOLDER
        },
        ThemeId::Sepia => Theme {
            bg_primary: rgb(0xF6, 0xED, 0xDD),
            bg_secondary: rgb(0xEF, 0xE3, 0xCE),
            bg_tertiary: rgb(0xE5, 0xD6, 0xBC),
            bg_sidebar: rgb(0xF1, 0xE7, 0xD5),
            card_bg: rgb(0xF2, 0xE8, 0xD6),
            text_primary: rgb(0x3B, 0x2E, 0x1F),
            text_secondary: rgb(0x64, 0x53, 0x3D),
            accent: rgb(0x8A, 0x4B, 0x1E),
            accent_hover: rgb(0x75, 0x40, 0x19),
            accent_contrast: Color32::WHITE,
            border: rgb(0x9A, 0x88, 0x6E),
            danger: rgb(0x92, 0x1F, 0x14),
            ok: rgb(0x1D, 0x66, 0x36),
            warn: rgb(0x7A, 0x51, 0x00),
            is_dark: false,
            ..PLACEHOLDER
        },
        ThemeId::Dracula => Theme {
            bg_primary: rgb(0x28, 0x2A, 0x36),
            bg_secondary: rgb(0x21, 0x22, 0x2C),
            bg_tertiary: rgb(0x34, 0x37, 0x46),
            bg_sidebar: rgb(0x1E, 0x1F, 0x29),
            card_bg: rgb(0x30, 0x32, 0x40),
            text_primary: rgb(0xF8, 0xF8, 0xF2),
            text_secondary: rgb(0xB8, 0xBD, 0xD4),
            accent: rgb(0xBD, 0x93, 0xF9),
            accent_hover: rgb(0xC9, 0xA9, 0xFA),
            accent_contrast: rgb(0x1B, 0x1C, 0x25),
            border: rgb(0x62, 0x68, 0x84),
            danger: rgb(0xFF, 0x85, 0x85),
            ok: rgb(0x69, 0xE0, 0x9C),
            warn: rgb(0xF1, 0xFA, 0x8C),
            is_dark: true,
            ..PLACEHOLDER
        },
        ThemeId::Catppuccin => Theme {
            bg_primary: rgb(0x1E, 0x1E, 0x2E),
            bg_secondary: rgb(0x18, 0x18, 0x25),
            bg_tertiary: rgb(0x31, 0x32, 0x44),
            bg_sidebar: rgb(0x11, 0x11, 0x1B),
            card_bg: rgb(0x30, 0x30, 0x46),
            text_primary: rgb(0xCD, 0xD6, 0xF4),
            text_secondary: rgb(0xA6, 0xAD, 0xC8),
            accent: rgb(0x89, 0xB4, 0xFA),
            accent_hover: rgb(0x9F, 0xC3, 0xFB),
            accent_contrast: rgb(0x11, 0x11, 0x1B),
            border: rgb(0x58, 0x5B, 0x70),
            danger: rgb(0xF3, 0x8B, 0xA8),
            ok: rgb(0xA6, 0xE3, 0xA1),
            warn: rgb(0xF9, 0xE2, 0xAF),
            is_dark: true,
            ..PLACEHOLDER
        },
        ThemeId::Nord => Theme {
            bg_primary: rgb(0x2E, 0x34, 0x40),
            bg_secondary: rgb(0x29, 0x2E, 0x39),
            bg_tertiary: rgb(0x3B, 0x42, 0x52),
            bg_sidebar: rgb(0x27, 0x2C, 0x36),
            card_bg: rgb(0x3B, 0x42, 0x52),
            text_primary: rgb(0xEC, 0xEF, 0xF4),
            text_secondary: rgb(0xC2, 0xCB, 0xD8),
            accent: rgb(0x88, 0xC0, 0xD0),
            accent_hover: rgb(0x9E, 0xCB, 0xD9),
            accent_contrast: rgb(0x2E, 0x34, 0x40),
            border: rgb(0x60, 0x6C, 0x82),
            danger: rgb(0xE0, 0x8A, 0x8A),
            ok: rgb(0xA3, 0xBE, 0x8C),
            warn: rgb(0xEB, 0xCB, 0x8B),
            is_dark: true,
            ..PLACEHOLDER
        },
        ThemeId::Gruvbox => Theme {
            bg_primary: rgb(0x28, 0x28, 0x28),
            bg_secondary: rgb(0x1D, 0x20, 0x21),
            bg_tertiary: rgb(0x3C, 0x38, 0x36),
            bg_sidebar: rgb(0x1B, 0x1B, 0x1B),
            card_bg: rgb(0x32, 0x30, 0x2F),
            text_primary: rgb(0xEB, 0xDB, 0xB2),
            text_secondary: rgb(0xBD, 0xAE, 0x93),
            accent: rgb(0xFA, 0xBD, 0x2F),
            accent_hover: rgb(0xFB, 0xC9, 0x55),
            accent_contrast: rgb(0x1B, 0x1B, 0x1B),
            border: rgb(0x7C, 0x6F, 0x64),
            danger: rgb(0xFB, 0x49, 0x34),
            ok: rgb(0xB8, 0xBB, 0x26),
            warn: rgb(0xFA, 0xBD, 0x2F),
            is_dark: true,
            ..PLACEHOLDER
        },
        ThemeId::Everforest => Theme {
            bg_primary: rgb(0x2D, 0x35, 0x39),
            bg_secondary: rgb(0x27, 0x2E, 0x33),
            bg_tertiary: rgb(0x3A, 0x43, 0x47),
            bg_sidebar: rgb(0x23, 0x2A, 0x2E),
            card_bg: rgb(0x33, 0x3C, 0x40),
            text_primary: rgb(0xD3, 0xC6, 0xAA),
            text_secondary: rgb(0xB3, 0xA9, 0x95),
            accent: rgb(0xA7, 0xC0, 0x80),
            accent_hover: rgb(0xB7, 0xCB, 0x96),
            accent_contrast: rgb(0x23, 0x2A, 0x2E),
            border: rgb(0x6E, 0x77, 0x6F),
            danger: rgb(0xE6, 0x7E, 0x80),
            ok: rgb(0xA7, 0xC0, 0x80),
            warn: rgb(0xDB, 0xBC, 0x7F),
            is_dark: true,
            ..PLACEHOLDER
        },
        ThemeId::SolarizedDark => Theme {
            bg_primary: rgb(0x00, 0x2B, 0x36),
            bg_secondary: rgb(0x00, 0x24, 0x2D),
            bg_tertiary: rgb(0x07, 0x36, 0x42),
            bg_sidebar: rgb(0x00, 0x21, 0x2A),
            card_bg: rgb(0x0A, 0x36, 0x42),
            text_primary: rgb(0xEE, 0xE8, 0xD5),
            text_secondary: rgb(0x93, 0xA1, 0xA1),
            accent: rgb(0x2A, 0xA1, 0x98),
            accent_hover: rgb(0x3D, 0xB5, 0xAC),
            accent_contrast: rgb(0x00, 0x21, 0x2A),
            border: rgb(0x58, 0x6E, 0x75),
            danger: rgb(0xDC, 0x32, 0x2F),
            ok: rgb(0x85, 0x99, 0x00),
            warn: rgb(0xB5, 0x89, 0x00),
            is_dark: true,
            ..PLACEHOLDER
        },
        ThemeId::TokyoNight => Theme {
            bg_primary: rgb(0x1A, 0x1B, 0x26),
            bg_secondary: rgb(0x16, 0x16, 0x1E),
            bg_tertiary: rgb(0x29, 0x2E, 0x42),
            bg_sidebar: rgb(0x14, 0x14, 0x1C),
            card_bg: rgb(0x24, 0x28, 0x3A),
            text_primary: rgb(0xC8, 0xD3, 0xF5),
            text_secondary: rgb(0x9A, 0xA5, 0xCE),
            accent: rgb(0x7A, 0xA2, 0xF7),
            accent_hover: rgb(0x95, 0xB5, 0xF9),
            accent_contrast: rgb(0x14, 0x14, 0x1C),
            border: rgb(0x53, 0x5C, 0x7E),
            danger: rgb(0xF7, 0x76, 0x8E),
            ok: rgb(0x9E, 0xCE, 0x6A),
            warn: rgb(0xE0, 0xAF, 0x68),
            is_dark: true,
            ..PLACEHOLDER
        },
        ThemeId::RosePine => Theme {
            bg_primary: rgb(0x19, 0x17, 0x24),
            bg_secondary: rgb(0x1F, 0x1D, 0x2B),
            bg_tertiary: rgb(0x26, 0x23, 0x3A),
            bg_sidebar: rgb(0x15, 0x13, 0x1F),
            card_bg: rgb(0x1F, 0x1D, 0x2B),
            text_primary: rgb(0xE0, 0xDE, 0xF4),
            text_secondary: rgb(0xB2, 0xAF, 0xC6),
            accent: rgb(0xEB, 0xBC, 0xBA),
            accent_hover: rgb(0xEF, 0xC9, 0xC7),
            accent_contrast: rgb(0x19, 0x17, 0x24),
            border: rgb(0x6E, 0x6A, 0x86),
            danger: rgb(0xEB, 0x6F, 0x92),
            ok: rgb(0x9C, 0xCF, 0xD8),
            warn: rgb(0xF6, 0xC1, 0x77),
            is_dark: true,
            ..PLACEHOLDER
        },
        ThemeId::OneDark => Theme {
            bg_primary: rgb(0x28, 0x2C, 0x34),
            bg_secondary: rgb(0x21, 0x25, 0x2B),
            bg_tertiary: rgb(0x33, 0x38, 0x42),
            bg_sidebar: rgb(0x1E, 0x22, 0x27),
            card_bg: rgb(0x2C, 0x31, 0x3A),
            text_primary: rgb(0xDC, 0xDF, 0xE4),
            text_secondary: rgb(0xAB, 0xB2, 0xBF),
            accent: rgb(0x61, 0xAF, 0xEF),
            accent_hover: rgb(0x7C, 0xBC, 0xF2),
            accent_contrast: rgb(0x1E, 0x22, 0x27),
            border: rgb(0x5C, 0x63, 0x70),
            danger: rgb(0xE0, 0x6C, 0x75),
            ok: rgb(0x98, 0xC3, 0x79),
            warn: rgb(0xE5, 0xC0, 0x7B),
            is_dark: true,
            ..PLACEHOLDER
        },
        ThemeId::Monokai => Theme {
            bg_primary: rgb(0x27, 0x28, 0x22),
            bg_secondary: rgb(0x1E, 0x1F, 0x1C),
            bg_tertiary: rgb(0x34, 0x35, 0x2D),
            bg_sidebar: rgb(0x1B, 0x1C, 0x19),
            card_bg: rgb(0x2E, 0x2F, 0x28),
            text_primary: rgb(0xF8, 0xF8, 0xF2),
            text_secondary: rgb(0xC0, 0xC0, 0xB4),
            accent: rgb(0xA6, 0xE2, 0x2E),
            accent_hover: rgb(0xB5, 0xE8, 0x57),
            accent_contrast: rgb(0x1B, 0x1C, 0x19),
            border: rgb(0x71, 0x72, 0x66),
            danger: rgb(0xF9, 0x26, 0x72),
            ok: rgb(0xA6, 0xE2, 0x2E),
            warn: rgb(0xFD, 0x97, 0x1F),
            is_dark: true,
            ..PLACEHOLDER
        },
    }
}

/// Maps a [`Theme`] onto egui's `Visuals` and `Style`.
pub fn apply_theme(ctx: &egui::Context, t: &Theme) {
    let visuals = visuals(t);
    ctx.all_styles_mut(|style| {
        style.visuals = visuals.clone();
        style.spacing.item_spacing = egui::vec2(SPACE_2, SPACE_2);
        style.spacing.button_padding = egui::vec2(SPACE_3, SPACE_2);
        style.spacing.interact_size.y = CONTROL_HEIGHT;
        style.spacing.slider_rail_height = 4.0;
        // Solid, never floating: the bar takes layout space, so it can never
        // sit on top of text, a counter or a card border.
        style.spacing.scroll.bar_width = 10.0;
        style.spacing.scroll.bar_inner_margin = 8.0;
        style.spacing.scroll.floating = false;
        style.text_styles = text_styles();
    });
}

/// Muted scroll-bar handles for one page.
///
/// egui paints a solid bar's handle from the widget visuals, so the thumb
/// colour is set here: secondary text at 45 % alpha, 80 % while hovered or
/// dragged, 10 px wide, over the page background instead of a white track.
/// Nothing else reads these three slots.
pub fn scroll_handles(ui: &mut egui::Ui, t: &Theme) {
    let visuals = &mut ui.style_mut().visuals.widgets;
    let idle = t.text_secondary.gamma_multiply(0.45);
    let hot = t.text_secondary.gamma_multiply(0.8);
    visuals.inactive.bg_fill = idle;
    visuals.hovered.bg_fill = hot;
    visuals.active.bg_fill = hot;
    ui.style_mut().spacing.scroll.bar_width = 10.0;
}

/// Family names registered by `app::install_fonts`.
pub const FONT_MEDIUM: &str = "bd-medium";
pub const FONT_BOLD: &str = "bd-bold";
pub const FONT_SERIF: &str = "bd-serif";

/// Inter, 400.
pub fn font_regular(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Proportional)
}

/// Inter, 500 — navigation and buttons.
pub fn font_medium(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name(FONT_MEDIUM.into()))
}

/// Playfair Display, 700 — the wordmark and the empty-state hint.
pub fn font_serif(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name(FONT_SERIF.into()))
}

pub fn text_styles() -> std::collections::BTreeMap<egui::TextStyle, egui::FontId> {
    use egui::TextStyle;
    let mut map = std::collections::BTreeMap::new();
    map.insert(TextStyle::Heading, font_medium(TEXT_SECTION));
    map.insert(TextStyle::Body, font_regular(TEXT_BODY));
    map.insert(TextStyle::Button, font_medium(TEXT_BODY));
    map.insert(TextStyle::Small, font_regular(TEXT_SECONDARY));
    map.insert(TextStyle::Monospace, egui::FontId::monospace(13.0));
    map
}

fn visuals(t: &Theme) -> egui::Visuals {
    let mut v = if t.is_dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    v.dark_mode = t.is_dark;
    // Each widget carries an explicit theme colour. A global override would
    // flatten muted labels, links and error text back to one colour, which is
    // why switching palettes could look half-applied.
    v.override_text_color = None;
    v.panel_fill = t.bg_primary;
    v.window_fill = t.bg_secondary;
    v.extreme_bg_color = t.bg_secondary;
    v.faint_bg_color = t.bg_tertiary;
    v.code_bg_color = t.bg_tertiary;
    v.window_stroke = Stroke::new(1.0, t.border);
    // Text selection and the filled part of a slider share this token.
    v.selection.bg_fill = t.accent;
    v.selection.stroke = Stroke::new(1.0, t.accent_contrast);
    v.slider_trailing_fill = true;
    v.handle_shape = egui::style::HandleShape::Circle;
    v.hyperlink_color = t.accent;
    v.warn_fg_color = t.warn;
    v.error_fg_color = t.danger;
    v.faint_bg_color = t.bg_tertiary;
    v.extreme_bg_color = t.card_bg;
    v.text_cursor.stroke = Stroke::new(1.5, t.text_primary);

    let radius = CornerRadius::same(RADIUS_CONTROL);
    let border = Stroke::new(1.0, t.border);

    v.widgets.noninteractive.bg_fill = t.bg_secondary;
    v.widgets.noninteractive.weak_bg_fill = t.bg_secondary;
    v.widgets.noninteractive.bg_stroke = border;
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, t.text_primary);
    v.widgets.noninteractive.corner_radius = radius;

    v.widgets.inactive.bg_fill = t.card_bg;
    v.widgets.inactive.weak_bg_fill = t.card_bg;
    v.widgets.inactive.bg_stroke = border;
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, t.text_primary);
    v.widgets.inactive.corner_radius = radius;

    v.widgets.hovered.bg_fill = t.surface_hover;
    v.widgets.hovered.weak_bg_fill = t.surface_hover;
    v.widgets.hovered.bg_stroke = border;
    v.widgets.hovered.fg_stroke = Stroke::new(1.0, t.text_primary);
    v.widgets.hovered.corner_radius = radius;

    v.widgets.active.bg_fill = t.surface_hover;
    v.widgets.active.weak_bg_fill = t.surface_hover;
    v.widgets.active.bg_stroke = Stroke::new(1.0, t.accent);
    v.widgets.active.fg_stroke = Stroke::new(1.0, t.text_primary);
    v.widgets.active.corner_radius = radius;

    v.widgets.open.bg_fill = t.card_bg;
    v.widgets.open.weak_bg_fill = t.card_bg;
    v.widgets.open.bg_stroke = border;
    v.widgets.open.fg_stroke = Stroke::new(1.0, t.text_primary);
    v.widgets.open.corner_radius = radius;

    v.window_corner_radius = CornerRadius::same(RADIUS_CARD);
    v.menu_corner_radius = CornerRadius::same(RADIUS_CARD);
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn surfaces(t: &Theme) -> [(&'static str, Color32); 4] {
        [
            ("bg_primary", t.bg_primary),
            ("bg_secondary", t.bg_secondary),
            ("bg_sidebar", t.bg_sidebar),
            ("card_bg", t.card_bg),
        ]
    }

    #[test]
    fn text_on_surfaces_meets_aa() {
        for id in ThemeId::ALL {
            let t = palette(id);
            for (name, bg) in surfaces(&t) {
                for (label, fg) in [
                    ("text_primary", t.text_primary),
                    ("text_secondary", t.text_secondary),
                ] {
                    let ratio = contrast_ratio(fg, bg);
                    assert!(
                        ratio >= 4.5,
                        "{}: {} on {} is {:.2}:1 (need 4.5)",
                        id.label(),
                        label,
                        name,
                        ratio
                    );
                }
            }
        }
    }

    #[test]
    fn accent_border_and_states_meet_aa_large() {
        for id in ThemeId::ALL {
            let t = palette(id);
            for (name, bg) in surfaces(&t) {
                let ratio = contrast_ratio(t.accent, bg);
                assert!(
                    ratio >= 3.0,
                    "{}: accent on {} is {:.2}:1 (need 3)",
                    id.label(),
                    name,
                    ratio
                );
                // Hairlines are deliberately subtle in this design, so they
                // only have to be a different tone from every surface they
                // cross — not a contrast-bound one.
                assert!(
                    t.border != bg,
                    "{}: border is invisible on {}",
                    id.label(),
                    name
                );
            }
            // Muted labels still have to be readable body text.
            let muted = contrast_ratio(t.text_muted, t.bg_primary);
            assert!(
                muted >= 4.0,
                "{}: text_muted on bg_primary is {:.2}:1 (need 4)",
                id.label(),
                muted
            );
            assert!(
                contrast_ratio(t.accent_solid_text, t.accent_solid) >= 4.0,
                "{}: accent_solid_text on accent_solid is {:.2}:1 (need 4)",
                id.label(),
                contrast_ratio(t.accent_solid_text, t.accent_solid)
            );
            assert!(
                t.accent_bg != t.bg_primary,
                "{}: accent_bg must differ from the page background",
                id.label()
            );
            // State colours are used as small text/dots on the primary surface.
            for (label, fg) in [
                ("danger", t.danger),
                ("ok", t.ok),
                ("warn", t.warn),
                ("info", t.info),
            ] {
                let ratio = contrast_ratio(fg, t.bg_primary);
                assert!(
                    ratio >= 3.0,
                    "{}: {} on bg_primary is {:.2}:1 (need 3)",
                    id.label(),
                    label,
                    ratio
                );
            }
            // Label text drawn on top of an accent-filled button.
            let ratio = contrast_ratio(t.accent_contrast, t.accent);
            assert!(
                ratio >= 4.0,
                "{}: accent_contrast on accent is {:.2}:1 (need 4)",
                id.label(),
                ratio
            );
        }
    }

    #[test]
    fn accent_override_derives_hover_and_contrast() {
        let mut t = ThemeId::Dark.theme(None);
        assert_eq!(t.accent, palette(ThemeId::Dark).accent);
        t.set_accent(Color32::from_rgb(0xE0, 0x30, 0x60), true);
        assert_eq!(t.accent, Color32::from_rgb(0xE0, 0x30, 0x60));
        // Black or white, whichever has the higher ratio against the accent.
        let black = contrast_ratio(t.accent, Color32::BLACK);
        let white = contrast_ratio(t.accent, Color32::WHITE);
        let expected = if white >= black {
            Color32::WHITE
        } else {
            Color32::BLACK
        };
        assert_eq!(t.accent_contrast, expected);
        assert!(contrast_ratio(t.accent, t.accent_contrast) >= 4.5);
        let hover = t.accent_hover;
        assert!(relative_luminance(hover) > relative_luminance(t.accent));

        let light = ThemeId::Light.theme(Some(Color32::from_rgb(0x30, 0x30, 0x30)));
        assert!(relative_luminance(light.accent_hover) < relative_luminance(light.accent));
        assert_eq!(light.accent_contrast, Color32::WHITE);
    }

    #[test]
    fn applying_a_theme_replaces_every_relevant_visual() {
        let ctx = egui::Context::default();
        apply_theme(&ctx, &ThemeId::Dark.theme(None));
        apply_theme(
            &ctx,
            &ThemeId::Light.theme(Some(Color32::from_rgb(0xE0, 0x30, 0x60))),
        );
        let style = ctx.style_of(egui::Theme::Light);
        let visual = &style.visuals;
        let light = ThemeId::Light.theme(Some(Color32::from_rgb(0xE0, 0x30, 0x60)));
        assert_eq!(visual.panel_fill, light.bg_primary);
        assert_eq!(visual.window_fill, light.bg_secondary);
        assert_eq!(visual.hyperlink_color, light.accent);
        assert_eq!(visual.selection.bg_fill, light.accent);
        assert_eq!(visual.widgets.inactive.fg_stroke.color, light.text_primary);
        assert!(
            visual.override_text_color.is_none(),
            "a global text override would hide the theme's muted and danger colours"
        );
    }

    #[test]
    fn contrast_math_matches_wcag() {
        assert!((contrast_ratio(Color32::WHITE, Color32::BLACK) - 21.0).abs() < 0.01);
        assert!((contrast_ratio(Color32::WHITE, Color32::WHITE) - 1.0).abs() < 0.001);
        // 0x767676 on white is the canonical 4.54:1 example.
        let grey = Color32::from_rgb(0x76, 0x76, 0x76);
        assert!((contrast_ratio(grey, Color32::WHITE) - 4.54).abs() < 0.05);
    }

    /// The three surfaces the layout stacks must be three distinct steps: page,
    /// sidebar and card. Two equal colours would read as one flat sheet.
    #[test]
    fn page_sidebar_and_card_are_distinct_steps() {
        for id in ThemeId::ALL {
            let t = palette(id);
            assert_ne!(
                t.bg_primary,
                t.bg_sidebar,
                "{}: page and sidebar",
                id.label()
            );
            assert_ne!(t.card_bg, t.bg_primary, "{}: card and page", id.label());
            assert_ne!(t.card_bg, t.bg_sidebar, "{}: card and sidebar", id.label());
        }
    }

    /// Text on the card surface, text on the page, muted text on both, and the
    /// label of a disabled button (muted on card) all have to stay readable.
    #[test]
    fn text_and_disabled_labels_on_every_surface_meet_aa() {
        for id in ThemeId::ALL {
            let t = palette(id);
            for (name, bg) in [
                ("card", t.card_bg),
                ("page", t.bg_primary),
                ("sidebar", t.bg_sidebar),
            ] {
                for (label, fg) in [
                    ("text_primary", t.text_primary),
                    ("text_secondary", t.text_secondary),
                    ("text_muted", t.text_muted),
                ] {
                    let ratio = contrast_ratio(fg, bg);
                    assert!(
                        ratio >= 4.5,
                        "{}: {} on {} is {:.2}:1 (need 4.5)",
                        id.label(),
                        label,
                        name,
                        ratio
                    );
                }
            }
            // A disabled primary button keeps the muted label on the card fill.
            let disabled = contrast_ratio(t.text_muted, t.card_bg);
            assert!(
                disabled >= 4.5,
                "{}: disabled button text is {:.2}:1 (need 4.5)",
                id.label(),
                disabled
            );
            // Placeholder text sits in the editor at 15.5 px: large-text AA.
            let placeholder = contrast_ratio(t.placeholder, t.card_bg);
            assert!(
                placeholder >= 3.0,
                "{}: placeholder on card is {:.2}:1 (need 3)",
                id.label(),
                placeholder
            );
        }
    }

    /// The active nav item is an accent tint with accent text; the tint has to
    /// keep the label readable, and the status dots have to stay visible on it.
    #[test]
    fn nav_tint_and_status_dots_pass_contrast() {
        for id in ThemeId::ALL {
            let t = palette(id);
            let label = contrast_ratio(t.accent_text, t.accent_bg);
            assert!(
                label >= 4.5,
                "{}: accent text on the accent tint is {:.2}:1 (need 4.5)",
                id.label(),
                label
            );
            // Error text uses the danger colour on the card and is text, not an
            // icon, so it has to clear the full AA ratio.
            let danger_text = contrast_ratio(t.danger, t.card_bg);
            assert!(
                danger_text >= 4.5,
                "{}: error text on the card is {:.2}:1 (need 4.5)",
                id.label(),
                danger_text
            );
            for (name, dot) in [
                ("ok", t.ok),
                ("warn", t.warn),
                ("info", t.info),
                ("danger", t.danger),
                ("idle", t.text_muted),
            ] {
                let ratio = contrast_ratio(dot, t.card_bg);
                assert!(
                    ratio >= 3.0,
                    "{}: {} dot on the card is {:.2}:1 (need 3)",
                    id.label(),
                    name,
                    ratio
                );
            }
        }
    }

    #[test]
    fn accent_choices_are_visually_distinct() {
        for (index, (name, colour)) in ACCENTS.iter().enumerate() {
            for (other, other_colour) in ACCENTS.iter().skip(index + 1) {
                let distance = color_distance(*colour, *other_colour);
                assert!(
                    distance >= 60.0,
                    "{name} and {other} are nearly the same colour ({distance:.0})"
                );
            }
        }
    }
}
