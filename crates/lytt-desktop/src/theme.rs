//! Lytt's Vercel Geist-inspired light and dark themes, fonts, and brand mark.

use gpui_kit::component::{ActiveTheme as _, Theme, ThemeMode};
use gpui_kit::*;
use lytt_core::ThemeChoice;

pub use atlify_gpui::MONO_FONT_FAMILY;
pub fn install(cx: &mut App, choice: ThemeChoice) {
    atlify_gpui::install_theme(matches!(choice, ThemeChoice::Dark), cx);
    Theme::update(cx, |theme| {
        theme.notification.placement = gpui_kit::Anchor::BottomRight
    });
    apply(cx, choice, None);
}

pub fn apply(cx: &mut App, choice: ThemeChoice, window: Option<&mut Window>) {
    match choice {
        ThemeChoice::System => Theme::sync_system_appearance(window, cx),
        ThemeChoice::Light => Theme::change(ThemeMode::Light, None, cx),
        ThemeChoice::Dark => Theme::change(ThemeMode::Dark, None, cx),
    }
}

/// Geist Mono uppercase section eyebrow (`11px`, medium weight, muted ink).
pub fn mono_eyebrow(label: impl AsRef<str>, cx: &App) -> Div {
    let theme = cx.theme();
    div()
        .font_family(MONO_FONT_FAMILY)
        .text_size(px(11.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.muted_foreground)
        .child(label.as_ref().to_uppercase())
}
