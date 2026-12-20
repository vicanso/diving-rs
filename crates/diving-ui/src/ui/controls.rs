//! Styled checkboxes, switches, selects, and segmented controls built over `nsh_base`.

use std::rc::Rc;

use nsh_base::{
    SelectEntry, SelectItem, ToggleGroupElement, ToolbarElement, ToolbarGroupElement, checkbox,
    number_input, select, switch, tab, tabs, theme, toggle, toggle_group, toolbar, toolbar_group,
    toolbar_separator,
};
use nsh_core::element::{IntoProp, StyleRefinement};
use nsh_core::geometry::Axis;
use nsh_core::prelude::*;

use crate::ui::button::UiSize;
use crate::ui::icons::{IconName, ui_icon};
use crate::ui::motion::{
    FAST, INSTANT, PRESS_BTN_SCALE, PRESS_MS, fade_dur, press_scale, tactile_spring,
};
use crate::ui::overlay::popup_surface;
use crate::ui::theme::{
    border_strong, font_mono_family, is_terminal, macos_popover_popup_props, radius_control,
    radius_inset, secondary_hover, specular_edge, surface_elevated, switch_thumb, switch_track,
    windows_popup_props,
};
use crate::ui::typography::typo_micro_label;

/// Option descriptor for segmented controls.
#[derive(Clone)]
pub struct SegmentOption<T: Clone + PartialEq + 'static> {
    pub value: T,
    pub label: Reactive<SharedString>,
}

impl<T: Clone + PartialEq + 'static> SegmentOption<T> {
    pub fn new(value: T, label: impl IntoReactive<SharedString>) -> Self {
        Self {
            value,
            label: label.into_reactive(),
        }
    }
}

/// Styled checkbox supporting checked, unchecked, and indeterminate states.
pub fn ui_checkbox(
    label: impl IntoReactive<SharedString>,
    checked: impl IntoReactive<bool>,
    indeterminate: impl IntoReactive<bool>,
    disabled: impl IntoReactive<bool>,
    on_change: impl Fn(bool) + 'static,
) -> impl IntoElement {
    let checked = checked.into_reactive();
    let indeterminate = indeterminate.into_reactive();
    let disabled = disabled.into_reactive();
    let mark_checked = checked.clone();
    let mark_ind = indeterminate.clone();

    checkbox()
        .checked(move || checked.get())
        .indeterminate(move || indeterminate.get())
        .disabled(move || disabled.get())
        .on_change(move |next: &bool| on_change(*next))
        .flex_row()
        .items_center()
        .gap_2()
        .py_1()
        .rounded(radius_inset)
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .disabled_style(|s| s.opacity(0.5))
        .indicator_style(|s| {
            s.size(px(16.0))
                .items_center()
                .justify_center()
                .rounded(radius_inset)
                .border_1()
                .border_color(move || theme().input)
                .bg(move || theme().card)
                .transition_colors()
                .duration(move || fade_dur(INSTANT))
                .checked(|s| {
                    s.bg(move || theme().primary)
                        .border_color(move || theme().primary)
                })
                .indeterminate(|s| {
                    s.bg(move || theme().primary)
                        .border_color(move || theme().primary)
                })
        })
        .indicator(
            text(move || {
                if mark_ind.get() {
                    "−"
                } else if mark_checked.get() {
                    "✓"
                } else {
                    ""
                }
            })
            .text_xs()
            .font_weight(FontWeight::BOLD)
            .text_color(move || theme().primary_foreground),
        )
        .child(text(label).text_sm().text_color(move || theme().foreground))
}

