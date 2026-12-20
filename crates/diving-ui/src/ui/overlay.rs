//! Unified popup surfaces, menus, context menus, tooltips, dialogs, sheets, and banners.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub use nsh_base::{
    Anchor, SwipeDirection, ToastManager, ToastMotion, ToastOptions, ToastStackState,
    ToastTransitionStatus,
};
use nsh_base::{
    CommandEntry, CommandGroup, CommandItem as BaseCommandItem, ContextMenuElement,
    ContextMenuEvents, HandleEdge, MenuElement, MenuEvent, PopoverEvent, ResizeHandleState,
    SheetEvent, ToastElement, ToastStackElement, TooltipElement, alert_dialog, command,
    context_menu, dialog, menu, menu_item, menu_separator, popover, resize_handle, sheet, theme,
    toast, toast_stack, tooltip,
};
use nsh_core::GlassEffect;
use nsh_core::element::{IntoProp, StyleRefinement};
use nsh_core::geometry::Axis;
use nsh_core::prelude::*;

use crate::ui::button::{ButtonVariant, UiSize, ui_icon_button};
use crate::ui::icons::{IconName, ui_icon};
use crate::ui::motion::{
    FAST, INSTANT, OverlayMotionConfig, drawer_presence, fade_dur, overlay_presence,
};
use crate::ui::theme::{
    ambient_lang_signal, apply_frosted_sheet_surface, backdrop_scrim, border_strong, danger,
    danger_soft, font_mono_family, frosted_popover_style, info, info_soft, is_terminal,
    localized_ui_label, macos_menu_popup_props, macos_popover_popup_props, popover_glass,
    radius_control, radius_inset, radius_lg, specular_edge, success, success_soft, warning,
    warning_soft, windows_popup_props,
};
use crate::ui::typography::{typo_heading, typo_micro_label, typo_section_label};

/// Re-exported command entry builder for `ui_command_palette`.
pub type CommandItem = BaseCommandItem;

/// Shared surface styling applied uniformly across menus, popovers, and selects.
pub fn popup_surface(s: StyleRefinement) -> StyleRefinement {
    frosted_popover_style(s)
        .min_w(px(188.0))
        .p_1()
        .rounded(radius_control)
        .shadow_lg()
        .transition_all()
        .duration(move || fade_dur(FAST))
        .ease_out()
}

fn anchored_popup_edge(s: StyleRefinement, offset_y: f32) -> StyleRefinement {
    s.opacity(0.0).style_when(
        move || !reduce_motion(),
        move |s| {
            let s = s.scale(0.96);
            if offset_y.abs() > 0.0 {
                s.translate_y(px(offset_y))
            } else {
                s
            }
        },
    )
}

fn popover_origin(s: StyleRefinement, align: Align) -> StyleRefinement {
    match align {
        Align::Start => s.origin_top_left(),
        Align::Center => s.origin_top(),
        Align::End => s.origin_top_right(),
    }
}

#[derive(Default)]
struct MenuOverlayTracker {
    open_menus: usize,
    next_id: u64,
    listeners: Vec<(u64, Signal<bool>)>,
}

thread_local! {
    static MENU_OVERLAY_TRACKER: RefCell<MenuOverlayTracker> =
        RefCell::new(MenuOverlayTracker::default());
}

fn adjust_open_menu_count(delta: isize) {
    MENU_OVERLAY_TRACKER.with(|cell| {
        let mut tracker = cell.borrow_mut();
        tracker.open_menus = tracker.open_menus.saturating_add_signed(delta);
        let any_open = tracker.open_menus > 0;
        tracker.listeners.retain(|(_, sig)| sig.try_set(any_open));
    });
}

/// Subscribes the current reactive owner to whether any [`ui_menu`] popup is currently open.
pub(crate) fn subscribe_any_menu_open() -> Signal<bool> {
    let initial = MENU_OVERLAY_TRACKER.with(|cell| cell.borrow().open_menus > 0);
    let open = signal(initial);
    let id = MENU_OVERLAY_TRACKER.with(|cell| {
        let mut tracker = cell.borrow_mut();
        let id = tracker.next_id;
        tracker.next_id = tracker.next_id.wrapping_add(1);
        tracker.listeners.push((id, open));
        id
    });
    cleanup(move || {
        MENU_OVERLAY_TRACKER.with(|cell| {
            cell.borrow_mut()
                .listeners
                .retain(|(entry_id, _)| *entry_id != id);
        });
    });
    open
}

fn track_menu_open_state() -> Rc<dyn Fn(bool)> {
    let is_open = Rc::new(Cell::new(false));
    let sync_open: Rc<dyn Fn(bool)> = Rc::new(move |next: bool| {
        if is_open.replace(next) != next {
            adjust_open_menu_count(if next { 1 } else { -1 });
        }
    });
    let cleanup_sync = sync_open.clone();
    cleanup(move || cleanup_sync(false));
    sync_open
}

fn grabber_pill() -> impl IntoElement {
    view()
        .w(px(36.0))
        .h(px(4.0))
        .rounded_full()
        .bg(border_strong)
}

