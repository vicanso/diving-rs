//! Optical typography scale with size-specific tracking and leading (`apple-design` §15).

use nsh_core::LineHeight;
use nsh_core::prelude::*;

use crate::ui::theme::{font_mono_family, is_terminal};

/// Landing hero display heading: tight leading and negative tracking for large text (`24pt`).
pub fn typo_display(t: Text) -> Text {
    let styled = t.text_2xl().font_weight(FontWeight::BOLD);
    if is_terminal() {
        styled
    } else {
        styled
            .letter_spacing(px(-0.5))
            .line_height(LineHeight::Points(px(28.0)))
    }
}

/// Dialog, sheet, drawer, and primary workspace section titles (`16pt`).
pub fn typo_heading(t: Text) -> Text {
    let styled = t.text_base().font_weight(FontWeight::SEMIBOLD);
    if is_terminal() {
        styled
    } else {
        styled
            .letter_spacing(px(-0.25))
            .line_height(LineHeight::Points(px(21.0)))
    }
}

/// Sidebar group headers, command palette group headers, and panel headers (`12pt`, Semibold).
pub fn typo_section_label(t: Text) -> Text {
    let styled = t.text_xs().font_weight(FontWeight::SEMIBOLD);
    if is_terminal() {
        styled
    } else {
        styled
            .letter_spacing(px(0.3))
            .line_height(LineHeight::Points(px(16.0)))
    }
}

/// Standard body copy, descriptions, and empty-state prose (`14pt` with comfortable leading).
pub fn typo_body(t: Text) -> Text {
    let styled = t.text_sm();
    if is_terminal() {
        styled
    } else {
        styled.line_height(LineHeight::Points(px(20.0)))
    }
}

/// Compact UI labels, tabs, segmented options, badges, and micro headers (`12pt`, Medium, slight positive tracking).
pub fn typo_micro_label(t: Text) -> Text {
    let styled = t.text_xs().font_weight(FontWeight::MEDIUM);
    if is_terminal() {
        styled
    } else {
        styled
            .letter_spacing(px(0.15))
            .line_height(LineHeight::Points(px(16.0)))
    }
}

/// Dense tabular monospace data (sizes, hashes, modes, UID:GID, paths).
pub fn typo_mono_data(t: Text) -> Text {
    let styled = t.text_xs().font_family(font_mono_family()).tabular_nums();
    if is_terminal() {
        styled
    } else {
        styled.line_height(LineHeight::Points(px(16.0)))
    }
}
