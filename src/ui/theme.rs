use std::sync::atomic::{AtomicU8, Ordering};

use gpui::{AnyElement, IntoElement, ParentElement, Rgba, Styled, div, px, rgb, rgba};

/// Built-in eye-friendly gentle themes (3 light + 3 dark).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ThemeId {
    SoftPaper = 0,
    SageMist = 1,
    ClassicLight = 2,
    NordMist = 3,
    WarmDusk = 4,
    ClassicDark = 5,
}

impl ThemeId {
    pub const ALL: [ThemeId; 6] = [
        ThemeId::SoftPaper,
        ThemeId::SageMist,
        ThemeId::ClassicLight,
        ThemeId::NordMist,
        ThemeId::WarmDusk,
        ThemeId::ClassicDark,
    ];

    pub fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::SoftPaper,
            1 => Self::SageMist,
            2 => Self::ClassicLight,
            3 => Self::NordMist,
            4 => Self::WarmDusk,
            _ => Self::ClassicDark,
        }
    }

    pub fn id_str(self) -> &'static str {
        match self {
            Self::SoftPaper => "soft-paper",
            Self::SageMist => "sage-mist",
            Self::ClassicLight => "classic-light",
            Self::NordMist => "nord-mist",
            Self::WarmDusk => "warm-dusk",
            Self::ClassicDark => "classic-dark",
        }
    }

    pub fn from_id_str(s: &str) -> Option<Self> {
        match s {
            "soft-paper" => Some(Self::SoftPaper),
            "sage-mist" => Some(Self::SageMist),
            "classic-light" => Some(Self::ClassicLight),
            "nord-mist" => Some(Self::NordMist),
            "warm-dusk" => Some(Self::WarmDusk),
            "classic-dark" => Some(Self::ClassicDark),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::SoftPaper => "柔纸浅色 (暖白护眼)",
            Self::SageMist => "青瓷护眼 (柔绿舒缓)",
            Self::ClassicLight => "清澈浅色 (极简白)",
            Self::NordMist => "暮色柔灰 (低对比蓝灰)",
            Self::WarmDusk => "暖棕护眼 (低蓝光夜读)",
            Self::ClassicDark => "深邃暗夜 (经典深色)",
        }
    }

    pub fn is_light(self) -> bool {
        matches!(self, Self::SoftPaper | Self::SageMist | Self::ClassicLight)
    }

    pub fn swatch_bg(self) -> Rgba {
        palette_for(self).bg_base
    }

    pub fn swatch_accent(self) -> Rgba {
        palette_for(self).accent
    }
}

static ACTIVE_THEME: AtomicU8 = AtomicU8::new(ThemeId::NordMist as u8);

pub fn set_theme(theme: ThemeId) {
    ACTIVE_THEME.store(theme as u8, Ordering::Relaxed);
}

pub fn current_theme() -> ThemeId {
    ThemeId::from_u8(ACTIVE_THEME.load(Ordering::Relaxed))
}

pub fn is_light_mode() -> bool {
    current_theme().is_light()
}

#[derive(Clone, Copy)]
struct Palette {
    bg_base: Rgba,
    bg_sidebar: Rgba,
    bg_card: Rgba,
    bg_content: Rgba,
    bg_gutter: Rgba,
    bg_input: Rgba,
    bg_hunk_bar: Rgba,
    bg_hover: Rgba,
    bg_selected: Rgba,
    bg_selected_muted: Rgba,
    bg_backdrop: Rgba,
    scrollbar_track: Rgba,
    scrollbar_thumb: Rgba,
    border: Rgba,
    border_subtle: Rgba,
    text_primary: Rgba,
    text_muted: Rgba,
    text_subtle: Rgba,
    accent: Rgba,
    accent_fg: Rgba,
    accent_soft: Rgba,
    success: Rgba,
    success_soft: Rgba,
    warning: Rgba,
    warning_soft: Rgba,
    error: Rgba,
    error_soft: Rgba,
    diff_add_bg: Rgba,
    diff_del_bg: Rgba,
    diff_sel_bg: Rgba,
    syn_keyword: Rgba,
    syn_string: Rgba,
    syn_comment: Rgba,
    syn_number: Rgba,
    syn_type: Rgba,
    syn_macro: Rgba,
}