/// Styled anchored menu built over `nsh_base::menu`.
pub fn ui_menu(trigger: impl IntoElement) -> MenuElement {
    let sync_open = track_menu_open_state();
    let on_change_sync = sync_open.clone();
    let on_open_sync = sync_open.clone();
    let on_close_sync = sync_open;

    menu()
        .offset(px(4.0))
        .popup_style(|s| popup_surface(s).origin_top_left())
        .popup_macos(macos_menu_popup_props())
        .popup_windows(windows_popup_props())
        .popup_starting_style(|s| anchored_popup_edge(s, -4.0))
        .popup_ending_style(|s| anchored_popup_edge(s, -4.0))
        .backdrop_style(|s| s.bg(|| AdaptiveColor::from(backdrop_scrim())))
        .grabber(true)
        .grabber_style(|s| s.w_full().py_2().items_center().justify_center())
        .grabber_content(grabber_pill())
        .on_open_change(move |event: &MenuEvent| {
            if let MenuEvent::OpenChange(next, _) = event {
                on_change_sync(*next);
            }
        })
        .on_open(move || on_open_sync(true))
        .on_close(move || on_close_sync(false))
        .trigger(trigger)
}

/// Styled right-click context menu using `nsh_base::ContextMenuEvents`.
pub fn ui_context_menu(
    trigger: impl IntoElement,
    on_open_change: impl Fn(&ContextMenuEvents) + 'static,
) -> ContextMenuElement {
    let sync_open = track_menu_open_state();
    let on_change_sync = sync_open.clone();
    let on_open_sync = sync_open.clone();
    let on_close_sync = sync_open;

    context_menu()
        .popup_style(|s| popup_surface(s).origin_top_left())
        .popup_macos(macos_menu_popup_props())
        .popup_windows(windows_popup_props())
        .popup_starting_style(|s| anchored_popup_edge(s, 0.0))
        .popup_ending_style(|s| anchored_popup_edge(s, 0.0))
        .backdrop_style(|s| s.bg(|| AdaptiveColor::from(backdrop_scrim())))
        .grabber(true)
        .grabber_style(|s| s.w_full().py_2().items_center().justify_center())
        .grabber_content(grabber_pill())
        .on_open_change(move |event: &ContextMenuEvents| {
            if let ContextMenuEvents::OpenChange(next, _) = event {
                on_change_sync(*next);
            }
            on_open_change(event);
        })
        .on_open(move || on_open_sync(true))
        .on_close(move || on_close_sync(false))
        .trigger(trigger)
}

fn styled_menu_item_row(
    label: impl IntoReactive<SharedString>,
    icon: Option<IconName>,
    shortcut: Option<&'static str>,
    disabled: impl IntoReactive<bool>,
    destructive: bool,
    on_select: impl Fn() + 'static,
) -> impl IntoElement {
    let label = label.into_reactive();
    let a11y_label = label.clone();
    let disabled = disabled.into_reactive();
    let shortcut_label = shortcut.map(|s| SharedString::from(format_shortcut_hint(s)));
    let hover_bg = move || {
        if destructive {
            danger_soft()
        } else {
            theme().accent
        }
    };

    menu_item()
        .accessibility_label(move || a11y_label.get())
        .disabled(disabled)
        .destructive(destructive)
        .on_select(on_select)
        .px_2p5()
        .py_1p5()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_3()
        .rounded(radius_inset)
        .transition_colors()
        .duration(move || fade_dur(INSTANT))
        .hover(move |s| s.bg(hover_bg))
        .active(move |s| s.bg(hover_bg))
        .focus_visible(move |s| s.bg(hover_bg))
        .disabled_style(|s| s.opacity(0.45))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .when_some(icon, |row, name| {
                    row.child(ui_icon(name, px(14.0), move || {
                        if destructive {
                            danger()
                        } else {
                            theme().muted_foreground
                        }
                    }))
                })
                .child(text(label).text_sm().text_color(move || {
                    if destructive {
                        danger()
                    } else {
                        theme().popover_foreground
                    }
                })),
        )
        .when_some(shortcut_label, |row, hint| {
            row.child(
                text(hint)
                    .text_xs()
                    .font_family(font_mono_family())
                    .text_color(move || theme().muted_foreground),
            )
        })
}

/// Styled item inside `ui_menu` or `ui_context_menu`.
pub fn ui_menu_item(
    label: impl IntoReactive<SharedString>,
    icon: Option<IconName>,
    shortcut: Option<&'static str>,
    disabled: impl IntoReactive<bool>,
    on_select: impl Fn() + 'static,
) -> impl IntoElement {
    styled_menu_item_row(label, icon, shortcut, disabled, false, on_select)
}

/// Styled destructive item inside `ui_menu` or `ui_context_menu`.
pub fn ui_destructive_menu_item(
    label: impl IntoReactive<SharedString>,
    icon: Option<IconName>,
    shortcut: Option<&'static str>,
    disabled: impl IntoReactive<bool>,
    on_select: impl Fn() + 'static,
) -> impl IntoElement {
    styled_menu_item_row(label, icon, shortcut, disabled, true, on_select)
}

