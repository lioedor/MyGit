use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{AnyElement, IntoElement, ParentElement, Rgba, Styled, div, px, rgb, rgba};

static IS_LIGHT_MODE: AtomicBool = AtomicBool::new(false);

pub fn set_light_mode(light: bool) {
    IS_LIGHT_MODE.store(light, Ordering::Relaxed);
}

pub fn is_light_mode() -> bool {
    IS_LIGHT_MODE.load(Ordering::Relaxed)
}

/// Dual-theme Fork / Sublime Merge / Zed-inspired palette (Dark + Light).
pub struct Theme;

impl Theme {
    fn pick(dark: Rgba, light: Rgba) -> Rgba {
        if is_light_mode() { light } else { dark }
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
        Self::pick(rgb(0x16181d), rgb(0xffffff))
    }
    pub fn bg_sidebar() -> Rgba {
        Self::pick(rgb(0x1b1e24), rgb(0xf4f6f9))
    }
    pub fn bg_card() -> Rgba {
        Self::pick(rgb(0x20242c), rgb(0xf8f9fb))
    }
    pub fn bg_content() -> Rgba {
        Self::pick(rgb(0x181b20), rgb(0xffffff))
    }
    pub fn bg_gutter() -> Rgba {
        Self::pick(rgb(0x1a1d24), rgb(0xf7f8fa))
    }
    pub fn bg_input() -> Rgba {
        Self::pick(rgb(0x13151a), rgb(0xffffff))
    }
    pub fn bg_hunk_bar() -> Rgba {
        Self::pick(rgb(0x222731), rgb(0xeef2f8))
    }
    pub fn bg_hover() -> Rgba {
        Self::pick(rgba(0xffffff0f), rgba(0x0000000b))
    }
    pub fn bg_selected() -> Rgba {
        Self::pick(rgba(0x5b9cf52a), rgba(0x0969da1e))
    }
    pub fn bg_selected_muted() -> Rgba {
        Self::pick(rgba(0xffffff17), rgba(0x00000012))
    }
    pub fn bg_backdrop() -> Rgba {
        Self::pick(rgba(0x0b0d11a6), rgba(0x1f23284d))
    }
    pub fn scrollbar_track() -> Rgba {
        Self::pick(rgba(0xffffff06), rgba(0x00000006))
    }
    pub fn scrollbar_thumb() -> Rgba {
        Self::pick(rgba(0xffffff33), rgba(0x00000033))
    }

    // Borders
    pub fn border() -> Rgba {
        Self::pick(rgb(0x2d323d), rgb(0xd8dee6))
    }
    pub fn border_subtle() -> Rgba {
        Self::pick(rgb(0x252933), rgb(0xe8ecf2))
    }

    // Text
    pub fn text_primary() -> Rgba {
        Self::pick(rgb(0xe3e7ef), rgb(0x1f2328))
    }
    pub fn text_muted() -> Rgba {
        Self::pick(rgb(0x8c95a6), rgb(0x59636e))
    }
    pub fn text_subtle() -> Rgba {
        Self::pick(rgb(0x636c7e), rgb(0x818b98))
    }

    // Semantic accents
    pub fn accent() -> Rgba {
        Self::pick(rgb(0x5b9cf5), rgb(0x0969da))
    }
    pub fn accent_fg() -> Rgba {
        rgb(0xffffff)
    }
    pub fn accent_soft() -> Rgba {
        Self::pick(rgba(0x5b9cf524), rgba(0x0969da1a))
    }

    pub fn success() -> Rgba {
        Self::pick(rgb(0x4ec990), rgb(0x1a7f37))
    }
    pub fn success_soft() -> Rgba {
        Self::pick(rgba(0x4ec99022), rgba(0x1a7f371a))
    }

    pub fn warning() -> Rgba {
        Self::pick(rgb(0xe5b567), rgb(0x9a6700))
    }
    pub fn warning_soft() -> Rgba {
        Self::pick(rgba(0xe5b56724), rgba(0xbf87001c))
    }

    pub fn error() -> Rgba {
        Self::pick(rgb(0xe06c75), rgb(0xcf222e))
    }
    pub fn error_soft() -> Rgba {
        Self::pick(rgba(0xe06c7524), rgba(0xcf222e1a))
    }

    // Diff line backgrounds
    pub fn diff_add_bg() -> Rgba {
        Self::pick(rgba(0x4ec9901d), rgba(0x2da44e1c))
    }
    pub fn diff_del_bg() -> Rgba {
        Self::pick(rgba(0xe06c751d), rgba(0xcf222e1a))
    }
    pub fn diff_sel_bg() -> Rgba {
        Self::pick(rgba(0x5b9cf538), rgba(0x0969da28))
    }

    // Syntax Highlighting Palette (Dark / Light)
    pub fn syn_keyword() -> Rgba {
        Self::pick(rgb(0xc678dd), rgb(0xcf222e))
    }
    pub fn syn_string() -> Rgba {
        Self::pick(rgb(0x98c379), rgb(0x0a3069))
    }
    pub fn syn_comment() -> Rgba {
        Self::pick(rgb(0x6c7587), rgb(0x6e7781))
    }
    pub fn syn_number() -> Rgba {
        Self::pick(rgb(0xd19a66), rgb(0x0550ae))
    }
    pub fn syn_type() -> Rgba {
        Self::pick(rgb(0xe5c07b), rgb(0x953800))
    }
    pub fn syn_macro() -> Rgba {
        Self::pick(rgb(0x61afef), rgb(0x8250df))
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