/// Styled on/off switch with smooth thumb slide (respecting reduced motion).
pub fn ui_switch(
    label: impl IntoReactive<SharedString>,
    checked: impl IntoReactive<bool>,
    disabled: impl IntoReactive<bool>,
    on_change: impl Fn(bool) + 'static,
) -> impl IntoElement {
    let checked = checked.into_reactive();
    let disabled = disabled.into_reactive();
    switch()
        .checked(move || checked.get())
        .disabled(move || disabled.get())
        .on_change(move |next: &bool| on_change(*next))
        .flex_row()
        .items_center()
        .gap_2()
        .py_1()
        .rounded(radius_control)
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .disabled_style(|s| s.opacity(0.5))
        .track_style(|s| {
            s.w(px(36.0))
                .h(px(20.0))
                .p(px(2.0))
                .rounded_full()
                .bg(switch_track)
                .border_1()
                .border_color(border_strong)
                .transition_colors()
                .duration(move || fade_dur(FAST))
                .checked(|s| {
                    s.bg(move || theme().primary)
                        .border_color(move || theme().primary)
                })
        })
        .thumb_style(|s| {
            s.size(px(14.0))
                .rounded_full()
                .bg(switch_thumb)
                .shadow_xs()
                .style_when(
                    move || !reduce_motion(),
                    |s| s.transition_transform().ease_spring(tactile_spring()),
                )
                .style_when(reduce_motion, |s| s.transition_none())
                .checked(|s| s.translate_x(px(16.0)))
        })
        .child(text(label).text_sm().text_color(move || theme().foreground))
}

#[allow(clippy::too_many_arguments)]
fn build_select<M>(
    items: impl IntoProp<Vec<SelectItem>, M>,
    value: impl IntoReactive<Option<SharedString>>,
    placeholder: impl IntoReactive<SharedString>,
    accessibility_label: impl Into<SharedString>,
    size: UiSize,
    disabled: impl IntoReactive<bool>,
    bordered: bool,
    on_change: impl Fn(Option<SharedString>) + 'static,
) -> impl IntoElement {
    let items = items.into_prop();
    let value = value.into_reactive();
    let placeholder = placeholder.into_reactive();
    let disabled = disabled.into_reactive();

    let display_items = items.clone();
    let display_value = value.clone();
    let display_placeholder = placeholder.clone();

    let trigger_label = move || -> SharedString {
        if let Some(selected_val) = display_value.get() {
            let list = display_items.get();
            if let Some(found) = list.iter().find(|item| item.value == selected_val) {
                return found.title.clone();
            }
            return selected_val;
        }
        display_placeholder.get()
    };

    let trigger = view()
        .flex_row()
        .items_center()
        .justify_between()
        .min_h(size.min_height())
        .px(size.horizontal_padding())
        .gap(size.gap())
        .rounded(move || size.radius())
        .transition_colors()
        .duration(move || fade_dur(INSTANT))
        .when(bordered, |el| {
            el.bg(move || theme().card)
                .border_1()
                .border_color(move || theme().input)
                .hover(|s| s.bg(move || theme().accent).border_color(border_strong))
        })
        .when(!bordered, |el| {
            el.bg(transparent_black)
                .hover(|s| s.bg(move || theme().accent))
        })
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .disabled_style(|s| s.opacity(0.5))
        .child(
            text(trigger_label)
                .text_size(size.font_size())
                .number_of_lines(1)
                .text_color(move || theme().foreground),
        )
        .child(ui_icon(
            IconName::ChevronDown,
            size.icon_size(),
            move || theme().muted_foreground,
        ));

    select()
        .items(move || items.get())
        .value(move || value.get())
        .disabled(move || disabled.get())
        .accessibility_label(accessibility_label.into())
        .on_change(move |next: &Option<SharedString>| on_change(next.clone()))
        .offset(px(4.0))
        .popup_style(|s| popup_surface(s).origin_top())
        .popup_macos(macos_popover_popup_props())
        .popup_windows(windows_popup_props())
        .popup_starting_style(|s| {
            s.opacity(0.0).style_when(
                move || !reduce_motion(),
                |s| s.scale(0.96).translate_y(px(-4.0)),
            )
        })
        .popup_ending_style(|s| {
            s.opacity(0.0).style_when(
                move || !reduce_motion(),
                |s| s.scale(0.96).translate_y(px(-4.0)),
            )
        })
        .item_class("focus:bg-accent selected:bg-accent selected:font-medium disabled:opacity-45")
        .item_style(|s| s.rounded(radius_inset))
        .render_item(|item: &SelectEntry| {
            view().px_2p5().py_1p5().child(
                text(item.title.clone())
                    .text_sm()
                    .text_color(move || theme().popover_foreground),
            )
        })
        .trigger(trigger)
}