/// Styled checkable toggle item inside `ui_menu`.
pub fn ui_check_menu_item(
    label: impl IntoReactive<SharedString>,
    checked: impl IntoReactive<bool>,
    disabled: impl IntoReactive<bool>,
    on_toggle: impl Fn(bool) + 'static,
) -> impl IntoElement {
    let label = label.into_reactive();
    let a11y_label = label.clone();
    let checked = checked.into_reactive();
    let checked_prop = checked.clone();
    let checked_mark = checked.clone();
    let checked_press = checked;
    let disabled = disabled.into_reactive();
    menu_item()
        .accessibility_label(move || a11y_label.get())
        .checked(move || Some(checked_prop.get()))
        .disabled(disabled)
        .on_select(move || on_toggle(!untracked(|| checked_press.get())))
        .px_2p5()
        .py_1p5()
        .flex_row()
        .items_center()
        .gap_2()
        .rounded(radius_inset)
        .transition_colors()
        .duration(move || fade_dur(INSTANT))
        .hover(|s| s.bg(move || theme().accent))
        .active(|s| s.bg(move || theme().accent))
        .focus_visible(|s| s.bg(move || theme().accent))
        .disabled_style(|s| s.opacity(0.45))
        .indicator_style(|s| {
            s.size(px(14.0))
                .flex_shrink_0()
                .items_center()
                .justify_center()
        })
        .indicator(when(
            move || checked_mark.get(),
            move || ui_icon(IconName::Check, px(14.0), move || theme().primary),
        ))
        .child(
            text(label)
                .text_sm()
                .text_color(move || theme().popover_foreground),
        )
}

/// Formats shortcut strings like `"mod+shift+o"` using `nsh_core::prelude::key_label`.
pub fn format_shortcut_hint(raw: &str) -> String {
    key_label(raw)
}

/// Hairline separator between menu groups.
pub fn ui_menu_separator() -> impl IntoElement {
    menu_separator()
        .h(px(1.0))
        .my_1()
        .bg(move || theme().border)
}

/// Styled anchored popover built over `nsh_base::popover`.
pub fn ui_popover(
    trigger: impl IntoElement,
    content: impl Fn() -> AnyElement + 'static,
) -> impl IntoElement {
    popover()
        .offset(px(6.0))
        .margin(px(8.0))
        .popup_style(|s| popover_origin(popup_surface(s), Align::Center))
        .popup_macos(macos_popover_popup_props())
        .popup_windows(windows_popup_props())
        .popup_starting_style(|s| anchored_popup_edge(s, -4.0))
        .popup_ending_style(|s| anchored_popup_edge(s, -4.0))
        .trigger(trigger)
        .child(content())
}

/// Controlled styled popover with explicit alignment and open-state synchronization.
pub fn ui_popover_controlled(
    open: Signal<bool>,
    align: Align,
    trigger: impl IntoElement,
    content: impl Fn() -> AnyElement + 'static,
) -> impl IntoElement {
    let sync_open = track_menu_open_state();
    let on_change_sync = sync_open.clone();
    let on_open_sync = sync_open.clone();
    let on_close_sync = sync_open;

    popover()
        .open(move || Some(open.get()))
        .align(align)
        .offset(px(6.0))
        .margin(px(8.0))
        .popup_style(move |s| popover_origin(popup_surface(s), align))
        .popup_macos(macos_popover_popup_props())
        .popup_windows(windows_popup_props())
        .popup_starting_style(|s| anchored_popup_edge(s, -4.0))
        .popup_ending_style(|s| anchored_popup_edge(s, -4.0))
        .on_open_change(move |event: &PopoverEvent| {
            if let PopoverEvent::OpenChange(next, _) = event {
                let _ = open.try_set(*next);
                on_change_sync(*next);
            }
        })
        .on_open(move || on_open_sync(true))
        .on_close(move || on_close_sync(false))
        .trigger(trigger)
        .child(content())
}

/// Styled hover/keyboard tooltip.
pub fn ui_tooltip(label: impl IntoReactive<SharedString>) -> TooltipElement {
    let label = label.into_reactive();
    let terminal = is_terminal();
    tooltip()
        .max_w(px(520.0))
        .px_2()
        .py_1()
        .rounded(radius_inset)
        .when(terminal, |el| {
            el.bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
        })
        .when(!terminal, |el| {
            el.bg(popover_glass)
                .backdrop_blur(px(14.0))
                .backdrop_saturate(1.6)
                .border_1()
                .border_color(move || theme().border)
                .border_t_color(specular_edge)
        })
        .shadow_md()
        .child(
            typo_micro_label(text(move || label.get()))
                .text_color(move || theme().popover_foreground),
        )
}

/// Styled left-aligned tooltip shown only when `enabled` is true and no menu or context menu is open.
pub fn ui_conditional_tooltip(
    label: impl IntoReactive<SharedString>,
    enabled: impl IntoReactive<bool>,
) -> TooltipElement {
    let enabled = enabled.into_reactive();
    let menu_open = subscribe_any_menu_open();
    ui_tooltip(label)
        .align(Align::Start)
        .disabled(move || !enabled.get() || menu_open.get())
}

