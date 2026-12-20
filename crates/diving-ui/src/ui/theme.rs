//! Theme tokens and bundled IBM Plex font registration for `Diving Desktop`.

use nsh_base::{Theme, theme, tokens_of};
use nsh_core::element::StyleRefinement;
use nsh_core::platform::Idiom;
use nsh_core::prelude::*;
use nsh_core::{FadingEdge, GlassEffect, WindowsBackdrop, WindowsBackdropMaterial};

use crate::domain::{AppState, FileKind};
use crate::i18n::UiLang;
use crate::ui::data::{FileOpKind, LayerOpcodeKind};

pub const THEME_JSON: &str = include_str!("../../theme.json");

const FONT_MONO_REGULAR: &[u8] =
    include_bytes!("../../assets/fonts/ibm-plex-mono-latin-400-normal.woff2");
const FONT_MONO_MEDIUM: &[u8] =
    include_bytes!("../../assets/fonts/ibm-plex-mono-latin-500-normal.woff2");
const FONT_MONO_SEMIBOLD: &[u8] =
    include_bytes!("../../assets/fonts/ibm-plex-mono-latin-600-normal.woff2");

/// Parses `app/theme.json` into NSH `Tokens` for `cargo run` and headless tests.
pub fn app_tokens() -> Tokens {
    tokens_of(Some(THEME_JSON)).expect("app/theme.json must parse cleanly")
}

/// Returns `true` when rendering on the terminal cell backend (`Idiom::Terminal`).
pub fn is_terminal() -> bool {
    idiom() == Idiom::Terminal
}

/// Registers the offline IBM Plex Mono woff2 faces synchronously before Frame 1.
///
/// UI sans-serif text intentionally uses the platform native font stack (`SF Pro` / `PingFang SC`
/// on macOS).
pub fn register_fonts() {
    if is_terminal() {
        return;
    }
    let faces: [&[u8]; 3] = [FONT_MONO_REGULAR, FONT_MONO_MEDIUM, FONT_MONO_SEMIBOLD];
    for bytes in faces {
        drop(register_font(bytes));
    }
}

fn color_token(key: &str, fallback: impl FnOnce(&Theme) -> AdaptiveColor) -> AdaptiveColor {
    let current = theme();
    current.color(key).unwrap_or_else(|| fallback(&current))
}

fn number_token(key: &str, fallback: f32) -> Points {
    px(theme().number(key).unwrap_or(fallback))
}

/// Outer panel / card / dialog corner radius (`radius-lg: 12pt`).
pub fn radius_lg() -> Points {
    number_token("radius-lg", 12.0)
}

/// Standard interactive control & popup corner radius (`radius: 7pt`).
pub fn radius_control() -> Points {
    theme().radius
}

/// Inset nested tag / opcode / checkbox corner radius (`radius-inset: 5pt`).
pub fn radius_inset() -> Points {
    number_token("radius-inset", 5.0)
}

/// Configured monospace font family name if set in `theme.json`.
pub fn font_mono_family() -> SharedString {
    theme()
        .font_mono
        .clone()
        .unwrap_or_else(|| SharedString::from("IBM Plex Mono"))
}

pub fn primary_hover() -> AdaptiveColor {
    color_token("primary-hover", |t| t.primary)
}

pub fn primary_active() -> AdaptiveColor {
    color_token("primary-active", |t| t.primary)
}

pub fn secondary_hover() -> AdaptiveColor {
    color_token("secondary-hover", |t| t.secondary)
}

pub fn secondary_active() -> AdaptiveColor {
    color_token("secondary-active", |t| t.secondary)
}

pub fn destructive_hover() -> AdaptiveColor {
    color_token("destructive-hover", |t| t.destructive)
}

pub fn destructive_active() -> AdaptiveColor {
    color_token("destructive-active", |t| t.destructive)
}

pub fn destructive_foreground() -> AdaptiveColor {
    color_token("destructive-foreground", |t| t.primary_foreground)
}

pub fn surface_active() -> AdaptiveColor {
    color_token("surface-active", |t| t.accent)
}

/// Elevated active pill surface for tabs and segmented controls over `muted` tracks.
pub fn surface_elevated() -> AdaptiveColor {
    color_token("surface-elevated", |t| t.popover)
}