fn palette_for(id: ThemeId) -> Palette {
    match id {
        // 1. 柔纸浅色 — Warm ivory paper, zero glare
        ThemeId::SoftPaper => Palette {
            bg_base: rgb(0xf6f3ec),
            bg_sidebar: rgb(0xeeebe2),
            bg_card: rgb(0xfaf8f2),
            bg_content: rgb(0xfbf9f4),
            bg_gutter: rgb(0xf2efe6),
            bg_input: rgb(0xfdfcf8),
            bg_hunk_bar: rgb(0xeae5da),
            bg_hover: rgba(0x3a32250d),
            bg_selected: rgba(0x4c78a822),
            bg_selected_muted: rgba(0x3a322514),
            bg_backdrop: rgba(0x2c261e48),
            scrollbar_track: rgba(0x3a322508),
            scrollbar_thumb: rgba(0x3a322536),
            border: rgb(0xdcd5c7),
            border_subtle: rgb(0xe8e2d5),
            text_primary: rgb(0x332f29),
            text_muted: rgb(0x6b6459),
            text_subtle: rgb(0x948c7e),
            accent: rgb(0x4c78a8),
            accent_fg: rgb(0xffffff),
            accent_soft: rgba(0x4c78a81c),
            success: rgb(0x3b7a57),
            success_soft: rgba(0x3b7a571c),
            warning: rgb(0x9e6f24),
            warning_soft: rgba(0xb5832d20),
            error: rgb(0xb84c4c),
            error_soft: rgba(0xb84c4c1c),
            diff_add_bg: rgba(0x3b7a571a),
            diff_del_bg: rgba(0xb84c4c18),
            diff_sel_bg: rgba(0x4c78a82a),
            syn_keyword: rgb(0x8e4b8c),
            syn_string: rgb(0x3c734b),
            syn_comment: rgb(0x8c8478),
            syn_number: rgb(0xa35c2c),
            syn_type: rgb(0x2f6c80),
            syn_macro: rgb(0x5d5ca8),
        },
        // 2. 青瓷护眼 — Soft sage/celadon green tint for long reading sessions
        ThemeId::SageMist => Palette {
            bg_base: rgb(0xeef4ef),
            bg_sidebar: rgb(0xe4ede6),
            bg_card: rgb(0xf4f9f5),
            bg_content: rgb(0xf5faf6),
            bg_gutter: rgb(0xeaf2eb),
            bg_input: rgb(0xf8fcf9),
            bg_hunk_bar: rgb(0xdfebe1),
            bg_hover: rgba(0x1f36260d),
            bg_selected: rgba(0x357a6822),
            bg_selected_muted: rgba(0x1f362614),
            bg_backdrop: rgba(0x1a2a2048),
            scrollbar_track: rgba(0x1f362608),
            scrollbar_thumb: rgba(0x1f362634),
            border: rgb(0xcbd9ce),
            border_subtle: rgb(0xdce7de),
            text_primary: rgb(0x26342b),
            text_muted: rgb(0x54685b),
            text_subtle: rgb(0x7d9284),
            accent: rgb(0x357a68),
            accent_fg: rgb(0xffffff),
            accent_soft: rgba(0x357a681c),
            success: rgb(0x2f7d52),
            success_soft: rgba(0x2f7d521c),
            warning: rgb(0x9a6d20),
            warning_soft: rgba(0xae7f2620),
            error: rgb(0xb84c52),
            error_soft: rgba(0xb84c521c),
            diff_add_bg: rgba(0x2f7d521b),
            diff_del_bg: rgba(0xb84c5218),
            diff_sel_bg: rgba(0x357a6828),
            syn_keyword: rgb(0x7d4c8c),
            syn_string: rgb(0x2c6e58),
            syn_comment: rgb(0x7a8e80),
            syn_number: rgb(0x9b5d2b),
            syn_type: rgb(0x2b6885),
            syn_macro: rgb(0x4f5ea6),
        },
        // 3. 清澈浅色 — Crisp GitHub/Fork-inspired clean light
        ThemeId::ClassicLight => Palette {
            bg_base: rgb(0xffffff),
            bg_sidebar: rgb(0xf4f6f9),
            bg_card: rgb(0xf8f9fb),
            bg_content: rgb(0xffffff),
            bg_gutter: rgb(0xf7f8fa),
            bg_input: rgb(0xffffff),
            bg_hunk_bar: rgb(0xeef2f8),
            bg_hover: rgba(0x0000000b),
            bg_selected: rgba(0x0969da1e),
            bg_selected_muted: rgba(0x00000012),
            bg_backdrop: rgba(0x1f23284d),
            scrollbar_track: rgba(0x00000006),
            scrollbar_thumb: rgba(0x00000033),
            border: rgb(0xd8dee6),
            border_subtle: rgb(0xe8ecf2),
            text_primary: rgb(0x1f2328),
            text_muted: rgb(0x59636e),
            text_subtle: rgb(0x818b98),
            accent: rgb(0x0969da),
            accent_fg: rgb(0xffffff),
            accent_soft: rgba(0x0969da1a),
            success: rgb(0x1a7f37),
            success_soft: rgba(0x1a7f371a),
            warning: rgb(0x9a6700),
            warning_soft: rgba(0xbf87001c),
            error: rgb(0xcf222e),
            error_soft: rgba(0xcf222e1a),
            diff_add_bg: rgba(0x2da44e1c),
            diff_del_bg: rgba(0xcf222e1a),
            diff_sel_bg: rgba(0x0969da28),
            syn_keyword: rgb(0xcf222e),
            syn_string: rgb(0x0a3069),
            syn_comment: rgb(0x6e7781),
            syn_number: rgb(0x0550ae),
            syn_type: rgb(0x953800),
            syn_macro: rgb(0x8250df),
        },
        // 4. 暮色柔灰 — Low-contrast Nord / misty slate dark
        ThemeId::NordMist => Palette {
            bg_base: rgb(0x242933),
            bg_sidebar: rgb(0x1f242d),
            bg_card: rgb(0x2b313d),
            bg_content: rgb(0x252b35),
            bg_gutter: rgb(0x212630),
            bg_input: rgb(0x1d212a),
            bg_hunk_bar: rgb(0x2e3543),
            bg_hover: rgba(0xe5e9f010),
            bg_selected: rgba(0x81a1c130),
            bg_selected_muted: rgba(0xe5e9f018),
            bg_backdrop: rgba(0x12151ca0),
            scrollbar_track: rgba(0xffffff07),
            scrollbar_thumb: rgba(0xd8dee936),
            border: rgb(0x3a4252),
            border_subtle: rgb(0x303745),
            text_primary: rgb(0xd8dee9),
            text_muted: rgb(0x9aa6ba),
            text_subtle: rgb(0x707d92),
            accent: rgb(0x81a1c1),
            accent_fg: rgb(0x181c24),
            accent_soft: rgba(0x81a1c128),
            success: rgb(0x8fbc8f),
            success_soft: rgba(0x8fbc8f24),
            warning: rgb(0xe0be80),
            warning_soft: rgba(0xe0be8024),
            error: rgb(0xd07a82),
            error_soft: rgba(0xd07a8224),
            diff_add_bg: rgba(0x8fbc8f1e),
            diff_del_bg: rgba(0xd07a821f),
            diff_sel_bg: rgba(0x81a1c13c),
            syn_keyword: rgb(0xb48ead),
            syn_string: rgb(0xa3be8c),
            syn_comment: rgb(0x7b88a1),
            syn_number: rgb(0xd08770),
            syn_type: rgb(0x88c0d0),
            syn_macro: rgb(0x81a1c1),
        },
        // 5. 暖棕护眼 — Warm dusk / Everforest-Gruvbox soft dark (low blue light)
        ThemeId::WarmDusk => Palette {
            bg_base: rgb(0x262421),
            bg_sidebar: rgb(0x211f1c),
            bg_card: rgb(0x2e2b27),
            bg_content: rgb(0x282623),
            bg_gutter: rgb(0x23211e),
            bg_input: rgb(0x1e1c19),
            bg_hunk_bar: rgb(0x34302b),
            bg_hover: rgba(0xede3d210),
            bg_selected: rgba(0xc9945a2e),
            bg_selected_muted: rgba(0xede3d216),
            bg_backdrop: rgba(0x141210a6),
            scrollbar_track: rgba(0xede3d207),
            scrollbar_thumb: rgba(0xdfd6c734),
            border: rgb(0x413c35),
            border_subtle: rgb(0x35312b),
            text_primary: rgb(0xdfd6c7),
            text_muted: rgb(0xa69b8a),
            text_subtle: rgb(0x7c7264),
            accent: rgb(0xc9945a),
            accent_fg: rgb(0x1e1c19),
            accent_soft: rgba(0xc9945a28),
            success: rgb(0x95b878),
            success_soft: rgba(0x95b87824),
            warning: rgb(0xd9b061),
            warning_soft: rgba(0xd9b06124),
            error: rgb(0xd1766e),
            error_soft: rgba(0xd1766e24),
            diff_add_bg: rgba(0x95b8781e),
            diff_del_bg: rgba(0xd1766e1f),
            diff_sel_bg: rgba(0xc9945a3a),
            syn_keyword: rgb(0xc98ea8),
            syn_string: rgb(0xa7be7e),
            syn_comment: rgb(0x877d6e),
            syn_number: rgb(0xd4946a),
            syn_type: rgb(0x83b3a6),
            syn_macro: rgb(0xd9b061),
        },
        // 6. 深邃暗夜 — Classic Zed / One-Dark inspired deep dark
        ThemeId::ClassicDark => Palette {
            bg_base: rgb(0x16181d),
            bg_sidebar: rgb(0x1b1e24),
            bg_card: rgb(0x20242c),
            bg_content: rgb(0x181b20),
            bg_gutter: rgb(0x1a1d24),
            bg_input: rgb(0x13151a),
            bg_hunk_bar: rgb(0x222731),
            bg_hover: rgba(0xffffff0f),
            bg_selected: rgba(0x5b9cf52a),
            bg_selected_muted: rgba(0xffffff17),
            bg_backdrop: rgba(0x0b0d11a6),
            scrollbar_track: rgba(0xffffff06),
            scrollbar_thumb: rgba(0xffffff33),
            border: rgb(0x2d323d),
            border_subtle: rgb(0x252933),
            text_primary: rgb(0xe3e7ef),
            text_muted: rgb(0x8c95a6),
            text_subtle: rgb(0x636c7e),
            accent: rgb(0x5b9cf5),
            accent_fg: rgb(0xffffff),
            accent_soft: rgba(0x5b9cf524),
            success: rgb(0x4ec990),
            success_soft: rgba(0x4ec99022),
            warning: rgb(0xe5b567),
            warning_soft: rgba(0xe5b56724),
            error: rgb(0xe06c75),
            error_soft: rgba(0xe06c7524),
            diff_add_bg: rgba(0x4ec9901d),
            diff_del_bg: rgba(0xe06c751d),
            diff_sel_bg: rgba(0x5b9cf538),
            syn_keyword: rgb(0xc678dd),
            syn_string: rgb(0x98c379),
            syn_comment: rgb(0x6c7587),
            syn_number: rgb(0xd19a66),
            syn_type: rgb(0xe5c07b),
            syn_macro: rgb(0x61afef),
        },
    }
}