/// Centered desktop modal dialog with scrim, Escape handling, header, body, and footer.
pub fn ui_dialog(
    open: Signal<bool>,
    title: impl IntoReactive<SharedString>,
    max_width: Points,
    body: impl Fn() -> AnyElement + 'static,
    footer: impl Fn() -> AnyElement + 'static,
) -> impl IntoElement {
    let title = title.into_reactive();
    let lang_sig = ambient_lang_signal();
    let presence = overlay_presence(open, OverlayMotionConfig::dialog());

    when(presence.shown, move || {
        let label_title = title.clone();
        let terminal = is_terminal();
        dialog()
            .label(move || label_title.get())
            .animation(ModalAnimation::None)
            .close_on_escape(false)
            .on_cancel(move || open.set(false))
            .flex_1()
            .items_center()
            .justify_center()
            .pointer_events(move || {
                if open.get() {
                    PointerEvents::Auto
                } else {
                    PointerEvents::None
                }
            })
            .py(move || {
                if window().height < px(600.0) {
                    px(12.0)
                } else {
                    px(24.0)
                }
            })
            .px(move || {
                if window().width < px(640.0) {
                    px(12.0)
                } else {
                    px(24.0)
                }
            })
            .child(
                view()
                    .absolute()
                    .inset_0()
                    .focusable(false)
                    .accessibility_elements_hidden(true)
                    .bind_opacity(&presence.scrim_opacity)
                    .bg(|| AdaptiveColor::from(backdrop_scrim()))
                    .on_press(move || open.set(false)),
            )
            .child(
                apply_frosted_sheet_surface(
                    view()
                        .bind_opacity(&presence.opacity)
                        .bind_translate_y(&presence.translate_y)
                        .bind_scale(&presence.scale)
                        .w_full()
                        .max_w(max_width)
                        .max_h(move || (window().height - px(24.0)).max(px(220.0)))
                        .flex_col()
                        .rounded(radius_lg)
                        .border_1()
                        .border_color(move || theme().border)
                        .when(!terminal, |v| v.border_t_color(specular_edge))
                        .shadow_xl()
                        .overflow_hidden()
                        .on_press(|| {}),
                    true,
                )
                .child(
                    view()
                        .flex_shrink_0()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .px_4()
                        .py_3()
                        .border_b_1()
                        .border_color(move || theme().border)
                        .child(
                            typo_heading(text(title.clone()))
                                .role(AccessibilityRole::Header)
                                .text_color(move || theme().card_foreground),
                        )
                        .child(ui_icon_button(
                            IconName::Close,
                            "Close dialog",
                            Some(move || localized_ui_label(lang_sig, "Close (Esc)", "关闭 (Esc)")),
                            ButtonVariant::Ghost,
                            UiSize::Sm,
                            false,
                            false,
                            move || open.set(false),
                        )),
                )
                .child(view().min_h(px(0.0)).p_4().child(body()))
                .child(
                    view()
                        .flex_shrink_0()
                        .flex_row()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .px_4()
                        .py_3()
                        .border_t_1()
                        .border_color(move || theme().border)
                        .bg(move || theme().muted)
                        .child(footer()),
                ),
            )
    })
}

/// Right-edge sliding inspection sheet built over `nsh_base::sheet`.
pub fn ui_sheet(
    open: Signal<bool>,
    title: impl IntoReactive<SharedString>,
    width: Points,
    body: impl Fn() -> AnyElement + 'static,
) -> impl IntoElement {
    let title = title.into_reactive();
    let label_title = title.clone();
    let lang_sig = ambient_lang_signal();
    sheet()
        .open(move || Some(open.get()))
        .side(Placement::Right)
        .accessibility_label(move || Some(label_title.get()))
        .on_open_change(move |ev: &SheetEvent| {
            if let SheetEvent::OpenChange(next, _) = ev {
                open.set(*next);
            }
        })
        .backdrop_style(|s| s.bg(|| AdaptiveColor::from(backdrop_scrim())))
        .popup_style(move |s| {
            let effective_width = if is_terminal() {
                px((window().width.0 - 32.0).clamp(320.0, width.0))
            } else {
                width
            };
            apply_frosted_sheet_surface(
                s.w(effective_width)
                    .h_full()
                    .flex_col()
                    .border_l_1()
                    .border_color(move || theme().border)
                    .shadow_2xl(),
                false,
            )
        })
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .px_4()
                .py_3()
                .border_b_1()
                .border_color(move || theme().border)
                .child(
                    typo_heading(text(title))
                        .role(AccessibilityRole::Header)
                        .number_of_lines(1)
                        .text_color(move || theme().card_foreground),
                )
                .child(ui_icon_button(
                    IconName::Close,
                    "Close sheet",
                    Some(move || localized_ui_label(lang_sig, "Close (Esc)", "关闭 (Esc)")),
                    ButtonVariant::Ghost,
                    UiSize::Sm,
                    false,
                    false,
                    move || open.set(false),
                )),
        )
        .child(view().flex_1().min_h(px(0.0)).p_4().child(body()))
}