/// Quiet tonal sub-header surface (Metric Ribbon, File Tree column header).
pub fn surface_subtle() -> AdaptiveColor {
    color_token("surface-subtle", |t| t.muted)
}

/// Translucent backdrop surface for the collapsible App Sidebar.
pub fn sidebar_glass() -> AdaptiveColor {
    color_token("sidebar-glass", |t| t.sidebar)
}

/// Translucent backdrop surface for the 48pt Content Header Bar.
pub fn header_glass() -> AdaptiveColor {
    color_token("header-glass", |t| t.background)
}

/// Translucent backdrop surface for floating menus, popovers, tooltips, and toasts.
pub fn popover_glass() -> AdaptiveColor {
    color_token("popover-glass", |t| t.popover)
}

/// Translucent backdrop surface for floating dialogs, command palette, and preview sheets.
pub fn sheet_glass() -> AdaptiveColor {
    color_token("sheet-glass", |t| t.card)
}

/// Crisp top/leading specular highlight edge catching light on glass surfaces.
pub fn specular_edge() -> AdaptiveColor {
    color_token("specular-edge", |t| t.border)
}

/// Applies Apple-style translucent popover material (`backdrop_blur` + `backdrop_saturate` +
/// `GlassEffect::Regular` + specular top highlight) on graphical surfaces, falling back cleanly
/// to solid `popover` on `Idiom::Terminal`.
pub fn frosted_popover_style(s: StyleRefinement) -> StyleRefinement {
    if is_terminal() {
        s.bg(move || theme().popover)
            .border_1()
            .border_color(move || theme().border)
    } else {
        s.bg(popover_glass)
            .backdrop_blur(px(20.0))
            .backdrop_saturate(1.8)
            .glass_effect(GlassEffect::Regular)
            .border_1()
            .border_color(move || theme().border)
            .border_t_color(specular_edge)
    }
}

fn macos_popup_props(material: MacOsBackdropMaterial) -> MacOsViewProps {
    if is_terminal() {
        return MacOsViewProps::default();
    }
    let mut backdrop = MacOsBackdrop::default();
    backdrop.material = material;
    backdrop.blending = MacOsBackdropBlending::BehindWindow;
    backdrop.state = MacOsBackdropState::Active;
    MacOsViewProps::default().backdrop(backdrop)
}

/// Native macOS menu backdrop props (`Menu` material, `BehindWindow` blending) for `Menu` and
/// `ContextMenu` popups; returns empty props on `Idiom::Terminal`.
pub fn macos_menu_popup_props() -> MacOsViewProps {
    macos_popup_props(MacOsBackdropMaterial::Menu)
}

/// Native macOS popover backdrop props (`Popover` material, `BehindWindow` blending) for
/// `Popover` and `Select` popups; returns empty props on `Idiom::Terminal`.
pub fn macos_popover_popup_props() -> MacOsViewProps {
    macos_popup_props(MacOsBackdropMaterial::Popover)
}

/// Native Windows blur backdrop props (`WindowsBackdropMaterial::Blur`) for desktop popups;
/// returns empty props on `Idiom::Terminal`.
pub fn windows_popup_props() -> WindowsViewProps {
    if is_terminal() {
        return WindowsViewProps::default();
    }
    let mut backdrop = WindowsBackdrop::default();
    backdrop.material = WindowsBackdropMaterial::Blur;
    WindowsViewProps::default().backdrop(backdrop)
}

/// Applies structural sidebar translucent material (heavier/darker chrome without `GlassEffect`
/// so interactive popovers above it maintain clear hierarchy), or solid `sidebar` in TUI.
pub fn apply_frosted_sidebar<S: Styled>(el: S) -> S {
    if is_terminal() {
        el.bg(move || theme().sidebar)
    } else {
        el.bg(sidebar_glass)
            .backdrop_blur(px(18.0))
            .backdrop_saturate(1.6)
    }
}

/// Applies structural header translucent material on graphical targets, or solid `background` in TUI.
pub fn apply_frosted_header<S: Styled>(el: S) -> S {
    if is_terminal() {
        el.bg(move || theme().background)
    } else {
        el.bg(header_glass)
            .backdrop_blur(px(18.0))
            .backdrop_saturate(1.6)
    }
}

