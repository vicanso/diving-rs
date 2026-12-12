//! Motion tokens, physical spring builders, interruptible overlay presence, and reduced-motion helpers.

use std::mem::replace;
use std::rc::Rc;
use std::time::Duration;

use nsh_core::animation::{Keyframe, KeyframeTiming, MotionChannel, MotionSpec};
use nsh_core::element::StyleRefinement;
use nsh_core::prelude::*;
use nsh_core::{LayoutAnimation, LayoutCurve, LayoutTransition};

/// Immediate pointer-down press feedback (`100 ms`).
pub const PRESS_MS: f32 = 100.0;
/// Instant hover wash / subtle border highlight (`120 ms`).
pub const INSTANT: f32 = 120.0;
/// Fast control transition / popup fade (`160 ms`).
pub const FAST: f32 = 160.0;
/// Base selection slide / glyph swap / scrim fade (`220 ms`).
pub const BASE: f32 = 220.0;
/// Slow dialog / menu reveal (`320 ms`).
pub const SLOW: f32 = 320.0;
/// Slower staggered entrance ceiling (`450 ms`).
pub const SLOWER: f32 = 450.0;
/// Soft non-vestibular opacity cross-fade used when reduced motion is active (`150 ms`).
pub const REDUCED_FADE_MS: f32 = 150.0;
/// Smooth color transition duration for Dark/Light appearance changes (`220 ms`).
pub const THEME_EASE_MS: f32 = 220.0;
/// Fallback safety cap before unmounting an exiting overlay (`600 ms`).
pub const OVERLAY_EXIT_CAP_MS: u64 = 600;

/// Button press scale (`0.97`). List rows never scale; they deepen background.
pub const PRESS_BTN_SCALE: f32 = 0.97;
/// Square icon button press scale (`0.95`).
pub const PRESS_ICON_SCALE: f32 = 0.95;

/// AffectUI soft-settle cubic bezier (`0.22, 1.0, 0.36, 1.0`).
pub const SOFT_SETTLE: (f32, f32, f32, f32) = (0.22, 1.0, 0.36, 1.0);

/// Critically damped spring for structural overlays (sidebars, sheets, drawers, dialogs; no overshoot).
pub fn panel_spring() -> Spring {
    Spring::new(340.0).damping_ratio(1.0)
}

/// Snappier critically damped spring for symmetric overlay dismissals.
pub fn exit_spring() -> Spring {
    Spring::new(260.0).damping_ratio(1.0)
}

/// Slightly underdamped tactile spring for physical thumb/indicator/gesture releases.
pub fn tactile_spring() -> Spring {
    Spring::new(280.0).damping_ratio(0.85)
}

/// Spring-driven entrance specification for progressive inline cards (`8pt` rise, `0.97` scale, fade).
pub fn dialog_enter_spec() -> MotionSpec {
    MotionSpec::new(KeyframeTiming::default())
        .track(
            MotionChannel::Opacity,
            [Keyframe::at(0.0, 0.0), Keyframe::at(1.0, 1.0)],
        )
        .track(
            MotionChannel::TranslateY,
            [Keyframe::at(0.0, 8.0), Keyframe::at(1.0, 0.0)],
        )
        .track(
            MotionChannel::Scale,
            [Keyframe::at(0.0, 0.97), Keyframe::at(1.0, 1.0)],
        )
        .spring(panel_spring())
}

/// Opacity-only cross-fade entrance specification for reduced motion (`150ms`).
pub fn reduced_fade_enter_spec() -> MotionSpec {
    MotionSpec::new(KeyframeTiming::new(REDUCED_FADE_MS).easing(Easing::EaseOut)).track(
        MotionChannel::Opacity,
        [Keyframe::at(0.0, 0.0), Keyframe::at(1.0, 1.0)],
    )
}

/// Creates a `Motion` handle for progressive inline cards (critically damped spring when full
/// motion is active, or a soft `150ms` opacity cross-fade under reduced motion).
pub fn entering_card_motion() -> Motion {
    let m = motion();
    if reduce_motion() {
        m.value(MotionChannel::Opacity).set(0.0);
        let _ = m.play_ignoring_reduce_motion(reduced_fade_enter_spec());
        m
    } else {
        m.entering(dialog_enter_spec())
    }
}