/// Styled dropdown selector sharing trigger geometry with `ui_input` and `ui_button`.
pub fn ui_select<M>(
    items: impl IntoProp<Vec<SelectItem>, M>,
    value: impl IntoReactive<Option<SharedString>>,
    placeholder: impl IntoReactive<SharedString>,
    accessibility_label: impl Into<SharedString>,
    size: UiSize,
    disabled: impl IntoReactive<bool>,
    on_change: impl Fn(Option<SharedString>) + 'static,
) -> impl IntoElement {
    build_select(
        items,
        value,
        placeholder,
        accessibility_label,
        size,
        disabled,
        true,
        on_change,
    )
}

/// Borderless transparent selector for unified composite command bars.
pub fn ui_borderless_select<M>(
    items: impl IntoProp<Vec<SelectItem>, M>,
    value: impl IntoReactive<Option<SharedString>>,
    placeholder: impl IntoReactive<SharedString>,
    accessibility_label: impl Into<SharedString>,
    size: UiSize,
    disabled: impl IntoReactive<bool>,
    on_change: impl Fn(Option<SharedString>) + 'static,
) -> impl IntoElement {
    build_select(
        items,
        value,
        placeholder,
        accessibility_label,
        size,
        disabled,
        false,
        on_change,
    )
}

/// Compact segmented control with shared outer silhouette and single sliding highlight indicator.
pub fn ui_segmented<T: Clone + PartialEq + 'static>(
    options: Vec<SegmentOption<T>>,
    current: impl IntoReactive<T>,
    size: UiSize,
    accessibility_label: impl Into<SharedString>,
    on_change: impl Fn(T) + 'static,
) -> impl IntoElement {
    let current = current.into_reactive();
    let on_change = Rc::new(on_change);

    tabs()
        .accessibility_label(accessibility_label.into())
        .self_start()
        .flex_row()
        .items_center()
        .p(px(2.0))
        .gap_0p5()
        .rounded(move || size.radius())
        .bg(move || theme().muted)
        .border_1()
        .border_color(move || theme().border)
        .indicator_style(|s| {
            let base = s
                .top(px(2.0))
                .bottom(px(2.0))
                .rounded(radius_inset)
                .bg(surface_elevated)
                .border_1()
                .border_color(move || theme().border)
                .shadow_xs();
            if is_terminal() {
                base
            } else {
                base.border_t_color(specular_edge)
            }
        })
        .children(options.into_iter().map(move |opt| {
            let value = opt.value;
            let cur_sel = current.clone();
            let cur_txt = current.clone();
            let val_txt = value.clone();
            let val_press = value.clone();
            let on_change = on_change.clone();
            tab()
                .selected(move || cur_sel.get() == value)
                .on_press(move || on_change(val_press.clone()))
                .min_h(px((size.min_height().0 - 4.0).max(18.0)))
                .px_2p5()
                .flex_row()
                .items_center()
                .justify_center()
                .rounded(radius_inset)
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .child(
                    typo_micro_label(text(opt.label))
                        .text_size(size.font_size())
                        .text_color(move || {
                            if cur_txt.get() == val_txt {
                                theme().foreground
                            } else {
                                theme().muted_foreground
                            }
                        }),
                )
        }))
}