/// Narrow-viewport bottom swipeable sheet with grabber and snap detents (`< 768 pt`).
pub fn ui_bottom_sheet(
    open: Signal<bool>,
    title: impl IntoReactive<SharedString>,
    body: impl Fn() -> AnyElement + 'static,
) -> impl IntoElement {
    let title = title.into_reactive();
    let label_title = title.clone();
    let lang_sig = ambient_lang_signal();
    let terminal = is_terminal();

    sheet()
        .open(move || Some(open.get()))
        .side(Placement::Bottom)
        .close_on_swipe(true)
        .detents(vec![
            SheetDetent::Fraction(percentage(0.68)),
            SheetDetent::Large,
        ])
        .grabber(true)
        .grabber_accessibility_label("Resize preview sheet")
        .grabber_style(|s| s.w_full().py_2().items_center().justify_center())
        .grabber_content(grabber_pill())
        .accessibility_label(move || Some(label_title.get()))
        .on_open_change(move |ev: &SheetEvent| {
            if let SheetEvent::OpenChange(next, _) = ev {
                open.set(*next);
            }
        })
        .backdrop_style(|s| s.bg(|| AdaptiveColor::from(backdrop_scrim())))
        .popup_style(move |s| {
            let styled = apply_frosted_sheet_surface(
                s.w_full()
                    .flex_col()
                    .rounded_t(radius_lg)
                    .border_t_1()
                    .border_color(move || theme().border)
                    .shadow_2xl()
                    .overflow_hidden(),
                true,
            );
            if terminal {
                styled
            } else {
                styled.border_t_color(specular_edge)
            }
        })
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .px_4()
                .py_3()
                .border_b_1()
                .border_color(move || theme().border)
                .child(
                    typo_heading(text(title))
                        .role(AccessibilityRole::Header)
                        .number_of_lines(1)
                        .text_color(move || theme().card_foreground),
                )
                .child(ui_icon_button(
                    IconName::Close,
                    "Close sheet",
                    Some(move || localized_ui_label(lang_sig, "Close (Esc)", "关闭 (Esc)")),
                    ButtonVariant::Ghost,
                    UiSize::Sm,
                    false,
                    false,
                    move || open.set(false),
                )),
        )
        .child(view().flex_1().min_h(px(0.0)).p_4().child(body()))
}

/// Non-blocking parallel desktop inspector drawer with frosted surface, interruptible spring
/// slide, and 1:1 left-edge drag resizing (`400..=900 pt`).
pub fn ui_inspector_drawer(
    open: Signal<bool>,
    title: impl IntoReactive<SharedString>,
    width: Signal<Points>,
    on_resize: impl Fn(Points, bool) + 'static,
    body: impl Fn() -> AnyElement + 'static,
) -> impl IntoElement {
    let title = title.into_reactive();
    let lang_sig = ambient_lang_signal();
    let presence = drawer_presence(open, width);
    let body = Rc::new(body);
    let on_resize = Rc::new(on_resize);

    when(presence.shown, move || {
        let label_title = title.clone();
        let body = Rc::clone(&body);
        let on_resize_move = Rc::clone(&on_resize);
        let on_resize_end = Rc::clone(&on_resize);

        let dragging = signal(false);
        let drag_start_w = stored(540.0_f32);

        let clamped_for_viewport = move |raw: f32| -> f32 {
            let max_w = (untracked(|| window().width.0) - 240.0).clamp(400.0, 900.0);
            raw.clamp(400.0, max_w)
        };

        let resize_handle = resize_handle()
            .axis(Axis::Horizontal)
            .edge(Some(HandleEdge::Leading))
            .accessibility_label("Resize file preview panel")
            .on_drag_start(move || {
                drag_start_w.replace(width.get_untracked().0);
            })
            .on_drag_move(move |offset: &Points| {
                let next = clamped_for_viewport(drag_start_w.get() - offset.0);
                on_resize_move(px(next), false);
            })
            .on_drag_end(move |offset: &Points| {
                let next = clamped_for_viewport(drag_start_w.get() - offset.0);
                on_resize_end(px(next), true);
            })
            .on_state_change(move |st: &ResizeHandleState| {
                dragging.set(st.is_active());
            })
            .child(
                view()
                    .w(px(2.0))
                    .h_full()
                    .transition_colors()
                    .duration(move || fade_dur(INSTANT))
                    .bg(move || {
                        if dragging.get() {
                            theme().primary
                        } else {
                            AdaptiveColor::from(transparent_black())
                        }
                    })
                    .group_hover(|s| s.bg(border_strong)),
            );

        apply_frosted_sheet_surface(
            view()
                .absolute()
                .top_0()
                .right_0()
                .bottom_0()
                .w(move || {
                    let max_w = (window().width.0 - 240.0).clamp(400.0, 900.0);
                    px(width.get().0.clamp(400.0, max_w))
                })
                .flex_col()
                .border_l_1()
                .border_color(move || theme().border)
                .shadow_2xl()
                .bind_opacity(&presence.opacity)
                .bind_translate_x(&presence.translate_x)
                .pointer_events(move || {
                    if open.get() {
                        PointerEvents::Auto
                    } else {
                        PointerEvents::None
                    }
                })
                .role(AccessibilityRole::Region)
                .label(move || label_title.get()),
            true,
        )
        .child(
            view()
                .flex_shrink_0()
                .flex_row()
                .items_center()
                .justify_between()
                .px_4()
                .py_3()
                .border_b_1()
                .border_color(move || theme().border)
                .window_drag(false)
                .child(
                    typo_heading(text(title.clone()))
                        .role(AccessibilityRole::Header)
                        .number_of_lines(1)
                        .text_color(move || theme().card_foreground),
                )
                .child(ui_icon_button(
                    IconName::Close,
                    "Close sheet",
                    Some(move || localized_ui_label(lang_sig, "Close (Esc)", "关闭 (Esc)")),
                    ButtonVariant::Ghost,
                    UiSize::Sm,
                    false,
                    false,
                    move || open.set(false),
                )),
        )
        .child(view().flex_1().min_h(px(0.0)).p_4().child(body()))
        .child(resize_handle)
    })
}

/// Inline status banner tones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BannerTone {
    Success,
    Warning,
    Danger,
    Info,
}

