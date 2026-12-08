//! Tab 1 (`File Tree`): collapsible `CommandInspector`, filter toolbar, and `virtual_list` tree.

use std::sync::Arc;
use std::time::Duration;

use diving_model::DockerAnalyzeResult;
use nsh_core::AccessibilityState;
use nsh_core::keymap::When;
use nsh_core::prelude::*;

use crate::domain::{
    AppRoute, AppState, FileKind, FileTreeFilter, FileTreeRow, IndexedTree, InspectorTab,
    SharedRef, build_indexed_tree, count_layer_file_ops, flatten_indexed_tree, format_bytes,
    parse_layer_command,
};
use crate::features::sidebar::APP_SIDEBAR_WIDTH;
use crate::i18n::{UiLang, t, tf};
use crate::ui::{
    Axis, BadgeTone, ButtonVariant, IconName, SelectItem, UiSize, font_mono_family, is_terminal,
    radius_inset, surface_active, text_tertiary, theme, ui_badge, ui_button, ui_check_menu_item,
    ui_checkbox, ui_context_menu, ui_disclosure_button, ui_empty_state, ui_file_icon, ui_icon,
    ui_icon_button, ui_menu, ui_menu_item, ui_menu_trigger_icon, ui_opcode_pill,
    ui_search_input_with_escape, ui_select, ui_size_bar, ui_status_badge, ui_toggle,
    ui_toggle_group, ui_toolbar, ui_toolbar_separator,
};

fn command_code_max_height(
    viewport_height: f32,
    narrow_mobile: bool,
    expanded: bool,
    terminal: bool,
) -> Points {
    if terminal {
        if expanded {
            return px((viewport_height * 0.30).clamp(64.0, 192.0));
        }
        return if viewport_height < 420.0 {
            px(32.0)
        } else {
            px(48.0)
        };
    }
    let effective_h = if narrow_mobile {
        (viewport_height - 80.0).max(260.0)
    } else {
        viewport_height
    };
    if expanded {
        px((effective_h * 0.28).clamp(112.0, 260.0))
    } else {
        px((effective_h * 0.18).clamp(64.0, 148.0))
    }
}

fn current_command_code_max_height(command_expanded: Signal<bool>) -> Points {
    let win = window();
    let terminal = is_terminal();
    let narrow_thresh = if terminal { px(560.0) } else { px(768.0) };
    command_code_max_height(
        win.height.0,
        win.width < narrow_thresh,
        command_expanded.get(),
        terminal,
    )
}

fn min_size_items(lang: UiLang) -> Vec<SelectItem> {
    vec![
        SelectItem::new("0", t(lang, "tree.size_all")),
        SelectItem::new("102400", t(lang, "tree.size_100k")),
        SelectItem::new("1048576", t(lang, "tree.size_1m")),
        SelectItem::new("10485760", t(lang, "tree.size_10m")),
    ]
}

/// Renders `CommandInspector`, the filter toolbar, column header, and virtualized file tree.
pub fn file_tree_tab(state: AppState, res: Arc<DockerAnalyzeResult>) -> impl IntoElement {
    let selected_layer = state.selected_layer;
    let res_for_index = res.clone();
    let res_for_has_files = res.clone();

    let layer_has_files = computed(move || {
        res_for_has_files
            .file_tree_list
            .get(selected_layer.get())
            .is_some_and(|items| !items.is_empty())
    });

    // Build precomputed lowercase/flag index once per layer instead of per keystroke.
    let indexed_layer: Memo<Option<SharedRef<IndexedTree>>> = computed(move || {
        let layer_idx = selected_layer.get();
        res_for_index
            .file_tree_list
            .get(layer_idx)
            .map(|items| SharedRef::new(build_indexed_tree(items)))
    });

    // Debounce keyword typing by 120ms so fast typing stays responsive on large trees.
    let raw_keyword = state.tree_keyword;
    let debounced_keyword = signal(raw_keyword.get_untracked());
    let debounce_seq = signal(0_u64);
    effect(move || {
        let kw = raw_keyword.get();
        let next_seq = debounce_seq.get_untracked().wrapping_add(1);
        debounce_seq.set(next_seq);
        if kw.trim().is_empty() {
            debounced_keyword.set(kw);
        } else {
            set_timeout(Duration::from_millis(120), move || {
                if debounce_seq.try_get() == Some(next_seq) {
                    let _ = debounced_keyword.try_set(kw);
                }
            });
        }
    });

    let filter_state = state.clone();
    let rows: Memo<Vec<FileTreeRow>> = computed(move || {
        let Some(indexed) = indexed_layer.get() else {
            return Vec::new();
        };
        let filter = FileTreeFilter {
            keyword: debounced_keyword.get(),
            only_modified_removed: filter_state.tree_modifications_only.get(),
            min_size_bytes: filter_state.tree_min_size.get(),
            compact_paths: filter_state.tree_compact_paths.get(),
            expand_all: filter_state.tree_expand_all.get(),
        };
        let expanded = filter_state.tree_expanded.get();
        let collapsed = filter_state.tree_collapsed.get();
        flatten_indexed_tree(&indexed, &filter, &expanded, &collapsed)
    });

    let toolbar_state = state.clone();
    let header_state = state.clone();
    view()
        .flex_1()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .overflow_hidden()
        .flex_col()
        .child(command_inspector(state.clone(), res.clone()))
        .child(when(
            move || layer_has_files.get(),
            move || filter_toolbar(toolbar_state.clone()),
        ))
        .child(when(
            move || layer_has_files.get(),
            move || column_header(header_state.clone()),
        ))
        .child(virtual_tree(state, res, rows))
}