/// Returns `0.0` when system reduced motion is enabled so positional/scale transitions snap immediately.
pub fn dur(ms: f32) -> f32 {
    if reduce_motion() { 0.0 } else { ms }
}

/// Returns a gentle `REDUCED_FADE_MS` opacity/color cross-fade when reduced motion is active.
pub fn fade_dur(ms: f32) -> f32 {
    if reduce_motion() { REDUCED_FADE_MS } else { ms }
}

/// Returns smooth theme color transition duration (stays soft under reduced motion to prevent flash).
pub fn theme_dur() -> f32 {
    if reduce_motion() {
        REDUCED_FADE_MS
    } else {
        THEME_EASE_MS
    }
}

/// Applies the standard button press scale unless reduced motion is active.
pub fn press_scale(style: StyleRefinement, scale: f32) -> StyleRefinement {
    style.scale(move || if reduce_motion() { 1.0 } else { scale })
}

/// Animates the next layout transition (such as showing or dismissing an inline banner)
/// using the `FAST` ease-out curve unless reduced motion is active.
pub fn animate_layout_fast() {
    if !reduce_motion() {
        animate_layout(LayoutAnimation::all(LayoutTransition::new(
            LayoutCurve::EaseOut,
            FAST,
        )));
    }
}

/// Animates structural layout changes (such as collapsing or expanding the App Sidebar)
/// using the critically damped `panel_spring()` unless reduced motion is active.
pub fn animate_layout_panel() {
    if !reduce_motion() {
        animate_layout(LayoutAnimation::all(LayoutTransition::spring(
            panel_spring(),
        )));
    }
}

/// Entrance/exit geometry parameters for centered or anchored overlays.
#[derive(Debug, Clone, Copy)]
pub struct OverlayMotionConfig {
    pub enter_offset_x: f32,
    pub enter_offset_y: f32,
    pub enter_scale: f32,
}

impl OverlayMotionConfig {
    /// Centered modal dialog (`12pt` vertical offset, `0.97` scale).
    pub const fn dialog() -> Self {
        Self {
            enter_offset_x: 0.0,
            enter_offset_y: 12.0,
            enter_scale: 0.97,
        }
    }

    /// Top-aligned command palette (`10pt` vertical offset, `0.98` scale).
    pub const fn palette() -> Self {
        Self {
            enter_offset_x: 0.0,
            enter_offset_y: 10.0,
            enter_scale: 0.98,
        }
    }
}

/// Interruptible, velocity-preserving presence controller for dialogs, palettes, and drawers.
#[derive(Clone, Copy)]
pub struct OverlayPresence {
    pub shown: Signal<bool>,
    pub scrim_opacity: AnimatedValue,
    pub opacity: AnimatedValue,
    pub translate_x: AnimatedValue,
    pub translate_y: AnimatedValue,
    pub scale: AnimatedValue,
    closing: Stored<bool>,
    generation: Stored<u64>,
}

/// Creates an interruptible presence controller with fixed enter/exit geometry.
pub fn overlay_presence(open: Signal<bool>, config: OverlayMotionConfig) -> OverlayPresence {
    build_presence(
        open,
        move || config.enter_offset_x,
        config.enter_offset_y,
        config.enter_scale,
    )
}

/// Creates an interruptible presence controller for a right-edge drawer whose travel tracks `width`.
pub fn drawer_presence(open: Signal<bool>, width: Signal<Points>) -> OverlayPresence {
    build_presence(open, move || width.get_untracked().0, 0.0, 1.0)
}