fn banner_icon(tone: BannerTone) -> IconName {
    match tone {
        BannerTone::Success => IconName::Check,
        BannerTone::Warning | BannerTone::Danger => IconName::Alert,
        BannerTone::Info => IconName::Info,
    }
}

fn banner_fg(tone: BannerTone) -> AdaptiveColor {
    match tone {
        BannerTone::Success => success(),
        BannerTone::Warning => warning(),
        BannerTone::Danger => danger(),
        BannerTone::Info => info(),
    }
}

fn banner_bg(tone: BannerTone) -> AdaptiveColor {
    match tone {
        BannerTone::Success => success_soft(),
        BannerTone::Warning => warning_soft(),
        BannerTone::Danger => danger_soft(),
        BannerTone::Info => info_soft(),
    }
}

/// Renders a quiet full-width hairline status banner with icon, message, and trailing action.
pub fn ui_banner(
    tone: BannerTone,
    message: impl IntoReactive<SharedString>,
    action: Option<AnyElement>,
) -> impl IntoElement {
    let icon = banner_icon(tone);
    view()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_3()
        .px_3()
        .py_2()
        .rounded(radius_control)
        .bg(move || banner_bg(tone))
        .border_1()
        .border_color(move || banner_fg(tone).opacity(0.35))
        .child(
            view()
                .flex_row()
                .flex_1()
                .min_w(px(0.0))
                .items_center()
                .gap_2()
                .child(ui_icon(icon, px(16.0), move || banner_fg(tone)))
                .child(
                    text(message)
                        .flex_1()
                        .min_w(px(0.0))
                        .text_sm()
                        .text_color(move || theme().foreground),
                ),
        )
        .when_some(action, |row, act| row.child(act))
}

/// Modal global command palette wrapping `nsh_base::dialog` + `nsh_base::command()`.
pub fn ui_command_palette<M>(
    open: Signal<bool>,
    items: impl IntoProp<Vec<CommandItem>, M>,
    placeholder: impl IntoReactive<Option<SharedString>>,
    empty_label: impl IntoReactive<SharedString>,
    on_select: impl Fn(&str) + 'static,
) -> impl IntoElement {
    let items = items.into_prop();
    let placeholder = placeholder.into_reactive();
    let empty_label = empty_label.into_reactive();
    let on_select = Rc::new(on_select);
    let presence = overlay_presence(open, OverlayMotionConfig::palette());

    when(presence.shown, move || {
        let items = items.clone();
        let placeholder = placeholder.clone();
        let empty_label = empty_label.clone();
        let on_select = Rc::clone(&on_select);
        let terminal = is_terminal();

        dialog()
            .label("Command Palette")
            .animation(ModalAnimation::None)
            .close_on_escape(false)
            .on_cancel(move || open.set(false))
            .flex_1()
            .items_center()
            .justify_start()
            .pointer_events(move || {
                if open.get() {
                    PointerEvents::Auto
                } else {
                    PointerEvents::None
                }
            })
            .pt(px(88.0))
            .px_6()
            .child(
                view()
                    .absolute()
                    .inset_0()
                    .focusable(false)
                    .accessibility_elements_hidden(true)
                    .bind_opacity(&presence.scrim_opacity)
                    .bg(|| AdaptiveColor::from(backdrop_scrim()))
                    .on_press(move || open.set(false)),
            )
            .child(
                apply_frosted_sheet_surface(
                    view()
                        .bind_opacity(&presence.opacity)
                        .bind_translate_y(&presence.translate_y)
                        .bind_scale(&presence.scale)
                        .w_full()
                        .max_w(px(560.0))
                        .rounded(radius_lg)
                        .border_1()
                        .border_color(move || theme().border)
                        .when(!terminal, |v| v.border_t_color(specular_edge))
                        .shadow_xl()
                        .overflow_hidden()
                        .on_press(|| {}),
                    true,
                )
                .child(
                    command()
                        .items(move || items.get())
                        .placeholder(move || placeholder.get())
                        .accessibility_label("Command Palette")
                        .auto_focus(true)
                        .search_bar_style(|s| {
                            s.flex_row()
                                .items_center()
                                .gap_2p5()
                                .px_3p5()
                                .py_2p5()
                                .border_b_1()
                                .border_color(move || theme().border)
                        })
                        .search_style(|s| {
                            s.flex_1()
                                .min_w(px(0.0))
                                .text_sm()
                                .text_color(move || theme().foreground)
                        })
                        .search_prefix(ui_icon(IconName::Search, px(16.0), move || {
                            theme().muted_foreground
                        }))
                        .list_style(|s| s.max_h(px(360.0)).p_1p5())
                        .separator_style(|s| s.h(px(1.0)).my_1().mx_2().bg(move || theme().border))
                        .item_class("focus:bg-accent")
                        .item_style(|s| s.px_2p5().py_1p5().rounded(radius_inset))
                        .render_group(|group: &CommandGroup| {
                            view().px_2().pt_2().pb_1().child(
                                typo_section_label(text(group.heading.clone()))
                                    .text_color(move || theme().muted_foreground),
                            )
                        })
                        .render_item(|entry: &CommandEntry| {
                            let disabled = entry.disabled;
                            view()
                                .w_full()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .child(
                                    view()
                                        .flex_row()
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .items_center()
                                        .gap_2()
                                        .when(entry.checked, |r| {
                                            r.child(ui_icon(IconName::Check, px(14.0), move || {
                                                theme().primary
                                            }))
                                        })
                                        .child(
                                            text(entry.label.clone())
                                                .text_sm()
                                                .number_of_lines(1)
                                                .text_color(move || {
                                                    if disabled {
                                                        theme().muted_foreground
                                                    } else {
                                                        theme().foreground
                                                    }
                                                }),
                                        ),
                                )
                                .when_some(entry.shortcut_label.clone(), |r, keys| {
                                    r.child(
                                        view()
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded(radius_inset)
                                            .bg(move || theme().muted)
                                            .child(
                                                text(keys)
                                                    .text_xs()
                                                    .font_family(font_mono_family())
                                                    .text_color(move || theme().muted_foreground),
                                            ),
                                    )
                                })
                        })
                        .empty(
                            view().p_6().items_center().justify_center().child(
                                text(move || empty_label.get())
                                    .text_sm()
                                    .text_color(move || theme().muted_foreground),
                            ),
                        )
                        .on_select(move |id: &SharedString| {
                            open.set(false);
                            on_select(id.as_str());
                        })
                        .on_cancel(move || open.set(false)),
                ),
            )
    })
}