fn command_inspector(state: AppState, res: Arc<DockerAnalyzeResult>) -> impl IntoElement {
    let lang = state.lang;
    let selected_layer = state.selected_layer;
    let command_expanded = state.command_expanded;
    let command_wrap = state.command_wrap;
    let command_raw = state.command_raw;
    let copied = signal(false);
    let copy_seq = signal(0_u64);

    effect(move || {
        let _ = selected_layer.get();
        copy_seq.set(copy_seq.get_untracked().wrapping_add(1));
        copied.set(false);
    });

    view()
        .w_full()
        .flex_shrink_0()
        .flex_col()
        .bg(move || theme().background)
        .border_b_1()
        .border_color(move || theme().border)
        .child(dynamic(move || {
            let idx = selected_layer.get();
            let Some(layer) = res.layers.get(idx) else {
                return view().into_element();
            };
            let counts = res
                .file_tree_list
                .get(idx)
                .map_or_else(Default::default, |t| count_layer_file_ops(t));
            let parsed = parse_layer_command(&layer.cmd);
            let opcode = parsed.opcode;
            let raw_mode = command_raw.get();
            let lines = if raw_mode {
                let trimmed = layer.cmd.trim();
                if trimmed.is_empty() {
                    vec!["(metadata)".to_owned()]
                } else {
                    trimmed.lines().map(str::to_owned).collect()
                }
            } else {
                parsed.formatted_lines
            };
            let total_lines = lines.len();
            let show_all = command_expanded.get() || total_lines <= 8;
            let visible_lines: Vec<String> = if show_all {
                lines
            } else {
                lines.into_iter().take(8).collect()
            };
            let hidden_count = total_lines.saturating_sub(8);
            let digest_to_copy = layer.digest.clone();
            let digest_empty = digest_to_copy.is_empty();
            let raw_state = state.clone();
            let wrap_state = state.clone();

            view()
                .w_full()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .flex_col()
                .gap_2()
                .px_4()
                .py_2p5()
                .child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            view()
                                .flex_row()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .child(ui_badge(format!("#{}", idx + 1), BadgeTone::Neutral))
                                .child(ui_opcode_pill(opcode))
                                .when(layer.size > 0 || layer.unpack_size > 0, |row| {
                                    row.child(
                                        text(format!(
                                            "{} → {}",
                                            format_bytes(layer.size),
                                            format_bytes(layer.unpack_size)
                                        ))
                                        .text_xs()
                                        .font_family(font_mono_family())
                                        .tabular_nums()
                                        .text_color(move || theme().muted_foreground),
                                    )
                                })
                                .when(
                                    counts.added > 0 || counts.modified > 0 || counts.removed > 0,
                                    |row| {
                                        row.child(ui_badge(
                                            format!(
                                                "+{} / ~{} / −{}",
                                                counts.added, counts.modified, counts.removed
                                            ),
                                            BadgeTone::Neutral,
                                        ))
                                    },
                                ),
                        )
                        .child(
                            ui_toolbar("Layer command actions")
                                .gap_1p5()
                                .when(hidden_count > 0, |r| {
                                    r.child(ui_disclosure_button(
                                        move || {
                                            if command_expanded.get() {
                                                SharedString::from(t(lang.get(), "cmd.collapse"))
                                            } else {
                                                SharedString::from(tf(
                                                    lang.get(),
                                                    "cmd.show_more",
                                                    &[&hidden_count.to_string()],
                                                ))
                                            }
                                        },
                                        command_expanded,
                                        UiSize::Xs,
                                        move || command_expanded.update(|v| *v = !*v),
                                    ))
                                    .child(ui_toolbar_separator())
                                })
                                .child(
                                    ui_toggle_group(Some(Axis::Horizontal))
                                        .child(ui_toggle(
                                            move || SharedString::from(t(lang.get(), "cmd.raw")),
                                            command_raw,
                                            UiSize::Xs,
                                            None,
                                            false,
                                            move |next| {
                                                if raw_state.command_raw.get_untracked() != next {
                                                    raw_state.toggle_command_raw();
                                                }
                                            },
                                        ))
                                        .child(ui_toggle(
                                            move || SharedString::from(t(lang.get(), "cmd.wrap")),
                                            command_wrap,
                                            UiSize::Xs,
                                            None,
                                            false,
                                            move |next| {
                                                if wrap_state.command_wrap.get_untracked() != next {
                                                    wrap_state.toggle_command_wrap();
                                                }
                                            },
                                        )),
                                )
                                .child(ui_toolbar_separator())
                                .child(dynamic(move || {
                                    let is_copied = copied.get();
                                    let digest = digest_to_copy.clone();
                                    ui_button(
                                        move || {
                                            SharedString::from(if copied.get() {
                                                t(lang.get(), "common.copied")
                                            } else {
                                                t(lang.get(), "cmd.copy_digest")
                                            })
                                        },
                                        ButtonVariant::Outline,
                                        UiSize::Xs,
                                        Some(if is_copied {
                                            IconName::Check
                                        } else {
                                            IconName::Copy
                                        }),
                                        digest_empty,
                                        false,
                                        move || {
                                            if digest.is_empty() {
                                                return;
                                            }
                                            drop(set_clipboard(digest.clone()));
                                            let next_seq = copy_seq.get_untracked().wrapping_add(1);
                                            copy_seq.set(next_seq);
                                            copied.set(true);
                                            set_timeout(Duration::from_millis(1500), move || {
                                                if copy_seq.try_get() == Some(next_seq) {
                                                    copied.try_set(false);
                                                }
                                            });
                                        },
                                    )
                                    .into_element()
                                })),
                        ),
                )
                .child(
                    view()
                        .w_full()
                        .min_w(px(0.0))
                        .min_h(px(0.0))
                        .flex_col()
                        .max_h(move || current_command_code_max_height(command_expanded))
                        .rounded(radius_inset)
                        .bg(move || theme().muted)
                        .overflow_hidden()
                        .child(
                            scroll()
                                .w_full()
                                .min_w(px(0.0))
                                .min_h(px(0.0))
                                .max_h(move || current_command_code_max_height(command_expanded))
                                .child(
                                    view()
                                        .w_full()
                                        .min_w(px(0.0))
                                        .px(if is_terminal() { px(4.0) } else { px(12.0) })
                                        .py(if is_terminal() { px(0.0) } else { px(8.0) })
                                        .flex_col()
                                        .children(visible_lines.into_iter().map(move |line| {
                                            let is_comment =
                                                !raw_mode && line.starts_with("# ARG ");
                                            text(line)
                                                .w_full()
                                                .min_w(px(0.0))
                                                .text_xs()
                                                .font_family(font_mono_family())
                                                .text_color(move || {
                                                    if is_comment {
                                                        theme().muted_foreground
                                                    } else {
                                                        theme().foreground
                                                    }
                                                })
                                                .number_of_lines(move || {
                                                    if command_wrap.get() { 0_u32 } else { 1_u32 }
                                                })
                                        })),
                                ),
                        ),
                )
                .into_element()
        }))
}

fn filter_toolbar(state: AppState) -> impl IntoElement {
    let lang = state.lang;
    let expand_state = state.clone();
    let collapse_state = state.clone();
    let prov_state = state.clone();
    let compact_path_state = state.clone();
    let meta_state = state.clone();
    let esc_keyword = state.tree_keyword;
    let esc_ref = state.tree_filter_ref;
    let min_size_str = move || Some(SharedString::from(state.tree_min_size.get().to_string()));
    let initial_sidebar = if state.app_sidebar_open.get_untracked() {
        APP_SIDEBAR_WIDTH
    } else {
        0.0
    };
    let initial_est =
        untracked(|| window().width.0) - initial_sidebar - state.sidebar_width.get_untracked().0;
    let toolbar_width = signal(initial_est.max(360.0));
    let compact_bar = computed(move || toolbar_width.get() < 520.0);
    let show_trace_label = computed(move || toolbar_width.get() >= 680.0);

    let terminal = is_terminal();
    ui_toolbar("File tree filters")
        .w_full()
        .flex_shrink_0()
        .gap(move || {
            if terminal || compact_bar.get() {
                px(4.0)
            } else {
                px(8.0)
            }
        })
        .px(move || {
            if terminal {
                px(4.0)
            } else if compact_bar.get() {
                px(12.0)
            } else {
                px(16.0)
            }
        })
        .py(if terminal { px(0.0) } else { px(6.0) })
        .bg(move || theme().background)
        .border_b_1()
        .border_color(move || theme().border)
        .on_layout(move |bounds: &Bounds<Points>| {
            let next = bounds.size.width.0;
            if (next - toolbar_width.get_untracked()).abs() > 2.0 {
                toolbar_width.set(next);
            }
        })
        .child(
            view()
                .flex_1()
                .min_w(move || {
                    if compact_bar.get() {
                        px(72.0)
                    } else {
                        px(160.0)
                    }
                })
                .child(ui_search_input_with_escape(
                    state.tree_keyword,
                    move || t(lang.get(), "tree.filter_placeholder").to_owned(),
                    "Filter files in layer",
                    UiSize::Sm,
                    Some("/"),
                    Some(&state.tree_filter_ref),
                    true,
                    None,
                    Some(Box::new(move || {
                        esc_keyword.set(String::new());
                        esc_ref.blur();
                    })),
                )),
        )
        .child(
            view()
                .w(move || {
                    if compact_bar.get() {
                        px(82.0)
                    } else {
                        px(104.0)
                    }
                })
                .flex_shrink_0()
                .child(ui_select(
                    move || min_size_items(lang.get()),
                    min_size_str,
                    move || SharedString::from(t(lang.get(), "tree.size_all")),
                    "Minimum file size filter",
                    UiSize::Sm,
                    false,
                    move |next| {
                        let parsed = next
                            .and_then(|s| s.as_str().parse::<u64>().ok())
                            .unwrap_or(0);
                        state.tree_min_size.set(parsed);
                    },
                )),
        )
        .child(ui_checkbox(
            move || SharedString::from(t(lang.get(), "tree.modifications_only")),
            state.tree_modifications_only,
            false,
            false,
            move |next| state.tree_modifications_only.set(next),
        ))
        .child(ui_icon_button(
            IconName::ChevronDown,
            "Expand all",
            Some(move || SharedString::from(t(lang.get(), "tree.expand_all"))),
            ButtonVariant::Ghost,
            UiSize::Sm,
            false,
            false,
            move || expand_state.expand_all_dirs(),
        ))
        .child(ui_icon_button(
            IconName::ChevronRight,
            "Collapse all",
            Some(move || SharedString::from(t(lang.get(), "tree.collapse_all"))),
            ButtonVariant::Ghost,
            UiSize::Sm,
            false,
            false,
            move || collapse_state.collapse_all_dirs(),
        ))
        .child(
            ui_menu(ui_menu_trigger_icon(
                IconName::Filter,
                "Display options",
                Some(move || SharedString::from(t(lang.get(), "tree.display_options"))),
                ButtonVariant::Ghost,
                UiSize::Sm,
                false,
            ))
            .child(ui_check_menu_item(
                move || SharedString::from(t(lang.get(), "tree.compact_paths")),
                compact_path_state.tree_compact_paths,
                false,
                move |next| compact_path_state.tree_compact_paths.set(next),
            ))
            .child(ui_check_menu_item(
                move || SharedString::from(t(lang.get(), "tree.show_meta_cols")),
                meta_state.tree_show_meta_cols,
                false,
                move |next| meta_state.set_tree_show_meta_cols(next),
            )),
        )
        .child(dynamic(move || {
            let s = prov_state.clone();
            if show_trace_label.get() {
                ui_button(
                    move || SharedString::from(t(lang.get(), "provenance.button")),
                    ButtonVariant::Outline,
                    UiSize::Sm,
                    Some(IconName::Search),
                    false,
                    false,
                    move || s.open_provenance_search(),
                )
                .into_element()
            } else {
                ui_icon_button(
                    IconName::Search,
                    "Trace across layers",
                    Some(move || SharedString::from(t(lang.get(), "provenance.button"))),
                    ButtonVariant::Outline,
                    UiSize::Sm,
                    false,
                    false,
                    move || s.open_provenance_search(),
                )
                .into_element()
            }
        }))
}