/// Two-state toggle button built over `nsh_base::toggle` with `aria-pressed` semantics.
pub fn ui_toggle(
    label: impl IntoReactive<SharedString>,
    pressed: impl IntoReactive<bool>,
    size: UiSize,
    icon: Option<IconName>,
    disabled: impl IntoReactive<bool>,
    on_change: impl Fn(bool) + 'static,
) -> impl IntoElement {
    let label = label.into_reactive();
    let pressed = pressed.into_reactive();
    let disabled = disabled.into_reactive();
    let icon_pressed = pressed.clone();
    let text_pressed = pressed.clone();

    toggle()
        .pressed(move || pressed.get())
        .disabled(move || disabled.get())
        .on_change(move |next: &bool| on_change(*next))
        .min_h(size.min_height())
        .px(size.horizontal_padding())
        .py_1()
        .flex_row()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .gap(size.gap())
        .rounded(move || size.radius())
        .transition_all()
        .duration(move || fade_dur(PRESS_MS))
        .ease_out()
        .pressed_style(|s| s.bg(move || theme().secondary))
        .hover(|s| s.bg(move || theme().accent))
        .active(|s| press_scale(s.bg(secondary_hover), PRESS_BTN_SCALE))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .disabled_style(|s| s.opacity(0.5))
        .when_some(icon, |el, icon_name| {
            let p = icon_pressed.clone();
            el.child(ui_icon(icon_name, size.icon_size(), move || {
                if p.get() {
                    theme().secondary_foreground
                } else {
                    theme().muted_foreground
                }
            }))
        })
        .child(
            text(label)
                .text_size(size.font_size())
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || {
                    if text_pressed.get() {
                        theme().secondary_foreground
                    } else {
                        theme().foreground
                    }
                }),
        )
}

/// Logical roving-focus toggle group built over `nsh_base::toggle_group`.
pub fn ui_toggle_group(axis: Option<Axis>) -> ToggleGroupElement {
    toggle_group().axis(axis).flex_row().items_center().gap_1()
}

/// Accessible horizontal toolbar container with roving arrow-key navigation (`nsh_base::toolbar`).
pub fn ui_toolbar(accessibility_label: impl Into<SharedString>) -> ToolbarElement {
    toolbar()
        .axis(Axis::Horizontal)
        .accessibility_label(accessibility_label.into())
        .flex_row()
        .items_center()
}

/// Grouped set of related controls within a `ui_toolbar` (`nsh_base::toolbar_group`).
pub fn ui_toolbar_group(accessibility_label: impl Into<SharedString>) -> ToolbarGroupElement {
    toolbar_group()
        .accessibility_label(accessibility_label.into())
        .flex_row()
        .items_center()
}

/// Hairline vertical divider between logical runs in a `ui_toolbar` (`nsh_base::toolbar_separator`).
pub fn ui_toolbar_separator() -> impl IntoElement {
    toolbar_separator().when(!is_terminal(), |s| {
        s.w(px(1.0)).h(px(18.0)).mx_0p5().bg(move || theme().border)
    })
}