/// Applies translucent sheet/dialog surface material (`backdrop_blur(24pt)` + optional native glass)
/// on graphical targets, or solid `card` in TUI.
pub fn apply_frosted_sheet_surface<S: Styled>(el: S, use_glass: bool) -> S {
    if is_terminal() {
        el.bg(move || theme().card)
    } else {
        let styled = el
            .bg(sheet_glass)
            .backdrop_blur(px(24.0))
            .backdrop_saturate(1.8);
        if use_glass {
            styled.glass_effect(GlassEffect::Regular)
        } else {
            styled
        }
    }
}

/// Applies scroll-aware vertical fading edges (`start: 8pt`, `end: 16pt`) on graphical targets so
/// content fades only at ends with more content beyond, leaving the scrollbar whole; no-op in TUI.
pub fn apply_scroll_edge_fade_vertical<S: Scrollable>(el: S) -> S {
    if is_terminal() {
        el
    } else {
        el.fading_edge_length(Reactive::Static(FadingEdge {
            start: px(8.0),
            end: px(16.0),
        }))
    }
}

/// Applies a scroll-aware trailing horizontal fading edge (`end: 20pt`) on graphical targets (such
/// as the Metric Ribbon) so content fades only when more lies past the end; no-op in TUI.
pub fn apply_scroll_edge_fade_horizontal_end<S: Scrollable>(el: S) -> S {
    if is_terminal() {
        el
    } else {
        el.fading_edge_length(Reactive::Static(FadingEdge {
            start: Points::ZERO,
            end: px(20.0),
        }))
    }
}

/// Unchecked switch track background with crisp contrast on `background` and `card`.
pub fn switch_track() -> AdaptiveColor {
    color_token("switch-track", |t| t.secondary)
}

/// Elevated switch thumb fill visible over both unchecked and checked tracks.
pub fn switch_thumb() -> AdaptiveColor {
    color_token("switch-thumb", |t| t.primary_foreground)
}

/// Captures the ambient `AppState::lang` signal if mounted (falling back to English in `UiGallery`).
pub(crate) fn ambient_lang_signal() -> Option<Signal<UiLang>> {
    use_context::<AppState>().map(|state| state.lang)
}

/// Resolves a localized `(en, zh)` label reactively from an optional ambient language signal.
pub(crate) fn localized_ui_label(
    lang: Option<Signal<UiLang>>,
    en: &'static str,
    zh: &'static str,
) -> SharedString {
    let current = lang.map(|sig| sig.get()).unwrap_or(UiLang::En);
    SharedString::from(match current {
        UiLang::En => en,
        UiLang::Zh => zh,
    })
}

pub fn border_strong() -> AdaptiveColor {
    color_token("border-strong", |t| t.border)
}

pub fn text_tertiary() -> AdaptiveColor {
    color_token("text-tertiary", |t| t.muted_foreground)
}

pub fn success() -> AdaptiveColor {
    color_token("success", |t| t.primary)
}

pub fn success_soft() -> AdaptiveColor {
    color_token("success-soft", |t| t.muted)
}

pub fn warning() -> AdaptiveColor {
    color_token("warning", |t| t.destructive)
}

pub fn warning_soft() -> AdaptiveColor {
    color_token("warning-soft", |t| t.muted)
}

pub fn danger() -> AdaptiveColor {
    color_token("danger", |t| t.destructive)
}

pub fn danger_soft() -> AdaptiveColor {
    color_token("danger-soft", |t| t.muted)
}

pub fn info() -> AdaptiveColor {
    color_token("info", |t| t.primary)
}

pub fn info_soft() -> AdaptiveColor {
    color_token("info-soft", |t| t.muted)
}

pub fn op_color(kind: FileOpKind) -> AdaptiveColor {
    match kind {
        FileOpKind::Added => color_token("op-added", |t| t.primary),
        FileOpKind::Modified => color_token("op-modified", |t| t.destructive),
        FileOpKind::Removed => color_token("op-removed", |t| t.destructive),
    }
}

pub fn op_bg(kind: FileOpKind) -> AdaptiveColor {
    match kind {
        FileOpKind::Added => color_token("op-added-bg", |t| t.muted),
        FileOpKind::Modified => color_token("op-modified-bg", |t| t.muted),
        FileOpKind::Removed => color_token("op-removed-bg", |t| t.muted),
    }
}