fn column_header(state: AppState) -> impl IntoElement {
    let lang = state.lang;
    let show_meta = state.tree_show_meta_cols;

    let terminal = is_terminal();
    view()
        .w_full()
        .h(if terminal { px(16.0) } else { px(28.0) })
        .flex_shrink_0()
        .flex_row()
        .items_center()
        .gap(if terminal { px(4.0) } else { px(8.0) })
        .px(if terminal { px(4.0) } else { px(16.0) })
        .bg(move || theme().background)
        .border_b_1()
        .border_color(move || theme().border)
        .child(
            text(move || t(lang.get(), "tree.col_status"))
                .w(px(34.0))
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_center()
                .text_color(move || theme().muted_foreground),
        )
        .child(when(show_meta, move || {
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    text(move || t(lang.get(), "tree.col_mode"))
                        .w(px(76.0))
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().muted_foreground),
                )
                .child(
                    text(move || t(lang.get(), "tree.col_uid"))
                        .w(px(58.0))
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().muted_foreground),
                )
        }))
        .child(
            text(move || t(lang.get(), "tree.col_size"))
                .w(px(70.0))
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_right()
                .text_color(move || theme().muted_foreground),
        )
        .child(view().w(px(50.0)))
        .child(
            text(move || t(lang.get(), "tree.col_path"))
                .flex_1()
                .min_w(px(0.0))
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().muted_foreground),
        )
}

fn step_tree_selection(
    rows: &Memo<Vec<FileTreeRow>>,
    state: &AppState,
    list_ref: &ElementRef,
    delta: isize,
) {
    move_tree_selection(rows, state, list_ref, Some(delta), false);
}

fn jump_tree_selection(
    rows: &Memo<Vec<FileTreeRow>>,
    state: &AppState,
    list_ref: &ElementRef,
    to_end: bool,
) {
    move_tree_selection(rows, state, list_ref, None, to_end);
}

fn move_tree_selection(
    rows: &Memo<Vec<FileTreeRow>>,
    state: &AppState,
    list_ref: &ElementRef,
    delta: Option<isize>,
    to_end: bool,
) {
    rows.with_untracked(|list| {
        if list.is_empty() {
            return;
        }
        let next_pos = match delta {
            Some(step) => {
                let cur_pos = state
                    .selected_file_path
                    .get_untracked()
                    .and_then(|sel| list.iter().position(|row| row.key == sel));
                match cur_pos {
                    Some(pos) => (pos as isize + step).clamp(0, (list.len() - 1) as isize) as usize,
                    None if step >= 0 => 0,
                    None => list.len() - 1,
                }
            }
            None if to_end => list.len() - 1,
            None => 0,
        };
        if let Some(row) = list.get(next_pos) {
            state.selected_file_path.set(Some(row.key.clone()));
            list_ref.scroll_to_index(next_pos as u32, Percentage(0.5), px(0.0), false);
        }
    });
}

fn toggle_selected_tree_dir(rows: &Memo<Vec<FileTreeRow>>, state: &AppState, expand: bool) {
    let Some(sel) = state.selected_file_path.get_untracked() else {
        return;
    };
    let row = rows.with_untracked(|list| list.iter().find(|r| r.key == sel).cloned());
    if let Some(row) = row
        && row.is_dir
        && row.expanded != expand
    {
        state.toggle_tree_dir(&row.key, row.expanded);
    }
}

fn activate_selected_tree_row(
    rows: &Memo<Vec<FileTreeRow>>,
    state: &AppState,
    fallback_idx: Option<usize>,
) {
    let row = rows.with_untracked(|list| {
        if let Some(sel) = state.selected_file_path.get_untracked()
            && let Some(active) = list.iter().find(|r| r.key == sel)
        {
            return Some(active.clone());
        }
        fallback_idx.and_then(|idx| list.get(idx).cloned())
    });
    let Some(row) = row else {
        return;
    };
    if row.is_dir {
        state.toggle_tree_dir(&row.key, row.expanded);
    } else if row.is_previewable() {
        state.open_file_preview(&row);
    } else {
        state.selected_file_path.set(Some(row.key));
    }
}