/// Styled numeric stepper/input built over `nsh_base::number_input`, matching `UiSize` height and
/// semantic input chrome on Desktop/Web and compact inline `- N +` framing in Terminal.
#[allow(clippy::too_many_arguments)]
pub fn ui_number_input(
    value: impl IntoReactive<Option<f64>>,
    min: Option<f64>,
    max: Option<f64>,
    step: f64,
    accessibility_label: impl IntoReactive<SharedString>,
    size: UiSize,
    disabled: impl IntoReactive<bool>,
    on_change: impl Fn(Option<f64>) + 'static,
    on_submit: impl Fn(Option<f64>) + 'static,
) -> impl IntoElement {
    let value = value.into_reactive();
    let a11y = accessibility_label.into_reactive();
    let disabled = disabled.into_reactive();
    let terminal = is_terminal();
    let step_btn_extent = size.min_height() - px(2.0);
    let step_btn_class = "hover:bg-accent active:bg-secondary disabled:opacity-35";

    let step_button_style = move |s: StyleRefinement, is_increment: bool| {
        let base = s
            .items_center()
            .justify_center()
            .transition_colors()
            .duration(move || fade_dur(INSTANT));
        if terminal {
            base.px_1().min_h(step_btn_extent)
        } else {
            let bordered = base
                .w(step_btn_extent)
                .h(step_btn_extent)
                .border_color(move || theme().border);
            if is_increment {
                bordered.border_l_1()
            } else {
                bordered.border_r_1()
            }
        }
    };

    number_input()
        .value(move || value.get())
        .min(min)
        .max(max)
        .step(step)
        .disabled(move || disabled.get())
        .accessibility_label(move || Some(a11y.get()))
        .on_change(move |next: &Option<f64>| on_change(*next))
        .on_submit(move |next: &Option<f64>| on_submit(*next))
        .flex_row()
        .items_center()
        .min_h(size.min_height())
        .rounded(move || size.radius())
        .bg(move || theme().card)
        .border_1()
        .border_color(move || theme().input)
        .overflow_hidden()
        .transition_colors()
        .duration(move || fade_dur(INSTANT))
        .hover(|s| s.border_color(border_strong))
        .focus_within(|s| s.border_color(move || theme().ring))
        .disabled_style(|s| s.opacity(0.5))
        .input_style(move |s| {
            s.min_w(if terminal { px(28.0) } else { px(38.0) })
                .w(if terminal { px(36.0) } else { px(44.0) })
                .px_1()
                .text_center()
                .text_size(size.font_size())
                .font_family(font_mono_family())
                .tabular_nums()
                .text_color(move || theme().foreground)
                .placeholder_color(move || theme().muted_foreground)
                .caret_color(move || theme().primary)
                .selection_color(move || theme().primary.opacity(0.24))
        })
        .decrement_button(ui_icon(IconName::Minus, size.icon_size(), move || {
            theme().muted_foreground
        }))
        .decrement_button_class(step_btn_class)
        .decrement_button_style(move |s| step_button_style(s, false))
        .increment_button(ui_icon(IconName::Plus, size.icon_size(), move || {
            theme().muted_foreground
        }))
        .increment_button_class(step_btn_class)
        .increment_button_style(move |s| step_button_style(s, true))
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::time::{Duration, Instant};

    use nsh_core::{
        GlassEffect, MountItem, NodeId, ViewStyle, WindowsBackdrop, WindowsBackdropMaterial,
    };
    use nsh_engine::{EngineConfig, Environment, Idiom, Os, Root};
    use nsh_testing::{Headless, Screen, start, windowed_root};

    use super::*;
    use crate::ui::app_tokens;

    #[component]
    fn SelectBackdropHarness() -> impl IntoElement {
        let selected = signal(Some(SharedString::from("amd64")));
        view().flex_1().child(ui_select(
            vec![
                SelectItem::new("amd64", "linux/amd64"),
                SelectItem::new("arm64", "linux/arm64"),
            ],
            selected,
            "Select arch",
            "Architecture selector",
            UiSize::Md,
            false,
            move |next| selected.set(next),
        ))
    }

    fn capture_open_select_styles(idiom: Idiom) -> Vec<ViewStyle> {
        let config = EngineConfig {
            environment: Environment {
                os: Os::MacOs,
                idiom,
                ..Default::default()
            },
            viewport: Size::new(Points(800.0), Points(600.0)),
            ..EngineConfig::new(Root::of::<SelectBackdropHarness>().tokens(app_tokens()))
        };
        let (engine, batches) = start(config).expect("start select backdrop harness");
        let mut screen = Screen::default();
        let mut styles: HashMap<NodeId, ViewStyle> = HashMap::new();
        let deadline = Instant::now() + Duration::from_secs(3);

        while !screen.shows("linux/amd64") {
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .expect("timed out waiting for SelectBackdropHarness mount");
            let batch = batches
                .recv_timeout(remaining)
                .expect("receive initial mount batch");
            for item in &batch.items {
                if let MountItem::ViewStyle { id, style } = item {
                    styles.insert(*id, (**style).clone());
                }
            }
            screen.apply(&batch);
        }

        let trigger = screen
            .press_target("label:Architecture selector")
            .expect("resolve select press target")
            .expect("select trigger has press target");
        engine
            .control()
            .dispatch_event(trigger, EventKind::Press, EventPayload::None);

        while !screen.shows("linux/arm64") {
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .expect("timed out waiting for Select popup mount");
            let batch = batches
                .recv_timeout(remaining)
                .expect("receive popup mount batch");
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
    fn select_popup_wires_native_backdrops_on_desktop_and_noops_in_terminal() {
        let mut expected_macos = MacOsBackdrop::default();
        expected_macos.material = MacOsBackdropMaterial::Popover;
        expected_macos.blending = MacOsBackdropBlending::BehindWindow;
        expected_macos.state = MacOsBackdropState::Active;

        let mut expected_windows = WindowsBackdrop::default();
        expected_windows.material = WindowsBackdropMaterial::Blur;

        let desktop_styles = capture_open_select_styles(Idiom::Desktop);
        assert!(desktop_styles.iter().any(|style| {
            style.macos_backdrop == Some(expected_macos)
                && style.windows_backdrop == Some(expected_windows)
                && style.glass_effect == GlassEffect::Regular
        }));

        let terminal_styles = capture_open_select_styles(Idiom::Terminal);
        assert!(
            terminal_styles
                .iter()
                .all(|style| style.macos_backdrop.is_none()
                    && style.windows_backdrop.is_none()
                    && style.glass_effect == GlassEffect::None)
        );
    }

    #[component]
    fn NumberInputHarness() -> impl IntoElement {
        let count = signal(Some(2.0_f64));
        let submits = signal(0_u32);
        view()
            .flex_col()
            .gap_2()
            .child(ui_number_input(
                count,
                Some(1.0),
                Some(99.0),
                1.0,
                "Layer count",
                UiSize::Sm,
                false,
                move |next| {
                    if let Some(v) = next
                        && v.is_finite()
                        && (1.0..=99.0).contains(&v)
                    {
                        count.set(Some(v));
                    }
                },
                move |_| submits.update(|n| *n += 1),
            ))
            .child(text(move || {
                format!(
                    "Count={} Submits={}",
                    count.get().unwrap_or(0.0),
                    submits.get()
                )
            }))
    }

    fn start_number_input_harness(idiom: Idiom) -> Headless {
        let config = EngineConfig {
            environment: Environment {
                os: Os::MacOs,
                idiom,
                ..Default::default()
            },
            viewport: Size::new(Points(800.0), Points(480.0)),
            ..EngineConfig::new(windowed_root::<NumberInputHarness>().tokens(app_tokens()))
        };
        let mut app = Headless::start(config).expect("start NumberInputHarness");
        app.wait_for_within("Count=2 Submits=0", Duration::from_secs(3))
            .expect("initial NumberInputHarness mounted");
        app
    }

    #[test]
    fn number_input_steps_and_clamps_on_desktop() {
        let mut app = start_number_input_harness(Idiom::Desktop);
        assert_eq!(app.screen().count("role:spinbutton").unwrap(), 1);
        assert_eq!(
            app.screen().input_text("label:Layer count").unwrap(),
            Some("2")
        );

        // Focus field and step via Up/Down keys.
        app.type_text("label:Layer count", "").unwrap();
        app.press_key("up").unwrap();
        app.wait_for_within("Count=3 Submits=0", Duration::from_secs(2))
            .expect("up key increments to 3");
        app.press_key("down").unwrap();
        app.wait_for_within("Count=2 Submits=0", Duration::from_secs(2))
            .expect("down key decrements to 2");

        // Typing out-of-range > max clamps cleanly on submit.
        app.clear("label:Layer count").unwrap();
        app.type_text("label:Layer count", "250").unwrap();
        app.submit("label:Layer count").unwrap();
        app.wait_for_within("Count=99 Submits=1", Duration::from_secs(2))
            .expect("submit clamps out-of-range 250 to max 99");
        assert_eq!(
            app.screen().input_text("label:Layer count").unwrap(),
            Some("99")
        );
    }

    #[test]
    fn number_input_renders_and_steps_in_terminal_idiom() {
        let mut app = start_number_input_harness(Idiom::Terminal);
        app.wait_for_within("text:+", Duration::from_secs(2))
            .expect("terminal increment glyph rendered");
        assert!(app.shows("-"));

        app.press("text:+").expect("press terminal increment glyph");
        app.wait_for_within("Count=3 Submits=0", Duration::from_secs(2))
            .expect("terminal increment updates value to 3");

        app.press("text:-").expect("press terminal decrement glyph");
        app.wait_for_within("Count=2 Submits=0", Duration::from_secs(2))
            .expect("terminal decrement updates value to 2");
    }
}