pub fn opcode_color(kind: LayerOpcodeKind) -> AdaptiveColor {
    let key = match kind {
        LayerOpcodeKind::From => "opcode-from",
        LayerOpcodeKind::Run => "opcode-run",
        LayerOpcodeKind::Copy => "opcode-copy",
        LayerOpcodeKind::Cmd => "opcode-cmd",
        LayerOpcodeKind::Meta => "opcode-meta",
    };
    color_token(key, |t| t.muted_foreground)
}

pub fn opcode_bg(kind: LayerOpcodeKind) -> AdaptiveColor {
    let key = match kind {
        LayerOpcodeKind::From => "opcode-from-bg",
        LayerOpcodeKind::Run => "opcode-run-bg",
        LayerOpcodeKind::Copy => "opcode-copy-bg",
        LayerOpcodeKind::Cmd => "opcode-cmd-bg",
        LayerOpcodeKind::Meta => "opcode-meta-bg",
    };
    color_token(key, |t| t.muted)
}

pub fn size_bar_track() -> AdaptiveColor {
    color_token("size-bar-track", |t| t.muted)
}

pub fn size_bar_fill(ratio: f32) -> AdaptiveColor {
    if ratio >= 0.75 {
        color_token("size-bar-extreme", |t| t.destructive)
    } else if ratio >= 0.35 {
        color_token("size-bar-heavy", |t| t.primary)
    } else {
        color_token("size-bar-fill", |t| t.primary)
    }
}

pub fn treemap_slot(slot: usize) -> AdaptiveColor {
    let key = match slot {
        1 => "treemap-1",
        2 => "treemap-2",
        3 => "treemap-3",
        _ => "treemap-other",
    };
    color_token(key, |t| t.muted)
}

pub fn treemap_ink(is_other: bool) -> AdaptiveColor {
    if is_other {
        color_token("treemap-ink-other", |t| t.foreground)
    } else {
        color_token("treemap-ink", |t| t.foreground)
    }
}

pub fn diverge_up() -> AdaptiveColor {
    color_token("diverge-up", |t| t.destructive)
}

pub fn diverge_down() -> AdaptiveColor {
    color_token("diverge-down", |t| t.primary)
}

/// Theme-adaptive icon tint for a semantic [`FileKind`] category.
pub fn file_kind_color(kind: FileKind) -> AdaptiveColor {
    match kind {
        FileKind::Symlink | FileKind::Text | FileKind::Generic => theme().muted_foreground,
        FileKind::Image => color_token("file-image", |t| t.primary),
        FileKind::Audio | FileKind::Video | FileKind::Font => {
            color_token("file-media", |t| t.primary)
        }
        FileKind::Code | FileKind::Dockerfile => color_token("file-code", |t| t.primary),
        FileKind::Config => color_token("file-config", |t| t.muted_foreground),
        FileKind::Archive => color_token("file-archive", |t| t.muted_foreground),
        FileKind::Script => color_token("file-script", |t| t.primary),
        FileKind::Binary | FileKind::Database => color_token("file-binary", |t| t.muted_foreground),
        FileKind::Key => color_token("file-key", |t| t.destructive),
    }
}