fn virtual_tree(
    state: AppState,
    res: Arc<DockerAnalyzeResult>,
    rows: Memo<Vec<FileTreeRow>>,
) -> impl IntoElement {
    let lang = state.lang;
    let selected_layer = state.selected_layer;
    let selected_file = state.selected_file_path;
    let show_meta = state.tree_show_meta_cols;
    let empty_res = res.clone();
    let empty_prov_state = state.clone();

    let list_ref = element_ref();
    let focus_in_state = state.clone();
    list_ref.on_focus_in(move || {
        let _ = focus_in_state.file_tree_focused.try_set(true);
    });
    let focus_out_state = state.clone();
    list_ref.on_focus_out(move || {
        let _ = focus_out_state.file_tree_focused.try_set(false);
    });
    let cleanup_state = state.clone();
    cleanup(move || {
        let _ = cleanup_state.file_tree_focused.try_set(false);
    });

    let active_state = state.clone();
    let tree_active = computed(move || {
        active_state.file_tree_focused.get()
            && !active_state.command_palette_open.get()
            && !active_state.provenance_open.get()
            && !active_state.compare_dialog_open.get()
            && !active_state.local_picker_open.get()
            && !active_state.preview_sheet_open.get()
            && active_state.route.get() == AppRoute::Inspector
            && active_state.active_tab.get() == InspectorTab::FileTree
    });
    let nav_state = state.clone();
    effect(move || {
        if !tree_active.get() {
            return;
        }
        let tree_nav = KeyOptions {
            when: When::NotEditing,
            repeat: true,
            for_focus: true,
            ..Default::default()
        };
        let up_state = nav_state.clone();
        let up_list = list_ref;
        on_key_with("up", tree_nav, move |_| {
            step_tree_selection(&rows, &up_state, &up_list, -1);
        });
        let down_state = nav_state.clone();
        let down_list = list_ref;
        on_key_with("down", tree_nav, move |_| {
            step_tree_selection(&rows, &down_state, &down_list, 1);
        });
        let right_state = nav_state.clone();
        on_key_with("right", tree_nav, move |_| {
            toggle_selected_tree_dir(&rows, &right_state, true);
        });
        let left_state = nav_state.clone();
        on_key_with("left", tree_nav, move |_| {
            toggle_selected_tree_dir(&rows, &left_state, false);
        });
        let act_opts = KeyOptions {
            when: When::NotEditing,
            repeat: false,
            for_focus: true,
            ..Default::default()
        };
        let enter_state = nav_state.clone();
        on_key_with("enter", act_opts, move |_| {
            activate_selected_tree_row(&rows, &enter_state, None);
        });
        let space_state = nav_state.clone();
        on_key_with("space", act_opts, move |_| {
            activate_selected_tree_row(&rows, &space_state, None);
        });
        if is_terminal() {
            for (key, delta) in [("j", 1_isize), ("k", -1), ("pagedown", 10), ("pageup", -10)] {
                let s = nav_state.clone();
                let list = list_ref;
                on_key_with(key, tree_nav, move |_| {
                    step_tree_selection(&rows, &s, &list, delta);
                });
            }
            for (key, to_end) in [("home", false), ("end", true)] {
                let s = nav_state.clone();
                let list = list_ref;
                on_key_with(key, tree_nav, move |_| {
                    jump_tree_selection(&rows, &s, &list, to_end);
                });
            }
        }
    });

    let terminal = is_terminal();
    virtual_list(
        move || rows.with(Vec::len),
        move |at| {
            let focus_state = state.clone();
            let press_state = state.clone();
            let key_state = state.clone();
            let preview_btn_state = state.clone();
            let ctx_preview_state = state.clone();
            let ctx_save_state = state.clone();
            let layer_res = res.clone();

            let row_view = view()
                .w_full()
                .min_h(if terminal { px(16.0) } else { px(28.0) })
                .flex_row()
                .items_center()
                .gap(if terminal { px(4.0) } else { px(8.0) })
                .px(if terminal { px(4.0) } else { px(16.0) })
                .focusable(true)
                .accessibility_state(move || {
                    let current_key = rows.with(|r| r.get(at.index()).map(|item| item.key.clone()));
                    let is_selected = current_key.is_some() && current_key == selected_file.get();
                    AccessibilityState {
                        selected: is_selected,
                        ..AccessibilityState::default()
                    }
                })
                .selected(|s| s.bg(surface_active))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .bg(move || {
                    let current_key = rows.with(|r| r.get(at.index()).map(|item| item.key.clone()));
                    if current_key.is_some() && current_key == selected_file.get() {
                        surface_active()
                    } else {
                        theme().background
                    }
                })
                .hover(|s| s.bg(move || theme().accent))
                .on_focus(move || {
                    if let Some(key) =
                        rows.with_untracked(|r| r.get(at.index()).map(|n| n.key.clone()))
                    {
                        focus_state.selected_file_path.set(Some(key));
                    }
                })
                .on_key_down(move |ev: &KeyEvent| {
                    if matches!(ev.key.as_str(), "Enter" | "Space" | " ") {
                        activate_selected_tree_row(&rows, &key_state, Some(at.index()));
                    }
                })
                .on_press(move || {
                    if let Some(row) = rows.with(|r| r.get(at.index()).cloned()) {
                        if row.is_dir {
                            press_state.toggle_tree_dir(&row.key, row.expanded);
                        } else if row.is_previewable() {
                            press_state.open_file_preview(&row);
                        } else {
                            press_state.selected_file_path.set(Some(row.key));
                        }
                    }
                })
                .child(
                    view()
                        .w(px(34.0))
                        .flex_shrink_0()
                        .items_center()
                        .child(dynamic(move || {
                            let op_kind =
                                rows.with(|r| r.get(at.index()).and_then(|row| row.op_kind()));
                            match op_kind {
                                Some(kind) => ui_status_badge(kind).into_element(),
                                None => {
                                    text("—").text_xs().text_color(text_tertiary).into_element()
                                }
                            }
                        })),
                )
                .child(when(show_meta, move || {
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .flex_shrink_0()
                        .child(
                            text(move || {
                                rows.with(|r| {
                                    r.get(at.index())
                                        .map(|row| row.mode.clone())
                                        .unwrap_or_default()
                                })
                            })
                            .w(px(76.0))
                            .text_xs()
                            .font_family(font_mono_family())
                            .number_of_lines(1)
                            .text_color(move || theme().muted_foreground),
                        )
                        .child(
                            text(move || {
                                rows.with(|r| {
                                    r.get(at.index())
                                        .map(|row| format!("{}:{}", row.uid, row.gid))
                                        .unwrap_or_default()
                                })
                            })
                            .w(px(58.0))
                            .text_xs()
                            .font_family(font_mono_family())
                            .number_of_lines(1)
                            .text_color(move || theme().muted_foreground),
                        )
                }))
                .child(
                    text(move || {
                        rows.with(|r| {
                            r.get(at.index())
                                .map(|row| format_bytes(row.size))
                                .unwrap_or_default()
                        })
                    })
                    .w(px(70.0))
                    .flex_shrink_0()
                    .text_xs()
                    .font_family(font_mono_family())
                    .tabular_nums()
                    .text_right()
                    .text_color(move || theme().foreground),
                )
                .child(view().w(px(50.0)).flex_shrink_0().child(dynamic(move || {
                    let ratio = rows.with(|r| r.get(at.index()).map_or(0.0, |row| row.ratio));
                    ui_size_bar(ratio, px(50.0))
                })))
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .pl(move || {
                            let depth = rows.with(|r| r.get(at.index()).map_or(0, |row| row.depth));
                            px((depth as f32) * 16.0)
                        })
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .child(dynamic(move || {
                            let meta = rows.with(|r| {
                                r.get(at.index())
                                    .map(|row| (row.is_dir, row.expanded, row.file_kind()))
                            });
                            match meta {
                                Some((true, expanded, _)) => view()
                                    .flex_row()
                                    .items_center()
                                    .gap_1()
                                    .child(ui_icon(
                                        if expanded {
                                            IconName::ChevronDown
                                        } else {
                                            IconName::ChevronRight
                                        },
                                        px(12.0),
                                        move || theme().muted_foreground,
                                    ))
                                    .child(ui_icon(
                                        if expanded {
                                            IconName::FolderOpen
                                        } else {
                                            IconName::Folder
                                        },
                                        px(14.0),
                                        move || theme().primary,
                                    ))
                                    .into_element(),
                                Some((false, _, kind)) => {
                                    ui_file_icon(kind, px(14.0)).into_element()
                                }
                                None => ui_file_icon(FileKind::Generic, px(14.0)).into_element(),
                            }
                        }))
                        .child(
                            text(move || {
                                rows.with(|r| {
                                    r.get(at.index())
                                        .map(|row| {
                                            if row.link.is_empty() {
                                                row.name.clone()
                                            } else {
                                                format!("{} -> {}", row.name, row.link)
                                            }
                                        })
                                        .unwrap_or_default()
                                })
                            })
                            .flex_1()
                            .min_w(px(0.0))
                            .text_xs()
                            .font_family(font_mono_family())
                            .number_of_lines(1)
                            .text_color(move || theme().foreground),
                        )
                        .child(when(
                            move || {
                                rows.with(|r| {
                                    r.get(at.index()).is_some_and(FileTreeRow::is_previewable)
                                })
                            },
                            move || {
                                let s = preview_btn_state.clone();
                                ui_icon_button(
                                    IconName::Eye,
                                    "Preview file contents",
                                    Some(move || SharedString::from(t(lang.get(), "tree.preview"))),
                                    ButtonVariant::Ghost,
                                    UiSize::Xs,
                                    false,
                                    false,
                                    move || {
                                        if let Some(row) = rows.with(|r| r.get(at.index()).cloned())
                                        {
                                            s.open_file_preview(&row);
                                        }
                                    },
                                )
                            },
                        )),
                );

            ui_context_menu(row_view, |_| {})
                .child(ui_menu_item(
                    move || SharedString::from(t(lang.get(), "tree.ctx_preview")),
                    Some(IconName::Eye),
                    None,
                    move || {
                        rows.with(|r| r.get(at.index()).is_none_or(|row| !row.is_previewable()))
                    },
                    move || {
                        if let Some(row) = rows.with(|r| r.get(at.index()).cloned()) {
                            ctx_preview_state.open_file_preview(&row);
                        }
                    },
                ))
                .child(ui_menu_item(
                    move || SharedString::from(t(lang.get(), "tree.ctx_copy_path")),
                    Some(IconName::Copy),
                    None,
                    false,
                    move || {
                        if let Some(row) = rows.with(|r| r.get(at.index()).cloned()) {
                            drop(set_clipboard(row.key));
                        }
                    },
                ))
                .child(ui_menu_item(
                    move || SharedString::from(t(lang.get(), "tree.ctx_save_as")),
                    Some(IconName::Download),
                    None,
                    move || {
                        rows.with(|r| r.get(at.index()).is_none_or(|row| !row.is_previewable()))
                    },
                    move || {
                        if let Some(row) = rows.with(|r| r.get(at.index()).cloned())
                            && row.is_previewable()
                            && let Some(layer) =
                                layer_res.layers.get(selected_layer.get_untracked())
                        {
                            ctx_save_state.save_layer_file_at(
                                layer.digest.clone(),
                                layer.media_type.clone(),
                                row.key,
                            );
                        }
                    },
                ))
        },
    )
    .element_ref(&list_ref)
    .flex_1()
    .min_h(px(0.0))
    .estimated_item_size(if terminal { px(16.0) } else { px(28.0) })
    .keys(move || {
        rows.with(|list| {
            list.iter()
                .map(|row| row.key.clone())
                .collect::<Vec<String>>()
        })
    })
    .empty(dynamic(move || {
        let layer_empty = empty_res
            .file_tree_list
            .get(selected_layer.get())
            .is_none_or(Vec::is_empty);
        let title_key = if layer_empty {
            "tree.empty_layer"
        } else {
            "tree.empty_filter"
        };
        let trace_state = empty_prov_state.clone();
        ui_empty_state(
            IconName::Folder,
            move || SharedString::from(t(lang.get(), title_key)),
            "",
            layer_empty.then(|| {
                ui_button(
                    move || SharedString::from(t(lang.get(), "provenance.button")),
                    ButtonVariant::Outline,
                    UiSize::Sm,
                    Some(IconName::Search),
                    false,
                    false,
                    move || trace_state.open_provenance_search(),
                )
                .into_element()
            }),
        )
    }))
}

#[cfg(test)]
mod tests {
    use std::cmp::Ordering;
    use std::sync::Arc;
    use std::time::{Duration, SystemTime};

    use diving_core::{Analyzer, FileTreeItem, ImageLayer, Op};
    use nsh_core::Checked;
    use nsh_core::clipboard::{ClipboardBackend, MemoryClipboard};
    use nsh_engine::{Clock, EngineConfig, Environment, Idiom, Os, Points, Size};
    use nsh_testing::{Headless, LayoutNode, windowed_root};

    use super::super::inspector_workspace;
    use super::*;
    use crate::domain::{DivingService, SharedRef};
    use crate::features::install_desktop_menus_and_keys;
    use crate::ui::app_tokens;

