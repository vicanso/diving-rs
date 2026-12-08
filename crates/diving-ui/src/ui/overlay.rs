//! Unified popup surfaces, menus, context menus, tooltips, dialogs, sheets, and banners.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub use nsh_base::{
    Anchor, SwipeDirection, ToastManager, ToastMotion, ToastOptions, ToastStackState,
    ToastTransitionStatus,
};
use nsh_base::{
    CommandEntry, CommandGroup, CommandItem as BaseCommandItem, ContextMenuElement,
    ContextMenuEvents, MenuElement, MenuEvent, PopoverEvent, SheetEvent, ToastElement,
    ToastStackElement, TooltipElement, alert_dialog, command, context_menu, dialog, menu,
    menu_item, menu_separator, popover, sheet, theme, toast, toast_stack, tooltip,
};
use nsh_core::element::{IntoProp, StyleRefinement};
use nsh_core::prelude::*;

use crate::ui::button::{ButtonVariant, UiSize, ui_icon_button};
use crate::ui::icons::{IconName, ui_icon};
use crate::ui::motion::{FAST, INSTANT, dialog_enter_spec, dur};
use crate::ui::theme::{
    ambient_lang_signal, backdrop_scrim, danger, danger_soft, font_mono_family, info, info_soft,
    is_terminal, localized_ui_label, radius_control, radius_inset, radius_lg, success,
    success_soft, warning, warning_soft,
};

/// Re-exported command entry builder for `ui_command_palette`.
pub type CommandItem = BaseCommandItem;

/// Shared surface styling applied uniformly across menus, popovers, and selects.
pub fn popup_surface(s: StyleRefinement) -> StyleRefinement {
    s.min_w(px(188.0))
        .p_1()
        .rounded(radius_control)
        .bg(move || theme().popover)
        .border_1()
        .border_color(move || theme().border)
        .shadow_lg()
        .transition_all()
        .duration(move || dur(FAST))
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

/// Styled anchored menu built over `nsh_base::menu`.
pub fn ui_menu(trigger: impl IntoElement) -> MenuElement {
    let sync_open = track_menu_open_state();
    let on_change_sync = sync_open.clone();
    let on_open_sync = sync_open.clone();
    let on_close_sync = sync_open;

    menu()
        .offset(px(4.0))
        .popup_style(popup_surface)
        .popup_starting_style(|s| s.opacity(0.0).scale(0.97).translate_y(px(-4.0)))
        .popup_ending_style(|s| s.opacity(0.0).scale(0.97))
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
        .popup_style(popup_surface)
        .popup_starting_style(|s| s.opacity(0.0).scale(0.97))
        .popup_ending_style(|s| s.opacity(0.0).scale(0.97))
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
        .duration(move || dur(INSTANT))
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
        .duration(move || dur(INSTANT))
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
        .popup_style(popup_surface)
        .popup_starting_style(|s| s.opacity(0.0).scale(0.97).translate_y(px(-4.0)))
        .popup_ending_style(|s| s.opacity(0.0).scale(0.97))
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
        .popup_style(popup_surface)
        .popup_starting_style(|s| s.opacity(0.0).scale(0.97).translate_y(px(-4.0)))
        .popup_ending_style(|s| s.opacity(0.0).scale(0.97))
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
    tooltip()
        .max_w(px(520.0))
        .px_2()
        .py_1()
        .rounded(radius_inset)
        .bg(move || theme().popover)
        .border_1()
        .border_color(move || theme().border)
        .shadow_md()
        .child(
            text(move || label.get())
                .text_xs()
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
    when(open, move || {
        let m = motion().entering(dialog_enter_spec());
        let label_title = title.clone();
        dialog()
            .label(move || label_title.get())
            .on_cancel(move || open.set(false))
            .flex_1()
            .items_center()
            .justify_center()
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
                    .bg(|| AdaptiveColor::from(backdrop_scrim()))
                    .on_press(move || open.set(false)),
            )
            .child(
                view()
                    .bind_motion(&m)
                    .w_full()
                    .max_w(max_width)
                    .max_h(move || (window().height - px(24.0)).max(px(220.0)))
                    .flex_col()
                    .rounded(radius_lg)
                    .bg(move || theme().card)
                    .border_1()
                    .border_color(move || theme().border)
                    .shadow_xl()
                    .overflow_hidden()
                    .on_press(|| {})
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
                                text(title.clone())
                                    .role(AccessibilityRole::Header)
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || theme().card_foreground),
                            )
                            .child(ui_icon_button(
                                IconName::Close,
                                "Close dialog",
                                Some(move || {
                                    localized_ui_label(lang_sig, "Close (Esc)", "关闭 (Esc)")
                                }),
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
            s.w(effective_width)
                .h_full()
                .flex_col()
                .bg(move || theme().card)
                .border_l_1()
                .border_color(move || theme().border)
                .shadow_2xl()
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
                    text(title)
                        .role(AccessibilityRole::Header)
                        .text_base()
                        .font_weight(FontWeight::SEMIBOLD)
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

    when(open, move || {
        let items = items.clone();
        let placeholder = placeholder.clone();
        let empty_label = empty_label.clone();
        let on_select = Rc::clone(&on_select);
        let m = motion().entering(MotionPreset::FadeInUp);

        dialog()
            .label("Command Palette")
            .on_cancel(move || open.set(false))
            .flex_1()
            .items_center()
            .justify_start()
            .pt(px(88.0))
            .px_6()
            .child(
                view()
                    .absolute()
                    .inset_0()
                    .bg(|| AdaptiveColor::from(backdrop_scrim()))
                    .on_press(move || open.set(false)),
            )
            .child(
                view()
                    .bind_motion(&m)
                    .w_full()
                    .max_w(px(560.0))
                    .rounded(radius_lg)
                    .bg(move || theme().card)
                    .border_1()
                    .border_color(move || theme().border)
                    .shadow_xl()
                    .overflow_hidden()
                    .on_press(|| {})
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
                            .separator_style(|s| {
                                s.h(px(1.0)).my_1().mx_2().bg(move || theme().border)
                            })
                            .item_class("focus:bg-accent")
                            .item_style(|s| s.px_2p5().py_1p5().rounded(radius_inset))
                            .render_group(|group: &CommandGroup| {
                                view().px_2().pt_2().pb_1().child(
                                    text(group.heading.clone())
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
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
                                                r.child(ui_icon(
                                                    IconName::Check,
                                                    px(14.0),
                                                    move || theme().primary,
                                                ))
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
                                                        .text_color(move || {
                                                            theme().muted_foreground
                                                        }),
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
    toast()
        .transition_status(move || status.get())
        .accessibility_label(move || label.get())
        .swipe_direction(Some(SwipeDirection::Right))
        .on_dismiss_request(on_dismiss)
        .rounded_md()
        .bg(move || theme().popover)
        .shadow_md()
        .flex_col()
        .transition_all()
        .duration(move || dur(FAST))
        .starting_class("opacity-0 translate-y-4")
        .ending_class("opacity-0 scale-95")
        .swiping_class("transition-none")
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use nsh_core::Checked;
    use nsh_engine::{EngineConfig, Environment, Idiom, Os, Points, Size};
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
}