/// Prompts the user with a native destructive [`AlertDialog`](nsh_base::AlertDialog) and returns
/// `true` only when the destructive action is confirmed.
pub async fn ui_confirm_destructive(
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
    cancel_label: impl Into<SharedString>,
    confirm_label: impl Into<SharedString>,
) -> bool {
    alert_dialog()
        .title(title)
        .description(description)
        .close_on_escape(true)
        .cancel("cancel", cancel_label)
        .destructive("confirm", confirm_label)
        .show()
        .await
        .is_ok_and(|res| res.action.as_deref() == Some("confirm"))
}

/// Layered toast notification stack wrapping `nsh_base::toast_stack` with Escape-key dismissal.
pub fn ui_toast_stack(
    placement: Anchor,
    state: ToastStackState,
    motion: ToastMotion,
    on_cancel: impl Fn() + 'static,
) -> ToastStackElement {
    toast_stack()
        .placement(placement)
        .state(state)
        .motion(motion)
        .close_on_escape(true)
        .on_cancel(on_cancel)
}

/// Individual swipe-dismissible toast surface wrapping `nsh_base::toast`.
pub fn ui_toast(
    status: impl IntoReactive<ToastTransitionStatus>,
    accessibility_label: impl IntoReactive<Option<SharedString>>,
    on_dismiss: impl Fn() + 'static,
) -> ToastElement {
    let status = status.into_reactive();
    let label = accessibility_label.into_reactive();
    let terminal = is_terminal();
    toast()
        .transition_status(move || status.get())
        .accessibility_label(move || label.get())
        .swipe_direction(Some(SwipeDirection::Right))
        .on_dismiss_request(on_dismiss)
        .rounded_md()
        .when(terminal, |t| {
            t.bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
        })
        .when(!terminal, |t| {
            t.bg(popover_glass)
                .backdrop_blur(px(20.0))
                .backdrop_saturate(1.8)
                .glass_effect(GlassEffect::Regular)
                .border_1()
                .border_color(move || theme().border)
                .border_t_color(specular_edge)
        })
        .shadow_md()
        .flex_col()
        .transition_all()
        .duration(move || fade_dur(FAST))
        .ease_out()
        .starting_class(move || {
            Some(SharedString::from(if reduce_motion() {
                "opacity-0"
            } else {
                "opacity-0 translate-x-4"
            }))
        })
        .ending_class(move || {
            Some(SharedString::from(if reduce_motion() {
                "opacity-0"
            } else {
                "opacity-0 translate-x-4"
            }))
        })
        .swiping_class("transition-none")
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use nsh_core::Checked;
    use nsh_engine::{Clock, EngineConfig, Environment, Idiom, Os, Points, Size};
    use nsh_testing::{Headless, windowed_root};

    use super::*;
    use crate::ui::{app_tokens, ui_button};

    #[component]
    fn CheckMenuHarness() -> impl IntoElement {
        assert_eq!(format_shortcut_hint("mod+k"), key_label("mod+k"));
        let checked = signal(false);
        view().w_full().h_full().p_4().child(
            ui_menu(ui_button(
                "Menu",
                ButtonVariant::Outline,
                UiSize::Sm,
                None,
                false,
                false,
                || {},
            ))
            .child(ui_check_menu_item(
                "Auto wrap",
                checked,
                false,
                move |next| checked.set(next),
            )),
        )
    }

    #[test]
    fn check_menu_item_exposes_checkbox_role_and_toggles() {
        let config = EngineConfig {
            environment: Environment {
                os: Os::MacOs,
                idiom: Idiom::Desktop,
                ..Default::default()
            },
            viewport: Size::new(Points(720.0), Points(480.0)),
            ..EngineConfig::new(windowed_root::<CheckMenuHarness>().tokens(app_tokens()))
        };
        let mut app = Headless::start(config).expect("start check menu harness");
        app.wait_for_within("Menu", Duration::from_secs(2))
            .expect("menu trigger visible");
        app.press("Menu").expect("open menu");
        app.wait_for_within("Auto wrap", Duration::from_secs(2))
            .expect("check menu item opened");
        assert_eq!(app.screen().count("role:menuitemcheckbox"), Ok(1));
        assert_eq!(
            app.screen()
                .accessibility_state("role:menuitemcheckbox")
                .map(|s| s.checked),
            Ok(Some(Checked::False))
        );
        app.press("Auto wrap").expect("toggle check menu item");
        app.wait_for_gone("Auto wrap", Duration::from_secs(2))
            .expect("menu closed after select");
        app.press("Menu").expect("reopen menu");
        app.wait_for_within("Auto wrap", Duration::from_secs(2))
            .expect("check menu item reopened");
        assert_eq!(
            app.screen()
                .accessibility_state("role:menuitemcheckbox")
                .map(|s| s.checked),
            Ok(Some(Checked::True))
        );
    }

    #[component]
    fn DialogInterruptHarness() -> impl IntoElement {
        let open = signal(false);
        let body_mounts = signal(0usize);
        let interrupted = signal(false);
        view()
            .w_full()
            .h_full()
            .p_4()
            .gap_2()
            .child(ui_button(
                "Open dialog",
                ButtonVariant::Primary,
                UiSize::Md,
                None,
                false,
                false,
                move || open.set(true),
            ))
            .child(dynamic(move || {
                format!("Body mounts: {}", body_mounts.get())
            }))
            .child(dynamic(move || {
                format!("Interrupted: {}", interrupted.get())
            }))
            .child(ui_dialog(
                open,
                "Interruptible Dialog",
                px(420.0),
                move || {
                    untracked(|| body_mounts.update(|n| *n += 1));
                    view().child("Dialog content").into_element()
                },
                move || {
                    view()
                        .flex_row()
                        .gap_2()
                        .child(ui_button(
                            "Interrupt close",
                            ButtonVariant::Outline,
                            UiSize::Md,
                            None,
                            false,
                            false,
                            move || {
                                open.set(false);
                                drop(set_timeout(Duration::from_millis(60), move || {
                                    interrupted.set(true);
                                    open.set(true);
                                }));
                            },
                        ))
                        .child(ui_button(
                            "Dismiss dialog",
                            ButtonVariant::Outline,
                            UiSize::Md,
                            None,
                            false,
                            false,
                            move || open.set(false),
                        ))
                        .into_element()
                },
            ))
    }

    #[test]
    fn dialog_interruption_reopen_mid_exit_stays_mounted_and_unmounts_on_close() {
        let config = EngineConfig {
            environment: Environment {
                os: Os::MacOs,
                idiom: Idiom::Desktop,
                ..Default::default()
            },
            clock: Clock::manual(SystemTime::UNIX_EPOCH),
            viewport: Size::new(Points(720.0), Points(480.0)),
            ..EngineConfig::new(windowed_root::<DialogInterruptHarness>().tokens(app_tokens()))
        };
        let mut app = Headless::start(config).expect("start dialog interrupt harness");
        app.wait_for_within("Open dialog", Duration::from_secs(2))
            .expect("open trigger visible");

        app.press("Open dialog").expect("open dialog");
        app.wait_for_within("Dialog content", Duration::from_secs(2))
            .expect("dialog opened");
        assert!(app.shows("Body mounts: 1"));

        // Interrupt mid-exit: reopen via timer at 60ms while 260ms exit spring is still running.
        app.press("Interrupt close")
            .expect("start exit with scheduled mid-flight reopen");
        app.run_for(Duration::from_millis(700))
            .expect("advance manual clock past exit failsafe");

        assert!(app.shows("Interrupted: true"));
        assert!(app.shows("Dialog content"));
        assert!(
            app.shows("Body mounts: 1"),
            "mid-exit reopen must reuse mounted dialog without unmounting"
        );

        app.press("Dismiss dialog")
            .expect("dismiss reopened dialog");
        app.wait_for_gone("Dialog content", Duration::from_secs(2))
            .expect("dialog unmounted after final dismiss");

        app.press("Open dialog")
            .expect("reopen dialog after unmount");
        app.wait_for_within("Dialog content", Duration::from_secs(2))
            .expect("dialog opened fresh");
        assert!(app.shows("Body mounts: 2"));
    }

    #[test]
    fn dialog_respects_reduce_motion_and_reopens_cleanly() {
        let config = EngineConfig {
            environment: Environment {
                os: Os::MacOs,
                idiom: Idiom::Desktop,
                reduce_motion: true,
                ..Default::default()
            },
            viewport: Size::new(Points(720.0), Points(480.0)),
            ..EngineConfig::new(windowed_root::<DialogInterruptHarness>().tokens(app_tokens()))
        };
        let mut app = Headless::start(config).expect("start reduce-motion dialog harness");
        app.wait_for_within("Open dialog", Duration::from_secs(2))
            .expect("open trigger visible");

        app.press("Open dialog").expect("open dialog");
        app.wait_for_within("Dialog content", Duration::from_secs(2))
            .expect("dialog opened under reduce_motion");

        app.press("Dismiss dialog").expect("dismiss dialog");
        app.wait_for_gone("Dialog content", Duration::from_secs(2))
            .expect("dialog unmounted cleanly under reduce_motion");

        app.press("Open dialog").expect("reopen dialog");
        app.wait_for_within("Dialog content", Duration::from_secs(2))
            .expect("dialog reopened after reduce_motion exit");
    }
}