    fn file_tree_fixture() -> Arc<DockerAnalyzeResult> {
        Arc::new(DockerAnalyzeResult {
            layers: vec![
                ImageLayer {
                    digest: "sha256:layer0".to_owned(),
                    cmd: "COPY etc /etc".to_owned(),
                    size: 120,
                    unpack_size: 240,
                    empty: false,
                    ..Default::default()
                },
                ImageLayer {
                    digest: String::new(),
                    cmd: "ENV FOO=bar".to_owned(),
                    size: 0,
                    unpack_size: 0,
                    empty: true,
                    ..Default::default()
                },
            ],
            file_tree_list: vec![
                vec![FileTreeItem {
                    name: "etc".to_owned(),
                    size: 120,
                    op: Op::Added,
                    mode: "drwxr-xr-x".to_owned(),
                    children: vec![FileTreeItem {
                        name: "app.conf".to_owned(),
                        size: 120,
                        op: Op::Added,
                        mode: "-rw-r--r--".to_owned(),
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
                Vec::new(),
            ],
            ..Default::default()
        })
    }

    #[component]
    fn FileTreeHarness() -> impl IntoElement {
        let analyzer = Analyzer::builder().build().expect("ephemeral analyzer");
        let state = AppState::new(DivingService::with_analyzer(analyzer));
        provide_context(state.clone());
        let res = file_tree_fixture();
        state.result.set(Some(res.clone()));
        state.selected_layer.set(0);
        state.tree_expand_all.set(true);
        let mounted = signal(true);
        let switch_state = state.clone();

        view()
            .flex_1()
            .flex_col()
            .bg(move || theme().background)
            .child(
                view()
                    .flex_row()
                    .gap_2()
                    .child(ui_button(
                        "Switch layer 1",
                        ButtonVariant::Ghost,
                        UiSize::Sm,
                        None,
                        false,
                        false,
                        move || switch_state.select_layer(1),
                    ))
                    .child(ui_button(
                        "Unmount file tree",
                        ButtonVariant::Ghost,
                        UiSize::Sm,
                        None,
                        false,
                        false,
                        move || mounted.set(false),
                    )),
            )
            .child(when(mounted, move || {
                file_tree_tab(state.clone(), res.clone())
            }))
    }

    #[test]
    fn copy_digest_timer_safe_on_unmount_resets_on_layer_switch_and_disables_when_empty() {
        let clipboard = Arc::new(MemoryClipboard::new(None));
        let config = EngineConfig {
            environment: Environment {
                os: Os::MacOs,
                idiom: Idiom::Desktop,
                ..Default::default()
            },
            viewport: Size::new(Points(1280.0), Points(820.0)),
            clock: Clock::manual(SystemTime::UNIX_EPOCH),
            clipboard: Some(clipboard.clone()),
            ..EngineConfig::new(windowed_root::<FileTreeHarness>().tokens(app_tokens()))
        };
        let mut app = Headless::start(config).expect("start file_tree harness");

        // Verify filter placeholder is not truncated and Copy digest works & resets on layer switch.
        app.wait_for_within("Copy digest", Duration::from_secs(2))
            .expect("Copy digest visible");
        assert_eq!(app.screen().enabled("Copy digest"), Ok(true));

        // Verify child row (`app.conf`) aligns its icon at +16px from parent folder (`etc`) chevron.
        app.wait_for_within("app.conf", Duration::from_secs(2))
            .expect("child row visible");
        let nodes = app.screen().layout_nodes();
        let etc_x = nodes
            .iter()
            .find(|n| n.text.as_ref().is_some_and(|t| t.text.text == "etc"))
            .map(|n| n.bounds.origin.x.0)
            .expect("etc text node");
        let app_x = nodes
            .iter()
            .find(|n| n.text.as_ref().is_some_and(|t| t.text.text == "app.conf"))
            .map(|n| n.bounds.origin.x.0)
            .expect("app.conf text node");
        // Parent folder has chevron(12)+gap(4)+folder(14)+gap(6)=36 before text;
        // child file at depth 1 has pl(16)+file(14)+gap(6)=36 before text -> exact 0px offset!
        assert!(
            (etc_x - app_x).abs() < 0.5,
            "child file text ({app_x}) must align on same spine as parent folder text ({etc_x})"
        );

        app.press("Copy digest").expect("press Copy digest");
        assert_eq!(clipboard.text().as_deref(), Some("sha256:layer0"));
        app.wait_for_within("Copied", Duration::from_secs(1))
            .expect("Copied state shown");

        // Switching to layer 1 (0 files) resets Copied, disables Copy digest, and hides empty filter/header bars.
        app.press("Switch layer 1").expect("switch to layer 1");
        app.wait_for_within("Copy digest", Duration::from_secs(2))
            .expect("Copied reset on layer switch");
        assert_eq!(app.screen().enabled("Copy digest"), Ok(false));
        app.wait_for_gone("Modifications", Duration::from_secs(2))
            .expect("filter toolbar hidden on 0-file layer");
        assert!(!app.shows("Path"));
        assert!(app.shows("No files in this layer (metadata / config only)."));
        assert!(app.shows("Trace across layers"));

        // Unmounting within 1.5s after copying on layer 0 must not panic.
        app.press("Unmount file tree").expect("unmount tab");
        app.wait_for_gone("Copy digest", Duration::from_secs(2))
            .expect("file tree unmounted");
        app.fast_forward(Duration::from_millis(1600))
            .expect("1.5s copy timer after file tree unmount must not panic");
    }

    #[test]
    fn filter_debounce_timer_safe_on_tab_switch_within_120ms() {
        let config = EngineConfig {
            environment: Environment {
                os: Os::MacOs,
                idiom: Idiom::Desktop,
                ..Default::default()
            },
            viewport: Size::new(Points(1280.0), Points(820.0)),
            clock: Clock::manual(SystemTime::UNIX_EPOCH),
            ..EngineConfig::new(windowed_root::<FileTreeHarness>().tokens(app_tokens()))
        };
        let mut app = Headless::start(config).expect("start file_tree debounce harness");
        app.wait_for_within("Copy digest", Duration::from_secs(2))
            .expect("file tree toolbar ready");

        app.type_text("Filter files in layer", "app.conf")
            .expect("type filter keyword");
        app.press("Unmount file tree")
            .expect("unmount file tree within 120ms");
        app.wait_for_gone("Copy digest", Duration::from_secs(2))
            .expect("file tree unmounted");
        app.fast_forward(Duration::from_millis(200))
            .expect("120ms filter debounce timer after unmount must not panic");
    }

    #[component]
    fn FileTreeFocusNavHarness() -> impl IntoElement {
        let analyzer = Analyzer::builder().build().expect("ephemeral analyzer");
        let state = AppState::new(DivingService::with_analyzer(analyzer));
        install_desktop_menus_and_keys(state.clone());
        let res = file_tree_fixture();
        state.result.set(Some(res.clone()));
        state.route.set(AppRoute::Inspector);
        state.active_tab.set(InspectorTab::FileTree);
        state.selected_layer.set(0);
        state.tree_expand_all.set(true);

        let lang = state.lang;
        let selected_layer = state.selected_layer;
        let selected_file = state.selected_file_path;
        let preview_target = state.preview_target;
        let toggle_lang_state = state.clone();

        view()
            .flex_1()
            .flex_col()
            .bg(move || theme().background)
            .child(
                view()
                    .flex_row()
                    .gap_2()
                    .child(text(move || {
                        format!(
                            "layer={};file={};preview={}",
                            selected_layer.get(),
                            selected_file.get().unwrap_or_default(),
                            preview_target.get().map(|t| t.path).unwrap_or_default()
                        )
                    }))
                    .child(ui_button(
                        move || {
                            SharedString::from(match lang.get() {
                                UiLang::En => "Outside focus",
                                UiLang::Zh => "外部焦点",
                            })
                        },
                        ButtonVariant::Outline,
                        UiSize::Sm,
                        None,
                        false,
                        false,
                        move || toggle_lang_state.set_lang(UiLang::Zh),
                    )),
            )
            .child(file_tree_tab(state, res))
    }

    #[test]
    fn focused_file_tree_arrows_navigate_tree_without_stepping_layers() {
        let config = EngineConfig {
            environment: Environment {
                os: Os::MacOs,
                idiom: Idiom::Desktop,
                ..Default::default()
            },
            viewport: Size::new(Points(1280.0), Points(820.0)),
            ..EngineConfig::new(windowed_root::<FileTreeFocusNavHarness>().tokens(app_tokens()))
        };
        let mut app = Headless::start(config).expect("start file_tree focus nav harness");
        app.wait_for_within("app.conf", Duration::from_secs(2))
            .expect("file tree rows rendered");
        assert!(app.shows("layer=0;file=;preview="));

        // Before FileTree is focused, Up/Down step layers visually (Desc: layer 1 above layer 0).
        app.press_key("up").expect("step up to layer 1");
        app.wait_for_within("layer=1;file=;preview=", Duration::from_secs(2))
            .expect("layer stepped to 1");
        app.press_key("down").expect("step back down to layer 0");
        app.wait_for_within("layer=0;file=;preview=", Duration::from_secs(2))
            .expect("layer stepped back to 0");
        app.wait_for_within("app.conf", Duration::from_secs(2))
            .expect("layer 0 rows visible again");

        // Tab until focus enters the virtualized FileTree (`etc` row gets selected on focus).
        for _ in 0..20 {
            app.press_key("tab").expect("tab forward");
            if app.shows("layer=0;file=etc;preview=") {
                break;
            }
        }
        assert!(
            app.shows("layer=0;file=etc;preview="),
            "Tab should reach FileTree row `etc`"
        );

        // Inside focused FileTree, Down/Up move selected file row and NEVER step layer.
        app.press_key("down").expect("move down inside file tree");
        app.wait_for_within("layer=0;file=etc/app.conf;preview=", Duration::from_secs(2))
            .expect("arrow down selected child row without stepping layer");

        // Pressing Space while row 0 (`etc`) still held focus must open `etc/app.conf` (active selection), not toggle `etc`.
        app.press_key("space")
            .expect("space activates active selected file etc/app.conf");
        app.wait_for_within(
            "layer=0;file=etc/app.conf;preview=etc/app.conf",
            Duration::from_secs(2),
        )
        .expect("Space opened preview for active selection etc/app.conf");

        // Close the preview sheet so FileTree regains active navigation, then step back Up to `etc`.
        app.press_key("escape")
            .expect("escape closes file preview sheet");
        app.press_key("up").expect("move up inside file tree");
        app.wait_for_within(
            "layer=0;file=etc;preview=etc/app.conf",
            Duration::from_secs(2),
        )
        .expect("arrow up selected parent row without stepping layer");

        // Moving focus back out of FileTree (Shift+Tab onto toolbar `Collapse all`) restores global layer stepping.
        app.press_key("shift+tab").expect("tab back out of tree");
        app.press_key("up")
            .expect("step layer up once outside file tree");
        app.wait_for_within("layer=1;file=;preview=etc/app.conf", Duration::from_secs(2))
            .expect("leaving FileTree focus must restore global layer stepping");
    }

    #[component]
    fn CompactToolbarHarness() -> impl IntoElement {
        let analyzer = Analyzer::builder().build().expect("ephemeral analyzer");
        let state = AppState::new(DivingService::with_analyzer(analyzer));
        state.app_sidebar_open.set(true);
        state.sidebar_width.set(px(280.0));
        let res = file_tree_fixture();
        state.result.set(Some(res.clone()));
        let measured_h = signal(0.0f32);
        let compact_paths = state.tree_compact_paths;
        let show_meta = state.tree_show_meta_cols;
        view()
            .flex_col()
            .child(
                view()
                    .w(px(440.0))
                    .flex_col()
                    .on_layout(move |bounds: &Bounds<Points>| {
                        measured_h.set(bounds.size.height.0);
                    })
                    .child(filter_toolbar(state)),
            )
            .child(text(move || {
                format!(
                    "toolbar_h={:.1};compact={};meta={}",
                    measured_h.get(),
                    compact_paths.get(),
                    show_meta.get()
                )
            }))
    }

    #[test]
    fn file_tree_compact_toolbar_stays_within_two_rows_when_narrow() {
        let config = EngineConfig {
            environment: Environment {
                os: Os::MacOs,
                idiom: Idiom::Desktop,
                ..Default::default()
            },
            viewport: Size::new(Points(960.0), Points(640.0)),
            ..EngineConfig::new(windowed_root::<CompactToolbarHarness>().tokens(app_tokens()))
        };
        let mut app = Headless::start(config).expect("start compact toolbar harness");
        app.wait_for_within("Modifications", Duration::from_secs(2))
            .expect("compact checkbox visible");
        let status_text = app
            .screen()
            .texts()
            .into_iter()
            .find(|t| t.starts_with("toolbar_h="))
            .expect("measured toolbar height text")
            .to_owned();
        let height: f32 = status_text
            .split(';')
            .next()
            .expect("height prefix")
            .trim_start_matches("toolbar_h=")
            .parse()
            .expect("numeric height");
        assert!(
            height > 0.0 && height <= 44.0,
            "streamlined filter_toolbar must stay on 1 row (height={height:.1})"
        );

        app.press("Display options")
            .expect("open Display options menu");
        app.wait_for_within("Compact paths", Duration::from_secs(2))
            .expect("Compact paths menu item visible");
        assert!(app.shows("Mode & UID"));
        app.press("Compact paths")
            .expect("toggle Compact paths off");
        app.wait_for_within("text:/compact=false;meta=false/", Duration::from_secs(2))
            .expect("Compact paths state toggled");

        app.press("Display options")
            .expect("reopen Display options menu");
        app.wait_for_within("Mode & UID", Duration::from_secs(2))
            .expect("Mode & UID menu item visible");
        app.press("Mode & UID").expect("toggle Mode & UID on");
        app.wait_for_within("text:/compact=false;meta=true/", Duration::from_secs(2))
            .expect("Mode & UID state toggled");
    }

    #[component]
    fn CommandWrapRawHarness() -> impl IntoElement {
        let analyzer = Analyzer::builder().build().expect("ephemeral analyzer");
        let state = AppState::new(DivingService::with_analyzer(analyzer));
        assert!(
            state.command_wrap.get_untracked(),
            "command_wrap must default to true"
        );
        assert!(
            !state.command_raw.get_untracked(),
            "command_raw must default to false"
        );
        let res = Arc::new(DockerAnalyzeResult {
            layers: vec![ImageLayer {
                digest: "sha256:redis".to_owned(),
                cmd: r#"RUN |2 URL=https://example.com SHA=abc /bin/sh -c set -eux; sed -ri 's!cd jemalloc && ./configure !x!' Makefile; if [ "$A" = "1" ]; then make all; fi # buildkit"#.to_owned(),
                size: 120,
                unpack_size: 240,
                empty: false,
                ..Default::default()
            }],
            file_tree_list: vec![Vec::new()],
            ..Default::default()
        });
        view()
            .flex_1()
            .flex_col()
            .child(command_inspector(state.clone(), res))
            .child(text(move || {
                format!(
                    "wrap={};raw={}",
                    state.command_wrap.get(),
                    state.command_raw.get()
                )
            }))
    }

    #[test]
    fn command_inspector_defaults_wrap_on_and_toggles_raw_formatting() {
        let config = EngineConfig {
            environment: Environment {
                os: Os::MacOs,
                idiom: Idiom::Desktop,
                ..Default::default()
            },
            viewport: Size::new(Points(1280.0), Points(820.0)),
            ..EngineConfig::new(windowed_root::<CommandWrapRawHarness>().tokens(app_tokens()))
        };
        let mut app = Headless::start(config).expect("start command wrap/raw harness");
        app.wait_for_within("wrap=true;raw=false", Duration::from_secs(2))
            .expect("wrap=true and raw=false by default");
        assert_eq!(
            app.screen()
                .accessibility_state("role:button[Raw]")
                .map(|s| s.pressed),
            Ok(Some(Checked::False))
        );
        assert_eq!(
            app.screen()
                .accessibility_state("role:button[Wrap]")
                .map(|s| s.pressed),
            Ok(Some(Checked::True))
        );
        app.wait_for_within("# ARG URL=https://example.com", Duration::from_secs(2))
            .expect("BuildKit ARG extracted");
        assert!(
            app.shows("sed -ri 's!cd jemalloc && ./configure !x!' Makefile; \\"),
            "missing sed line in {:?}",
            app.screen().texts()
        );
        assert!(
            app.screen().texts().contains(&"    make all; \\"),
            "missing indented make line in {:?}",
            app.screen().texts()
        );

        app.press("Raw").expect("toggle Raw mode");
        app.wait_for_within("wrap=true;raw=true", Duration::from_secs(2))
            .expect("command_raw toggled on");
        assert_eq!(
            app.screen()
                .accessibility_state("role:button[Raw]")
                .map(|s| s.pressed),
            Ok(Some(Checked::True))
        );
        assert!(
            app.screen()
                .texts()
                .iter()
                .any(|t| t.contains("# buildkit")),
            "missing raw buildkit suffix in {:?}",
            app.screen().texts()
        );

        app.press("Wrap").expect("toggle Wrap off");
        app.wait_for_within("wrap=false;raw=true", Duration::from_secs(2))
            .expect("command_wrap toggled off");
        assert_eq!(
            app.screen()
                .accessibility_state("role:button[Wrap]")
                .map(|s| s.pressed),
            Ok(Some(Checked::False))
        );
    }

    #[test]
    fn command_code_max_height_adapts_to_viewport_and_expansion() {
        assert!((command_code_max_height(820.0, false, false, false).0 - 147.6).abs() < 0.1);
        assert!((command_code_max_height(820.0, false, true, false).0 - 229.6).abs() < 0.1);
        assert!((command_code_max_height(1200.0, false, false, false).0 - 148.0).abs() < 0.1);
        assert!((command_code_max_height(1200.0, false, true, false).0 - 260.0).abs() < 0.1);
        assert!((command_code_max_height(460.0, false, false, false).0 - 82.8).abs() < 0.1);
        assert!((command_code_max_height(460.0, false, true, false).0 - 128.8).abs() < 0.1);
        assert!((command_code_max_height(600.0, true, false, false).0 - 93.6).abs() < 0.1);
        assert!((command_code_max_height(600.0, true, true, false).0 - 145.6).abs() < 0.1);
        assert!((command_code_max_height(384.0, false, false, true).0 - 32.0).abs() < 0.1);
        assert!((command_code_max_height(480.0, false, false, true).0 - 48.0).abs() < 0.1);
        assert!((command_code_max_height(384.0, false, true, true).0 - 115.2).abs() < 0.1);
    }

    #[component]
    fn LongCommandFileTreeHarness() -> impl IntoElement {
        let analyzer = Analyzer::builder().build().expect("ephemeral analyzer");
        let state = AppState::new(DivingService::with_analyzer(analyzer));
        provide_context(state.clone());

        let cmd_body = (1..=60)
            .map(|i| format!("echo step-{i}"))
            .collect::<Vec<_>>()
            .join("; ");
        let children = (1..=12)
            .map(|i| FileTreeItem {
                name: format!("file-{i:02}.dat"),
                size: i * 1024,
                op: Op::Added,
                mode: "-rw-r--r--".to_owned(),
                ..Default::default()
            })
            .collect();
        let res = Arc::new(DockerAnalyzeResult {
            layers: vec![ImageLayer {
                digest: "sha256:longcmd".to_owned(),
                cmd: format!("/bin/sh -c {cmd_body}"),
                size: 4096,
                unpack_size: 8192,
                empty: false,
                ..Default::default()
            }],
            file_tree_list: vec![vec![FileTreeItem {
                name: "app".to_owned(),
                size: 78_000,
                op: Op::Added,
                mode: "drwxr-xr-x".to_owned(),
                children,
                ..Default::default()
            }]],
            ..Default::default()
        });
        state.result.set(Some(res.clone()));
        state.selected_layer.set(0);
        state.tree_expand_all.set(true);

        view()
            .flex_1()
            .min_h(px(0.0))
            .flex_col()
            .bg(move || theme().background)
            .child(file_tree_tab(state, res))
    }

    #[test]
    fn expanded_command_inspector_stays_bounded_and_preserves_file_tree_height() {
        let config = EngineConfig {
            environment: Environment {
                os: Os::MacOs,
                idiom: Idiom::Desktop,
                ..Default::default()
            },
            viewport: Size::new(Points(1280.0), Points(500.0)),
            ..EngineConfig::new(windowed_root::<LongCommandFileTreeHarness>().tokens(app_tokens()))
        };
        let mut app = Headless::start(config).expect("start long command file_tree harness");
        app.wait_for_within("Show 52 more lines", Duration::from_secs(2))
            .expect("Show 52 more lines button rendered");
        app.wait_for_within("file-01.dat", Duration::from_secs(2))
            .expect("file tree rows rendered");

        let collect_vertical_scrolls = |app: &Headless| {
            let mut nodes: Vec<_> = app
                .screen()
                .layout_nodes()
                .into_iter()
                .filter(|n| n.scroll.as_ref().is_some_and(|s| !s.horizontal))
                .collect();
            nodes.sort_by(|a, b| {
                a.bounds
                    .origin
                    .y
                    .0
                    .partial_cmp(&b.bounds.origin.y.0)
                    .unwrap_or(Ordering::Equal)
            });
            nodes
        };

        let before = collect_vertical_scrolls(&app);
        assert!(
            before.len() >= 2,
            "expected command scroll + virtual_list scroll, got {}",
            before.len()
        );
        let cmd_before = &before[0];
        let tree_before = &before[before.len() - 1];
        assert!(
            cmd_before.bounds.size.height.0 <= 96.0,
            "collapsed command box must stay compact on 500pt viewport (got {:.1})",
            cmd_before.bounds.size.height.0
        );
        assert!(
            tree_before.bounds.size.height.0 >= 120.0,
            "file tree must keep generous height when collapsed (got {:.1})",
            tree_before.bounds.size.height.0
        );

        app.press("Show 52 more lines")
            .expect("expand 60-line command");
        app.wait_for_within("Collapse", Duration::from_secs(2))
            .expect("command expanded");

        let after = collect_vertical_scrolls(&app);
        let cmd_after = &after[0];
        let tree_after = &after[after.len() - 1];
        assert!(
            cmd_after.bounds.size.height.0 > 0.0 && cmd_after.bounds.size.height.0 <= 180.0,
            "expanded command scroll box must stay bounded on 500pt viewport (got {:.1})",
            cmd_after.bounds.size.height.0
        );
        assert!(
            tree_after.bounds.size.height.0 >= 80.0,
            "file tree must stay visible and scrollable when command is expanded (got {:.1})",
            tree_after.bounds.size.height.0
        );
        assert!(
            tree_after.bounds.origin.y.0 + tree_after.bounds.size.height.0 <= 500.5,
            "file tree must remain inside 500pt viewport (bottom={:.1})",
            tree_after.bounds.origin.y.0 + tree_after.bounds.size.height.0
        );

        let cmd_id = cmd_after.id;
        app.scroll(&format!("view:{cmd_id}"), px(300.0))
            .expect("scroll expanded command box");
        app.wait_for_within("echo step-60", Duration::from_secs(2))
            .expect("bottom line of expanded command becomes visible after scroll");
    }

    #[component]
    fn RawLongCommandInspectorHarness() -> impl IntoElement {
        let analyzer = Analyzer::builder().build().expect("ephemeral analyzer");
        let state = AppState::new(DivingService::with_analyzer(analyzer));
        provide_context(state.clone());

        let single_line_cmd = concat!(
            "RUN |2 REDIS_DOWNLOAD_URL=https://github.com/redis/redis/releases/download/8.12.0/redis-full-8.12.0.tar.gz ",
            "REDIS_DOWNLOAD_SHA=e9d9fb3a6e62960f064f5281fcb42e99692d2c420701d151fbe4327ff57e30bd ",
            "/bin/sh -c set -eux;   apk add --no-cache --virtual .build-deps     coreutils     dpkg-dev dpkg     gcc     linux-headers     musl-dev     openssl-dev     zstd-dev     g++;   ",
            "arch=\"$(dpkg --print-architecture | awk -F- '{ print $NF }')\";   case \"$arch\" in     'amd64') BUILD_WITH_MODULES=yes ;;     'arm64') BUILD_WITH_MODULES=yes ;;     *) echo >&2 \"Modules are NOT supported! unsupported architecture: '$arch'\"; BUILD_WITH_MODULES=no ;;   esac;   ",
            "if [ \"$BUILD_WITH_MODULES\" = \"yes\" ]; then     apk add --no-cache --virtual .module-build-deps       autoconf       automake       bash       bsd-compat-headers       clang21-libclang       cmake       curl       g++       git       libffi-dev       lld       make       ninja       openssh       openssl       py-virtualenv       py3-cryptography       py3-pip       python3       python3-dev       rsync       tar       unzip       which       xsimd       xz;   fi;   ",
            "pip install -q --upgrade setuptools;   PIP_BREAK_SYSTEM_PACKAGES=1 pip install -q addict toml jinja2 ramp-packer ;   ",
            "wget -O redis.tar.gz \"$REDIS_DOWNLOAD_URL\";   echo \"$REDIS_DOWNLOAD_SHA *redis.tar.gz\" | sha256sum -c -;   mkdir -p /usr/src/redis;   tar -xzf redis.tar.gz -C /usr/src/redis --strip-components=1;   rm redis.tar.gz;   ",
            "grep -E '^ *createBoolConfig[(]\"protected-mode\",.*, *1 *,.*[)],$' /usr/src/redis/src/config.c;   sed -ri 's!^( *createBoolConfig[(]\"protected-mode\",.*, *)[1]( *,.*[)],)$!\\10\\2!' /usr/src/redis/src/config.c;   grep -E '^ *createBoolConfig[(]\"protected-mode\",.*, *0 *,.*[)],$' /usr/src/redis/src/config.c;   ",
            "gnuArch=\"$(dpkg-architecture --query DEB_BUILD_GNU_TYPE)\";   extraJemallocConfigureFlags=\"--build=$gnuArch\";   dpkgArch=\"$(dpkg --print-architecture)\";   case \"${dpkgArch##*-}\" in     amd64 | i386 | x32)       extraJemallocConfigureFlags=\"$extraJemallocConfigureFlags --with-lg-page=12\" ;;     *)       extraJemallocConfigureFlags=\"$extraJemallocConfigureFlags --with-lg-page=16\" ;;   esac;   extraJemallocConfigureFlags=\"$extraJemallocConfigureFlags --with-lg-hugepage=21\";   ",
            "grep -F 'cd jemalloc && ./configure ' /usr/src/redis/deps/Makefile;   sed -ri 's!cd jemalloc && ./configure !&'\"$extraJemallocConfigureFlags\"' !' /usr/src/redis/deps/Makefile;   grep -F \"cd jemalloc && ./configure $extraJemallocConfigureFlags \" /usr/src/redis/deps/Makefile;   ",
            "export RUST_DYN_CRT=1;   export PATH=\"/usr/lib/llvm21/bin:$PATH\";   export BUILD_TLS=yes;   export BUILD_COMPRESSION=yes;   if [ \"$BUILD_WITH_MODULES\" = \"yes\" ]; then     export LTO=1;     make -C /usr/src/redis/modules install-rust INSTALL_RUST_TOOLCHAIN=yes;     make -C /usr/src/redis -j \"$(nproc)\" deploy;     make -C /usr/src/redis/modules uninstall-rust INSTALL_RUST_TOOLCHAIN=yes;   else     make -C /usr/src/redis -j \"$(nproc)\" deploy redis;   fi;   ",
            "rm -r /usr/src/redis;   runDeps=\"$(scanelf --needed --nobanner --format '%n#p' --recursive /usr/local     | tr ',' '\\n'     | sort -u     | awk 'system(\"[ -e /usr/local/lib/\" $1 \" ]\") == 0 { next } { print \"so:\" $1 }'     )\";   apk add --no-network --virtual .redis-rundeps $runDeps;   if [ \"$BUILD_WITH_MODULES\" = \"yes\" ]; then     apk del --no-network .module-build-deps;   fi;   apk del --no-network .build-deps;   rm -rf ~/.cache ~/.gitconfig;   redis-cli --version;   redis-server --version; # buildkit"
        );
        let children = (1..=30)
            .map(|i| FileTreeItem {
                name: format!("file-{i:02}.dat"),
                size: i * 1024,
                op: Op::Added,
                mode: "-rw-r--r--".to_owned(),
                ..Default::default()
            })
            .collect();
        let res = Arc::new(DockerAnalyzeResult {
            os: "linux".to_owned(),
            arch: "amd64".to_owned(),
            base_os: "Alpine Linux 3.23.8".to_owned(),
            size: 41_000_000,
            total_size: 114_200_000,
            layers: vec![ImageLayer {
                digest: "sha256:redis8".to_owned(),
                cmd: single_line_cmd.to_owned(),
                size: 37_100_000,
                unpack_size: 114_200_000,
                empty: false,
                ..Default::default()
            }],
            file_tree_list: vec![vec![FileTreeItem {
                name: "usr".to_owned(),
                size: 114_200_000,
                op: Op::Added,
                mode: "drwxr-xr-x".to_owned(),
                children,
                ..Default::default()
            }]],
            ..Default::default()
        });
        let summary = SharedRef::new(res.summary());
        state.result.set(Some(res));
        state.summary.set(Some(summary));
        state.current_image.set("redis:8.12.0".to_owned());
        state.selected_layer.set(0);
        state.tree_expand_all.set(true);

        view()
            .flex_1()
            .min_h(px(0.0))
            .flex_col()
            .bg(move || theme().background)
            .child(inspector_workspace(state))
    }

    fn collect_right_pane_scrolls(app: &Headless) -> Vec<LayoutNode> {
        let mut right_scrolls: Vec<_> = app
            .screen()
            .layout_nodes()
            .into_iter()
            .filter(|n| {
                n.scroll.as_ref().is_some_and(|s| !s.horizontal) && n.bounds.origin.x.0 >= 240.0
            })
            .collect();
        right_scrolls.sort_by(|a, b| {
            a.bounds
                .origin
                .y
                .0
                .partial_cmp(&b.bounds.origin.y.0)
                .unwrap_or(Ordering::Equal)
        });
        right_scrolls
    }

    #[test]
    fn raw_single_line_long_command_stays_bounded_and_scrollable_in_inspector() {
        let config = EngineConfig {
            environment: Environment {
                os: Os::MacOs,
                idiom: Idiom::Desktop,
                ..Default::default()
            },
            viewport: Size::new(Points(1200.0), Points(823.0)),
            ..EngineConfig::new(
                windowed_root::<RawLongCommandInspectorHarness>().tokens(app_tokens()),
            )
        };
        let mut app = Headless::start(config).expect("start raw long command inspector harness");
        app.wait_for_within("Raw", Duration::from_secs(2))
            .expect("Raw toggle visible");
        app.wait_for_within("file-01.dat", Duration::from_secs(2))
            .expect("file tree rows rendered");

        app.press("Raw").expect("toggle Raw mode on");
        app.wait_for_within("text:/REDIS_DOWNLOAD_URL=/", Duration::from_secs(2))
            .expect("raw command rendered");

        let right_scrolls = collect_right_pane_scrolls(&app);
        assert!(
            right_scrolls.len() >= 2,
            "expected cmd_scroll + tree_scroll in right pane, got {}",
            right_scrolls.len()
        );
        let cmd_scroll = &right_scrolls[0];
        let tree_scroll = &right_scrolls[right_scrolls.len() - 1];
        let cmd_h = cmd_scroll.bounds.size.height.0;
        let cmd_w = cmd_scroll.bounds.size.width.0;
        let cmd_content_h = cmd_scroll
            .scroll
            .as_ref()
            .and_then(|s| s.content_size)
            .map_or(0.0, |s| s.height.0);
        let tree_h = tree_scroll.bounds.size.height.0;
        let tree_bottom = tree_scroll.bounds.origin.y.0 + tree_h;
        assert!(
            cmd_h > 0.0 && cmd_h <= 152.0,
            "raw wrapped command box must stay bounded on 823pt viewport (got {cmd_h:.1})"
        );
        assert!(
            cmd_content_h > cmd_h + 50.0,
            "raw wrapped command box must be vertically scrollable (content={cmd_content_h:.1}, box={cmd_h:.1})"
        );
        assert!(
            tree_h >= 380.0 && tree_bottom <= 823.5,
            "file tree must retain generous height inside 823pt viewport (h={tree_h:.1}, bottom={tree_bottom:.1})"
        );

        let raw_text_node = app
            .screen()
            .layout_nodes()
            .into_iter()
            .find(|n| {
                n.text
                    .as_ref()
                    .is_some_and(|t| t.text.text.contains("REDIS_DOWNLOAD_URL="))
            })
            .expect("raw command text node");
        assert!(
            raw_text_node.bounds.size.width.0 <= cmd_w + 0.5,
            "wrapped raw text must fit within command scroll width (text_w={:.1}, scroll_w={cmd_w:.1})",
            raw_text_node.bounds.size.width.0
        );

        let cmd_id = cmd_scroll.id;
        app.scroll(&format!("view:{cmd_id}"), px(800.0))
            .expect("scroll raw wrapped command box");
        app.wait_for_within("text:/redis-server --version;/", Duration::from_secs(2))
            .expect("tail of scrolled raw command visible");

        app.press("Wrap").expect("toggle Wrap off");
        let unwrapped_scrolls = collect_right_pane_scrolls(&app);
        let unwrapped_cmd = &unwrapped_scrolls[0];
        let unwrapped_tree = &unwrapped_scrolls[unwrapped_scrolls.len() - 1];
        assert!(
            unwrapped_cmd.bounds.size.height.0 <= 48.0,
            "unwrapped single-line command box must shrink to compact single row (got {:.1})",
            unwrapped_cmd.bounds.size.height.0
        );
        assert!(
            unwrapped_tree.bounds.size.height.0 >= 480.0,
            "file tree must reclaim space when Wrap is turned off (got {:.1})",
            unwrapped_tree.bounds.size.height.0
        );

        // Min-window height (640pt) must also keep command compact and file tree generous.
        let min_config = EngineConfig {
            environment: Environment {
                os: Os::MacOs,
                idiom: Idiom::Desktop,
                ..Default::default()
            },
            viewport: Size::new(Points(1200.0), Points(640.0)),
            ..EngineConfig::new(
                windowed_root::<RawLongCommandInspectorHarness>().tokens(app_tokens()),
            )
        };
        let mut min_app = Headless::start(min_config).expect("start 640pt inspector harness");
        min_app
            .wait_for_within("Raw", Duration::from_secs(2))
            .expect("Raw toggle visible on 640pt viewport");
        min_app
            .wait_for_within("file-01.dat", Duration::from_secs(2))
            .expect("file tree visible on 640pt viewport");
        min_app.press("Raw").expect("toggle Raw on 640pt viewport");
        min_app
            .wait_for_within("text:/REDIS_DOWNLOAD_URL=/", Duration::from_secs(2))
            .expect("raw command rendered on 640pt viewport");
        let min_scrolls = collect_right_pane_scrolls(&min_app);
        assert!(
            min_scrolls.len() >= 2,
            "expected cmd_scroll + tree_scroll on 640pt viewport"
        );
        assert!(
            min_scrolls[0].bounds.size.height.0 <= 120.0,
            "command box must stay compact on 640pt min viewport (got {:.1})",
            min_scrolls[0].bounds.size.height.0
        );
        assert!(
            min_scrolls[min_scrolls.len() - 1].bounds.size.height.0 >= 240.0,
            "file tree must stay >= 240pt on 640pt min viewport (got {:.1})",
            min_scrolls[min_scrolls.len() - 1].bounds.size.height.0
        );
    }
}