/// Multi-theme gentle eye-care palette provider.
pub struct Theme;

impl Theme {
    fn pal() -> Palette {
        palette_for(current_theme())
    }

    pub fn mono_font() -> &'static str {
        #[cfg(windows)]
        {
            "Consolas"
        }
        #[cfg(target_os = "macos")]
        {
            "Menlo"
        }
        #[cfg(all(not(windows), not(target_os = "macos")))]
        {
            "monospace"
        }
    }

    /// Primary platform modifier key prefix for UI shortcut labels (`⌘` on macOS, `Ctrl+` elsewhere).
    pub fn mod_key() -> &'static str {
        if cfg!(target_os = "macos") {
            "⌘"
        } else {
            "Ctrl+"
        }
    }

    pub fn shortcut(key: &str) -> String {
        format!("{}{key}", Self::mod_key())
    }

    // Surfaces
    pub fn bg_base() -> Rgba {
        Self::pal().bg_base
    }
    pub fn bg_sidebar() -> Rgba {
        Self::pal().bg_sidebar
    }
    pub fn bg_card() -> Rgba {
        Self::pal().bg_card
    }
    pub fn bg_content() -> Rgba {
        Self::pal().bg_content
    }
    pub fn bg_gutter() -> Rgba {
        Self::pal().bg_gutter
    }
    pub fn bg_input() -> Rgba {
        Self::pal().bg_input
    }
    pub fn bg_hunk_bar() -> Rgba {
        Self::pal().bg_hunk_bar
    }
    pub fn bg_hover() -> Rgba {
        Self::pal().bg_hover
    }
    pub fn bg_selected() -> Rgba {
        Self::pal().bg_selected
    }
    pub fn bg_selected_muted() -> Rgba {
        Self::pal().bg_selected_muted
    }
    pub fn bg_backdrop() -> Rgba {
        Self::pal().bg_backdrop
    }
    pub fn scrollbar_track() -> Rgba {
        Self::pal().scrollbar_track
    }
    pub fn scrollbar_thumb() -> Rgba {
        Self::pal().scrollbar_thumb
    }

    // Borders
    pub fn border() -> Rgba {
        Self::pal().border
    }
    pub fn border_subtle() -> Rgba {
        Self::pal().border_subtle
    }

    // Text
    pub fn text_primary() -> Rgba {
        Self::pal().text_primary
    }
    pub fn text_muted() -> Rgba {
        Self::pal().text_muted
    }
    pub fn text_subtle() -> Rgba {
        Self::pal().text_subtle
    }

    // Semantic accents
    pub fn accent() -> Rgba {
        Self::pal().accent
    }
    pub fn accent_fg() -> Rgba {
        Self::pal().accent_fg
    }
    pub fn accent_soft() -> Rgba {
        Self::pal().accent_soft
    }

    pub fn success() -> Rgba {
        Self::pal().success
    }
    pub fn success_soft() -> Rgba {
        Self::pal().success_soft
    }

    pub fn warning() -> Rgba {
        Self::pal().warning
    }
    pub fn warning_soft() -> Rgba {
        Self::pal().warning_soft
    }

    pub fn error() -> Rgba {
        Self::pal().error
    }
    pub fn error_soft() -> Rgba {
        Self::pal().error_soft
    }

    // Diff line backgrounds
    pub fn diff_add_bg() -> Rgba {
        Self::pal().diff_add_bg
    }
    pub fn diff_del_bg() -> Rgba {
        Self::pal().diff_del_bg
    }
    pub fn diff_sel_bg() -> Rgba {
        Self::pal().diff_sel_bg
    }

    // Syntax Highlighting Palette
    pub fn syn_keyword() -> Rgba {
        Self::pal().syn_keyword
    }
    pub fn syn_string() -> Rgba {
        Self::pal().syn_string
    }
    pub fn syn_comment() -> Rgba {
        Self::pal().syn_comment
    }
    pub fn syn_number() -> Rgba {
        Self::pal().syn_number
    }
    pub fn syn_type() -> Rgba {
        Self::pal().syn_type
    }
    pub fn syn_macro() -> Rgba {
        Self::pal().syn_macro
    }
}

/// Consistent native-style checkbox used across Amend, New Branch Pin, and Stash options.
pub fn render_checkbox(checked: bool) -> AnyElement {
    let mut box_el = div()
        .w(px(14.0))
        .h(px(14.0))
        .flex_shrink_0()
        .rounded(px(3.0))
        .flex()
        .items_center()
        .justify_center()
        .text_xs();

    if checked {
        box_el = box_el
            .bg(Theme::accent())
            .text_color(Theme::accent_fg())
            .child("✓");
    } else {
        box_el = box_el
            .bg(Theme::bg_input())
            .border_1()
            .border_color(Theme::border());
    }
    box_el.into_any_element()
}