fn build_presence(
    open: Signal<bool>,
    offset_x: impl Fn() -> f32 + 'static,
    offset_y: f32,
    enter_scale: f32,
) -> OverlayPresence {
    let offset_x = Rc::new(offset_x);
    let initially_open = open.get_untracked();
    let reduced_init = reduce_motion();

    let presence = OverlayPresence {
        shown: signal(initially_open),
        scrim_opacity: animated_value(if initially_open { 1.0 } else { 0.0 }),
        opacity: animated_value(if initially_open { 1.0 } else { 0.0 }),
        translate_x: animated_value(if initially_open || reduced_init {
            0.0
        } else {
            offset_x()
        }),
        translate_y: animated_value(if initially_open || reduced_init {
            0.0
        } else {
            offset_y
        }),
        scale: animated_value(if initially_open || reduced_init {
            1.0
        } else {
            enter_scale
        }),
        closing: stored(false),
        generation: stored(0_u64),
    };

    let initialized = stored(false);
    effect(move || {
        let is_open = open.get();
        let first_run = !initialized.replace(true);
        if first_run && is_open {
            return;
        }
        let offset_x = Rc::clone(&offset_x);
        untracked(move || {
            if is_open {
                let was_closing = presence.closing.replace(false);
                if !was_closing && presence.shown.get_untracked() {
                    return;
                }
                let generation = presence.generation.get().wrapping_add(1);
                presence.generation.replace(generation);
                let reduced = reduce_motion();

                if !was_closing && !presence.shown.get_untracked() {
                    presence.scrim_opacity.set(0.0);
                    presence.opacity.set(0.0);
                    presence
                        .translate_x
                        .set(if reduced { 0.0 } else { offset_x() });
                    presence
                        .translate_y
                        .set(if reduced { 0.0 } else { offset_y });
                    presence.scale.set(if reduced { 1.0 } else { enter_scale });
                    presence.shown.set(true);
                }

                if reduced {
                    presence.translate_x.set(0.0);
                    presence.translate_y.set(0.0);
                    presence.scale.set(1.0);
                    presence
                        .scrim_opacity
                        .timing(1.0, REDUCED_FADE_MS, Easing::EaseOut);
                    presence
                        .opacity
                        .timing(1.0, REDUCED_FADE_MS, Easing::EaseOut);
                } else {
                    let spring = panel_spring();
                    presence.scrim_opacity.timing(1.0, BASE, Easing::EaseOut);
                    presence.opacity.timing(1.0, FAST, Easing::EaseOut);
                    presence.translate_x.spring(0.0, spring);
                    presence.translate_y.spring(0.0, spring);
                    presence.scale.spring(1.0, spring);
                }
            } else if presence.shown.get_untracked() && !presence.closing.get() {
                let generation = presence.generation.get().wrapping_add(1);
                presence.generation.replace(generation);
                presence.closing.replace(true);
                let reduced = reduce_motion();

                let end = if reduced {
                    presence.translate_x.set(0.0);
                    presence.translate_y.set(0.0);
                    presence.scale.set(1.0);
                    presence
                        .scrim_opacity
                        .timing(0.0, REDUCED_FADE_MS, Easing::EaseIn);
                    presence
                        .opacity
                        .timing(0.0, REDUCED_FADE_MS, Easing::EaseIn)
                } else {
                    let spring = exit_spring();
                    let target_x = offset_x();
                    presence.scrim_opacity.timing(0.0, FAST, Easing::EaseIn);
                    let opacity_end = presence.opacity.timing(0.0, BASE, Easing::EaseIn);
                    let x_end = (target_x.abs() > 0.5)
                        .then(|| presence.translate_x.spring(target_x, spring));
                    let y_end = (offset_y.abs() > 0.5)
                        .then(|| presence.translate_y.spring(offset_y, spring));
                    let s_end = ((enter_scale - 1.0).abs() > 0.001)
                        .then(|| presence.scale.spring(enter_scale, spring));
                    x_end.or(y_end).or(s_end).unwrap_or(opacity_end)
                };

                let gone = move || {
                    if presence.generation.try_with(|g| *g == generation) == Some(true)
                        && presence.closing.try_with(|c| replace(c, false)) == Some(true)
                    {
                        let _ = presence.shown.try_set(false);
                    }
                };
                spawn(async move {
                    end.await;
                    gone();
                });
                set_timeout(Duration::from_millis(OVERLAY_EXIT_CAP_MS), gone);
            }
        });
    });

    presence
}