/// Modal backdrop scrim computed cleanly over `black()` without raw hex literals.
pub fn backdrop_scrim() -> Hsla {
    black().opacity(0.45)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use nsh_core::{Effects, MountItem, NodeId, ScrollBehavior, ViewStyle};
    use nsh_engine::{EngineConfig, Environment, Os, Root};
    use nsh_testing::{Screen, start};

    use super::*;
    use crate::ui::overlay::{ui_menu, ui_menu_item, ui_popover_controlled};

    fn srgb_to_linear(channel: f32) -> f32 {
        if channel <= 0.04045 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    }

    fn hsla_luminance(c: Hsla) -> f32 {
        let rgba: Rgba = c.into();
        0.2126 * srgb_to_linear(rgba.r)
            + 0.7152 * srgb_to_linear(rgba.g)
            + 0.0722 * srgb_to_linear(rgba.b)
    }

    fn contrast_ratio(a: Hsla, b: Hsla) -> f32 {
        let la = hsla_luminance(a);
        let lb = hsla_luminance(b);
        let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn theme_json_loads_with_zero_ignored_tokens() {
        let (parsed, ignored) = Theme::from_json_lenient(THEME_JSON).expect("valid JSON");
        assert!(ignored.is_empty(), "ignored theme tokens: {ignored:?}");
        assert!(parsed.color("primary-hover").is_some());
        assert!(parsed.color("surface-elevated").is_some());
        assert!(parsed.color("surface-subtle").is_some());
        assert!(parsed.color("sidebar-glass").is_some());
        assert!(parsed.color("header-glass").is_some());
        assert!(parsed.color("popover-glass").is_some());
        assert!(parsed.color("sheet-glass").is_some());
        assert!(parsed.color("specular-edge").is_some());
        assert!(parsed.color("switch-track").is_some());
        assert!(parsed.color("switch-thumb").is_some());
        assert!(parsed.color("treemap-1").is_some());
        assert!(parsed.color("diverge-up").is_some());
        assert!(parsed.number("radius-lg").is_some());
        assert!(parsed.number("radius-inset").is_some());
    }

    #[test]
    fn treemap_slots_meet_wcag_aa_contrast_in_light_and_dark() {
        let (parsed, _) = Theme::from_json_lenient(THEME_JSON).expect("valid JSON");
        for (slot_key, ink_key) in [
            ("treemap-1", "treemap-ink"),
            ("treemap-2", "treemap-ink"),
            ("treemap-3", "treemap-ink"),
            ("treemap-other", "treemap-ink-other"),
        ] {
            let slot = parsed.color(slot_key).expect(slot_key);
            let ink = parsed.color(ink_key).expect(ink_key);
            let light_ratio = contrast_ratio(slot.light, ink.light);
            let dark_ratio = contrast_ratio(slot.dark, ink.dark);
            assert!(
                light_ratio >= 4.5,
                "light {slot_key} vs {ink_key} contrast {light_ratio:.2} < 4.5"
            );
            assert!(
                dark_ratio >= 4.5,
                "dark {slot_key} vs {ink_key} contrast {dark_ratio:.2} < 4.5"
            );
        }
    }

    fn blend_over(fg: Hsla, bg: Hsla) -> Hsla {
        let f: Rgba = fg.into();
        let b: Rgba = bg.into();
        let a = f.a;
        Rgba {
            r: f.r * a + b.r * (1.0 - a),
            g: f.g * a + b.g * (1.0 - a),
            b: f.b * a + b.b * (1.0 - a),
            a: 1.0,
        }
        .into()
    }

    #[test]
    fn semantic_and_tertiary_tokens_meet_wcag_aa_contrast() {
        let (parsed, _) = Theme::from_json_lenient(THEME_JSON).expect("valid JSON");
        let color = |key: &str| parsed.color(key).expect(key);

        let bg = color("background");
        let card = color("card");
        let sidebar = color("sidebar");
        let muted = color("muted");

        for (fg_key, surface_key, surface) in [
            ("text-tertiary", "background", bg),
            ("text-tertiary", "card", card),
            ("text-tertiary", "sidebar", sidebar),
            ("text-tertiary", "muted", muted),
            ("muted-foreground", "background", bg),
            ("muted-foreground", "card", card),
            ("muted-foreground", "sidebar", sidebar),
            ("muted-foreground", "muted", muted),
            ("primary-foreground", "primary", color("primary")),
            (
                "sidebar-primary-foreground",
                "sidebar-primary",
                color("sidebar-primary"),
            ),
            (
                "destructive-foreground",
                "destructive",
                color("destructive"),
            ),
            ("diverge-up", "background", bg),
            ("diverge-up", "card", card),
            ("diverge-up", "muted", muted),
            ("diverge-down", "background", bg),
            ("diverge-down", "card", card),
            ("diverge-down", "muted", muted),
        ] {
            let fg = color(fg_key);
            let light_ratio = contrast_ratio(fg.light, surface.light);
            let dark_ratio = contrast_ratio(fg.dark, surface.dark);
            assert!(
                light_ratio >= 4.5,
                "light {fg_key} on {surface_key} contrast {light_ratio:.2} < 4.5"
            );
            assert!(
                dark_ratio >= 4.5,
                "dark {fg_key} on {surface_key} contrast {dark_ratio:.2} < 4.5"
            );
        }

        for (fg_key, soft_key) in [
            ("success", "success-soft"),
            ("warning", "warning-soft"),
            ("danger", "danger-soft"),
            ("info", "info-soft"),
            ("op-added", "op-added-bg"),
            ("op-modified", "op-modified-bg"),
            ("op-removed", "op-removed-bg"),
        ] {
            let fg = color(fg_key);
            let soft = color(soft_key);
            let light_soft_on_card = blend_over(soft.light, card.light);
            let dark_soft_on_card = blend_over(soft.dark, card.dark);
            let light_soft_on_muted = blend_over(soft.light, muted.light);
            let dark_soft_on_muted = blend_over(soft.dark, muted.dark);
            assert!(
                contrast_ratio(fg.light, light_soft_on_card) >= 4.5,
                "light {fg_key} on {soft_key}/card < 4.5"
            );
            assert!(
                contrast_ratio(fg.dark, dark_soft_on_card) >= 4.5,
                "dark {fg_key} on {soft_key}/card < 4.5"
            );
            assert!(
                contrast_ratio(fg.light, light_soft_on_muted) >= 4.5,
                "light {fg_key} on {soft_key}/muted < 4.5"
            );
            assert!(
                contrast_ratio(fg.dark, dark_soft_on_muted) >= 4.5,
                "dark {fg_key} on {soft_key}/muted < 4.5"
            );
        }
    }

    #[test]
    fn frosted_and_subtle_surface_tokens_meet_wcag_aa_contrast() {
        let (parsed, _) = Theme::from_json_lenient(THEME_JSON).expect("valid JSON");
        let color = |key: &str| parsed.color(key).expect(key);

        let bg = color("background");
        let card = color("card");
        let subtle = color("surface-subtle");
        let fg = color("foreground");
        let muted_fg = color("muted-foreground");
        let tertiary = color("text-tertiary");
        let sidebar_fg = color("sidebar-foreground");
        let popover_fg = color("popover-foreground");
        let card_fg = color("card-foreground");

        for (fg_key, text_col) in [
            ("foreground", fg),
            ("muted-foreground", muted_fg),
            ("text-tertiary", tertiary),
        ] {
            let lr = contrast_ratio(text_col.light, subtle.light);
            let dr = contrast_ratio(text_col.dark, subtle.dark);
            assert!(
                lr >= 4.5,
                "light {fg_key} on surface-subtle contrast {lr:.2} < 4.5"
            );
            assert!(
                dr >= 4.5,
                "dark {fg_key} on surface-subtle contrast {dr:.2} < 4.5"
            );
        }

        let sidebar_blend_l = blend_over(color("sidebar-glass").light, bg.light);
        let sidebar_blend_d = blend_over(color("sidebar-glass").dark, bg.dark);
        let header_blend_l = blend_over(color("header-glass").light, bg.light);
        let header_blend_d = blend_over(color("header-glass").dark, bg.dark);
        let popover_blend_l = blend_over(color("popover-glass").light, card.light);
        let popover_blend_d = blend_over(color("popover-glass").dark, card.dark);
        let sheet_blend_l = blend_over(color("sheet-glass").light, bg.light);
        let sheet_blend_d = blend_over(color("sheet-glass").dark, bg.dark);

        for (label, text_col, surf_l, surf_d) in [
            (
                "sidebar-foreground/sidebar-glass",
                sidebar_fg,
                sidebar_blend_l,
                sidebar_blend_d,
            ),
            (
                "muted-foreground/sidebar-glass",
                muted_fg,
                sidebar_blend_l,
                sidebar_blend_d,
            ),
            (
                "text-tertiary/sidebar-glass",
                tertiary,
                sidebar_blend_l,
                sidebar_blend_d,
            ),
            (
                "foreground/header-glass",
                fg,
                header_blend_l,
                header_blend_d,
            ),
            (
                "muted-foreground/header-glass",
                muted_fg,
                header_blend_l,
                header_blend_d,
            ),
            (
                "popover-foreground/popover-glass",
                popover_fg,
                popover_blend_l,
                popover_blend_d,
            ),
            (
                "muted-foreground/popover-glass",
                muted_fg,
                popover_blend_l,
                popover_blend_d,
            ),
            (
                "card-foreground/sheet-glass",
                card_fg,
                sheet_blend_l,
                sheet_blend_d,
            ),
            (
                "muted-foreground/sheet-glass",
                muted_fg,
                sheet_blend_l,
                sheet_blend_d,
            ),
        ] {
            let lr = contrast_ratio(text_col.light, surf_l);
            let dr = contrast_ratio(text_col.dark, surf_d);
            assert!(lr >= 4.5, "light {label} contrast {lr:.2} < 4.5");
            assert!(dr >= 4.5, "dark {label} contrast {dr:.2} < 4.5");
        }
    }

    #[test]
    fn file_kind_tokens_meet_contrast_in_light_and_dark() {
        let (parsed, ignored) = Theme::from_json_lenient(THEME_JSON).expect("valid JSON");
        assert!(ignored.is_empty(), "ignored theme tokens: {ignored:?}");
        let color = |key: &str| parsed.color(key).expect(key);
        let bg = color("background");
        let card = color("card");
        let muted = color("muted");

        for token_key in [
            "file-image",
            "file-media",
            "file-code",
            "file-config",
            "file-archive",
            "file-script",
            "file-binary",
            "file-key",
        ] {
            let fg = color(token_key);
            for (surface_key, surface) in [("background", bg), ("card", card), ("muted", muted)] {
                let light_ratio = contrast_ratio(fg.light, surface.light);
                let dark_ratio = contrast_ratio(fg.dark, surface.dark);
                assert!(
                    light_ratio >= 3.5,
                    "light {token_key} on {surface_key} contrast {light_ratio:.2} < 3.5"
                );
                assert!(
                    dark_ratio >= 3.5,
                    "dark {token_key} on {surface_key} contrast {dark_ratio:.2} < 3.5"
                );
            }
        }
    }

    #[component]
    fn ScrollFadeHarness() -> impl IntoElement {
        view()
            .flex_1()
            .child(
                apply_scroll_edge_fade_vertical(scroll().label("vertical-scroll"))
                    .child(text("Vertical content")),
            )
            .child(
                apply_scroll_edge_fade_horizontal_end(
                    scroll().horizontal().label("horizontal-scroll"),
                )
                .child(text("Horizontal content")),
            )
    }

    struct ScrollFadeCapture {
        vertical_fade: Option<FadingEdge>,
        horizontal_fade: Option<FadingEdge>,
        vertical_effects: Option<Arc<Effects>>,
        horizontal_effects: Option<Arc<Effects>>,
    }

    fn capture_scroll_fade(idiom: Idiom) -> ScrollFadeCapture {
        let config = EngineConfig {
            environment: Environment {
                os: Os::MacOs,
                idiom,
                ..Default::default()
            },
            viewport: Size::new(Points(800.0), Points(600.0)),
            ..EngineConfig::new(Root::of::<ScrollFadeHarness>().tokens(app_tokens()))
        };
        let (_engine, batches) = start(config).expect("start scroll fade harness");
        let mut screen = Screen::default();
        let mut behaviors: HashMap<NodeId, ScrollBehavior> = HashMap::new();
        let mut effects: HashMap<NodeId, Arc<Effects>> = HashMap::new();
        let deadline = Instant::now() + Duration::from_secs(3);

        while !(screen.shows("Vertical content") && screen.shows("Horizontal content")) {
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .expect("timed out waiting for ScrollFadeHarness mount");
            let batch = batches
                .recv_timeout(remaining)
                .expect("receive mount batch for ScrollFadeHarness");
            for item in &batch.items {
                match item {
                    MountItem::ScrollBehavior { id, behavior } => {
                        behaviors.insert(*id, (**behavior).clone());
                    }
                    MountItem::ViewStyle { id, style } => {
                        if let Some(node_effects) = &style.effects {
                            effects.insert(*id, Arc::clone(node_effects));
                        } else {
                            effects.remove(id);
                        }
                    }
                    _ => {}
                }
            }
            screen.apply(&batch);
        }

        let v_id = screen
            .id("label:vertical-scroll")
            .expect("vertical scroll node id");
        let h_id = screen
            .id("label:horizontal-scroll")
            .expect("horizontal scroll node id");

        ScrollFadeCapture {
            vertical_fade: behaviors.get(&v_id).map(|b| b.fading_edge),
            horizontal_fade: behaviors.get(&h_id).map(|b| b.fading_edge),
            vertical_effects: effects.get(&v_id).cloned(),
            horizontal_effects: effects.get(&h_id).cloned(),
        }
    }

    #[test]
    fn scroll_edge_fade_uses_dynamic_fading_edge_on_desktop_and_noops_in_terminal() {
        let desktop = capture_scroll_fade(Idiom::Desktop);
        assert_eq!(
            desktop.vertical_fade,
            Some(FadingEdge {
                start: px(8.0),
                end: px(16.0),
            })
        );
        assert_eq!(
            desktop.horizontal_fade,
            Some(FadingEdge {
                start: Points::ZERO,
                end: px(20.0),
            })
        );
        assert!(desktop.vertical_effects.is_none());
        assert!(desktop.horizontal_effects.is_none());

        let terminal = capture_scroll_fade(Idiom::Terminal);
        assert_eq!(
            terminal.vertical_fade.unwrap_or_default(),
            FadingEdge::default()
        );
        assert_eq!(
            terminal.horizontal_fade.unwrap_or_default(),
            FadingEdge::default()
        );
        assert!(terminal.vertical_effects.is_none());
        assert!(terminal.horizontal_effects.is_none());
    }

    #[component]
    fn PopupBackdropHarness() -> impl IntoElement {
        let popover_open = signal(true);
        view()
            .flex_1()
            .child(
                ui_menu(text("Menu Trigger"))
                    .default_open(true)
                    .child(ui_menu_item("Menu Item", None, None, false, || {})),
            )
            .child(ui_popover_controlled(
                popover_open,
                Align::Start,
                text("Popover Trigger"),
                || view().child(text("Popover Body")).into_element(),
            ))
    }

    fn capture_popup_styles(idiom: Idiom) -> Vec<ViewStyle> {
        let config = EngineConfig {
            environment: Environment {
                os: Os::MacOs,
                idiom,
                ..Default::default()
            },
            viewport: Size::new(Points(800.0), Points(600.0)),
            ..EngineConfig::new(Root::of::<PopupBackdropHarness>().tokens(app_tokens()))
        };
        let (_engine, batches) = start(config).expect("start popup backdrop harness");
        let mut screen = Screen::default();
        let mut styles: HashMap<NodeId, ViewStyle> = HashMap::new();
        let deadline = Instant::now() + Duration::from_secs(3);

        while !(screen.shows("Menu Item") && screen.shows("Popover Body")) {
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .expect("timed out waiting for PopupBackdropHarness mount");
            let batch = batches
                .recv_timeout(remaining)
                .expect("receive mount batch for PopupBackdropHarness");
            for item in &batch.items {
                if let MountItem::ViewStyle { id, style } = item {
                    styles.insert(*id, (**style).clone());
                }
            }
            screen.apply(&batch);
        }

        styles.into_values().collect()
    }

    #[test]
    fn popup_backdrop_helpers_wire_native_materials_on_desktop_and_noop_in_terminal() {
        let mut expected_menu = MacOsBackdrop::default();
        expected_menu.material = MacOsBackdropMaterial::Menu;
        expected_menu.blending = MacOsBackdropBlending::BehindWindow;
        expected_menu.state = MacOsBackdropState::Active;

        let mut expected_popover = MacOsBackdrop::default();
        expected_popover.material = MacOsBackdropMaterial::Popover;
        expected_popover.blending = MacOsBackdropBlending::BehindWindow;
        expected_popover.state = MacOsBackdropState::Active;

        let mut expected_windows = WindowsBackdrop::default();
        expected_windows.material = WindowsBackdropMaterial::Blur;

        let desktop_styles = capture_popup_styles(Idiom::Desktop);
        assert!(desktop_styles.iter().any(|style| {
            style.macos_backdrop == Some(expected_menu)
                && style.windows_backdrop == Some(expected_windows)
                && style.glass_effect == GlassEffect::Regular
        }));
        assert!(desktop_styles.iter().any(|style| {
            style.macos_backdrop == Some(expected_popover)
                && style.windows_backdrop == Some(expected_windows)
                && style.glass_effect == GlassEffect::Regular
        }));

        let terminal_styles = capture_popup_styles(Idiom::Terminal);
        assert!(
            terminal_styles
                .iter()
                .all(|style| style.macos_backdrop.is_none()
                    && style.windows_backdrop.is_none()
                    && style.glass_effect == GlassEffect::None)
        );
    }
}
