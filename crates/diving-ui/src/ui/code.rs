//! Read-only code, diff, image, archive, and structured binary viewers.

use std::time::Duration;

use nsh_base::text_view::Image as MarkdownImage;
use nsh_base::{
    DiffLayout, TextViewCodeAction, TextViewImageContext, TextViewLinkPressEvent, TextViewLinks,
    TextViewPart, TextViewParts, diff_view, editor, text_view, theme,
};
use nsh_core::element::{ImageSrc, InContext};
use nsh_core::prelude::*;

use crate::domain::{ArchiveEntryPreview, ArchivePreviewMeta, StructuredPreviewMeta, format_bytes};
use crate::ui::button::{ButtonVariant, UiSize, ui_button};
use crate::ui::data::{
    DataTableAlign, DataTableCell, DataTableColumnPress, DataTableRows, DataTableSelection,
    DataTableSort, DataTableSortDirection, next_data_table_sort, ui_data_column, ui_data_table,
    ui_table, ui_table_body, ui_table_cell, ui_table_row,
};
use crate::ui::icons::IconName;
use crate::ui::theme::{
    ambient_lang_signal, apply_scroll_edge_fade_vertical, font_mono_family, is_terminal,
    localized_ui_label, radius_control, radius_inset,
};

/// Read-only syntax-highlighted code viewer (used for Dockerfile & text file preview).
pub fn ui_code_viewer(
    content: impl IntoReactive<Option<SharedString>>,
    language: impl IntoReactive<Option<SharedString>>,
    soft_wrap: impl IntoReactive<bool>,
    accessibility_label: impl Into<SharedString>,
) -> impl IntoElement {
    let content = content.into_reactive();
    let language = language.into_reactive();
    let soft_wrap = soft_wrap.into_reactive();
    view()
        .flex_1()
        .min_h(px(0.0))
        .rounded(radius_control)
        .bg(move || theme().muted)
        .border_1()
        .border_color(move || theme().border)
        .overflow_hidden()
        .child(
            editor()
                .value(move || content.get())
                .language(move || language.get())
                .read_only(true)
                .line_numbers(true)
                .soft_wrap(move || soft_wrap.get())
                .folding(true)
                .font_family(font_mono_family())
                .font_size(px(12.0))
                .line_height(px(19.0))
                .accessibility_label(accessibility_label.into())
                .flex_1(),
        )
}

#[derive(Clone, PartialEq, Props)]
struct MarkdownTextViewProps {
    markdown: Prop<Option<SharedString>>,
}

fn is_safe_external_http_url(url: &str) -> bool {
    let trimmed = url.trim();
    trimmed.starts_with("https://") || trimmed.starts_with("http://")
}

fn markdown_image_placeholder(image: &MarkdownImage) -> String {
    let alt = image.alt.trim();
    if !alt.is_empty() {
        return format!("[{alt}]");
    }
    let src = image.src.trim();
    if !src.is_empty() {
        return format!("[{src}]");
    }
    "[image]".to_owned()
}

fn markdown_parts(terminal: bool) -> TextViewParts {
    let base = TextViewParts::new()
        .part(TextViewPart::Code, |s| {
            s.font_family(font_mono_family())
                .bg(move || theme().muted)
                .text_color(move || theme().foreground)
        })
        .part(TextViewPart::CodeBlockCode, |s| {
            s.font_family(font_mono_family())
        })
        .part(TextViewPart::Link, |s| {
            s.text_color(move || theme().primary)
        });
    if terminal {
        return base.part(TextViewPart::Root, |s| {
            s.text_color(move || theme().foreground)
        });
    }
    base.part(TextViewPart::Root, |s| {
        s.text_size(px(13.0))
            .line_height(px(21.0))
            .text_color(move || theme().foreground)
    })
    .part(TextViewPart::Heading1, |s| {
        s.text_size(px(18.0))
            .line_height(px(25.0))
            .font_weight(FontWeight::BOLD)
            .text_color(move || theme().foreground)
    })
    .part(TextViewPart::Heading2, |s| {
        s.text_size(px(15.5))
            .line_height(px(22.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(move || theme().foreground)
    })
    .part(TextViewPart::Heading3, |s| {
        s.text_size(px(14.0))
            .line_height(px(20.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(move || theme().foreground)
    })
    .part(TextViewPart::Code, |s| {
        s.text_size(px(12.0)).px_1().py_0p5().rounded(radius_inset)
    })
    .part(TextViewPart::CodeBlock, |s| {
        s.rounded(radius_inset)
            .border_1()
            .border_color(move || theme().border)
            .bg(move || theme().muted)
    })
    .part(TextViewPart::CodeBlockCode, |s| {
        s.text_size(px(12.0)).line_height(px(18.5))
    })
    .part(TextViewPart::Blockquote, |s| {
        s.border_l(px(2.0))
            .border_color(move || theme().border)
            .pl(px(12.0))
            .text_color(move || theme().muted_foreground)
    })
    .part(TextViewPart::Rule, |s| {
        s.border_color(move || theme().border)
    })
    .part(TextViewPart::TableHead, |s| s.bg(move || theme().muted))
}

#[component]
fn MarkdownTextView(props: MarkdownTextViewProps) -> impl IntoElement {
    provide_context(markdown_parts(is_terminal()));
    let lang_sig = ambient_lang_signal();
    text_view()
        .markdown(props.markdown)
        .selectable(true)
        .links(TextViewLinks::Report)
        .code_block_actions(move || {
            vec![
                TextViewCodeAction::new("copy")
                    .with_label(localized_ui_label(lang_sig, "Copy", "复制")),
            ]
        })
        .render_image(
            |InContext(img, _): &InContext<MarkdownImage, TextViewImageContext>| {
                text(markdown_image_placeholder(img))
                    .text_xs()
                    .text_color(move || theme().muted_foreground)
            },
        )
        .on_link_press(move |event: &TextViewLinkPressEvent| {
            if is_safe_external_http_url(&event.url) {
                drop(open_url(event.url.as_str()));
            }
        })
}

/// Read-only rendered Markdown viewer built over `nsh_base::text_view` with semantic tokens,
/// safe link handling (`http://` / `https://` only), code-block copy actions, and offline image
/// placeholder rendering so untrusted container files never trigger remote or local image fetches.
pub fn ui_markdown_viewer(
    content: impl IntoReactive<Option<SharedString>>,
    accessibility_label: impl Into<SharedString>,
) -> impl IntoElement {
    let content = content.into_reactive();
    let terminal = is_terminal();
    apply_scroll_edge_fade_vertical(
        scroll()
            .flex_1()
            .min_h(px(0.0))
            .rounded(radius_control)
            .border_1()
            .border_color(move || theme().border)
            .bg(move || theme().card)
            .label(accessibility_label.into()),
    )
    .child(
        view()
            .w_full()
            .min_w(px(0.0))
            .when(!terminal, |el| el.p_4())
            .when(terminal, |el| el.p_1())
            .child(markdown_text_view().markdown(move || content.get())),
    )
}

/// Monospace copyable configuration/command snippet block with inline `Copy -> Copied` feedback.
pub fn ui_code_snippet(
    code: impl IntoReactive<SharedString>,
    accessibility_label: impl Into<SharedString>,
) -> impl IntoElement {
    let code = code.into_reactive();
    let code_text = code.clone();
    let lang_sig = ambient_lang_signal();
    let copied = signal(false);
    let copy_seq = signal(0_u64);
    let label: SharedString = accessibility_label.into();

    view()
        .w_full()
        .px_3()
        .py_2p5()
        .rounded(radius_control)
        .bg(move || theme().muted)
        .border_1()
        .border_color(move || theme().border)
        .flex_row()
        .items_start()
        .justify_between()
        .gap_2()
        .label(label)
        .child(
            view().flex_1().min_w(px(0.0)).child(
                text(move || code_text.get())
                    .text_xs()
                    .line_height(px(18.0))
                    .font_family(font_mono_family())
                    .text_color(move || theme().foreground),
            ),
        )
        .child(view().flex_shrink_0().child(dynamic(move || {
            let is_copied = copied.get();
            let code_for_click = code.clone();
            ui_button(
                move || {
                    if copied.get() {
                        localized_ui_label(lang_sig, "Copied", "已复制")
                    } else {
                        localized_ui_label(lang_sig, "Copy", "复制")
                    }
                },
                ButtonVariant::Outline,
                UiSize::Xs,
                Some(if is_copied {
                    IconName::Check
                } else {
                    IconName::Copy
                }),
                false,
                false,
                move || {
                    let payload = untracked(|| code_for_click.get()).as_str().to_owned();
                    if payload.trim().is_empty() {
                        return;
                    }
                    drop(set_clipboard_text(payload));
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
        })))
}

/// Read-only hex dump viewer without redundant line numbers (hex rows already carry byte offsets).
pub fn ui_hex_viewer(
    content: impl IntoReactive<Option<SharedString>>,
    accessibility_label: impl Into<SharedString>,
) -> impl IntoElement {
    let content = content.into_reactive();
    view()
        .flex_1()
        .min_h(px(0.0))
        .rounded(radius_control)
        .bg(move || theme().muted)
        .border_1()
        .border_color(move || theme().border)
        .overflow_hidden()
        .child(
            editor()
                .value(move || content.get())
                .read_only(true)
                .line_numbers(false)
                .soft_wrap(false)
                .folding(false)
                .font_family(font_mono_family())
                .font_size(px(12.0))
                .line_height(px(18.5))
                .accessibility_label(accessibility_label.into())
                .flex_1(),
        )
}

/// Read-only syntax-highlighted patch/text diff viewer built over `nsh_base::diff_view`.
pub fn ui_diff_viewer(
    old_value: impl IntoReactive<Option<SharedString>>,
    new_value: impl IntoReactive<Option<SharedString>>,
    language: impl IntoReactive<Option<SharedString>>,
    split: impl IntoReactive<bool>,
) -> impl IntoElement {
    let old_value = old_value.into_reactive();
    let new_value = new_value.into_reactive();
    let language = language.into_reactive();
    let split = split.into_reactive();
    view()
        .flex_1()
        .min_h(px(0.0))
        .rounded(radius_control)
        .bg(move || theme().card)
        .border_1()
        .border_color(move || theme().border)
        .overflow_hidden()
        .child(
            diff_view()
                .old_value(move || old_value.get())
                .new_value(move || new_value.get())
                .language(move || language.get())
                .layout(move || {
                    if split.get() {
                        DiffLayout::Split
                    } else {
                        DiffLayout::Unified
                    }
                })
                .font_family(font_mono_family())
                .font_size(px(12.0))
                .line_height(px(19.0))
                .flex_1(),
        )
}

fn stage_display_dimensions(natural_size: Option<(u32, u32)>, fit_to_stage: bool) -> (f32, f32) {
    let Some((w, h)) = natural_size else {
        return (360.0, 240.0);
    };
    let w = (w.max(1) as f32).min(4096.0);
    let h = (h.max(1) as f32).min(4096.0);
    if !fit_to_stage {
        return (w, h);
    }
    const MAX_FIT_W: f32 = 560.0;
    const MAX_FIT_H: f32 = 360.0;
    if w <= MAX_FIT_W && h <= MAX_FIT_H {
        return (w, h);
    }
    let scale = (MAX_FIT_W / w).min(MAX_FIT_H / h);
    ((w * scale).max(1.0), (h * scale).max(1.0))
}

/// Framed image / SVG preview stage using semantic surface tokens.
pub fn ui_image_stage(
    data_uri: Option<SharedString>,
    svg_markup: Option<SharedString>,
    natural_size: Option<(u32, u32)>,
    fit_to_stage: bool,
    accessibility_label: impl Into<SharedString>,
) -> impl IntoElement {
    let label = accessibility_label.into();
    let (disp_w, disp_h) = stage_display_dimensions(natural_size, fit_to_stage);
    let media_el: AnyElement = if let Some(markup) = svg_markup {
        svg(ImageSrc::svg_markup(markup.as_str()))
            .w(px(disp_w))
            .h(px(disp_h))
            .role(AccessibilityRole::Image)
            .label(label)
            .into_element()
    } else if let Some(uri) = data_uri {
        image(uri)
            .object_fit(ResizeMode::Contain)
            .w(px(disp_w))
            .h(px(disp_h))
            .role(AccessibilityRole::Image)
            .label(label)
            .into_element()
    } else {
        view().into_element()
    };

    scroll()
        .flex_1()
        .min_h(px(0.0))
        .rounded(radius_control)
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().muted)
        .child(
            view()
                .flex_1()
                .min_h(px(240.0))
                .p_6()
                .items_center()
                .justify_center()
                .child(
                    view()
                        .rounded(radius_inset)
                        .border_1()
                        .border_color(move || theme().border)
                        .bg(move || theme().card)
                        .p_4()
                        .items_center()
                        .justify_center()
                        .child(media_el),
                ),
        )
}

/// Structured binary inspector view displaying summary, key/value fields, and sections.
pub fn ui_structured_viewer(meta: &StructuredPreviewMeta) -> impl IntoElement {
    let summary = meta.summary.clone();
    let fields = meta.fields.clone();
    let sections = meta.sections.clone();

    scroll()
        .flex_1()
        .min_h(px(0.0))
        .rounded(radius_control)
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().muted)
        .child(
            view()
                .flex_col()
                .gap_3()
                .p_3()
                .child(
                    view()
                        .rounded(radius_inset)
                        .border_1()
                        .border_color(move || theme().border)
                        .bg(move || theme().card)
                        .px_3()
                        .py_2p5()
                        .child(
                            text(summary)
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().foreground),
                        ),
                )
                .when(!fields.is_empty(), |col| {
                    let row_count = fields.len();
                    col.child(
                        ui_table("Structured file metadata")
                            .rounded(radius_inset)
                            .border_1()
                            .border_color(move || theme().border)
                            .bg(move || theme().card)
                            .child(ui_table_body().children(fields.into_iter().enumerate().map(
                                move |(idx, entry)| {
                                    ui_table_row()
                                        .items_start()
                                        .gap_3()
                                        .px_3()
                                        .py_1p5()
                                        .when(idx + 1 < row_count, |row| {
                                            row.border_b_1().border_color(move || theme().border)
                                        })
                                        .child(
                                            ui_table_cell().w(px(150.0)).flex_shrink_0().child(
                                                text(entry.label)
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(move || theme().muted_foreground),
                                            ),
                                        )
                                        .child(
                                            ui_table_cell().flex_1().min_w(px(0.0)).child(
                                                text(entry.value)
                                                    .text_xs()
                                                    .font_family(font_mono_family())
                                                    .text_color(move || theme().foreground),
                                            ),
                                        )
                                },
                            ))),
                    )
                })
                .children(sections.into_iter().filter_map(|sec| {
                    if sec.items.is_empty() {
                        return None;
                    }
                    let joined = sec.items.join("\n");
                    Some(
                        view()
                            .flex_col()
                            .gap_1()
                            .child(
                                text(sec.title)
                                    .role(AccessibilityRole::Header)
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || theme().muted_foreground),
                            )
                            .child(
                                view()
                                    .rounded(radius_inset)
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .bg(move || theme().card)
                                    .px_3()
                                    .py_2()
                                    .child(
                                        text(joined)
                                            .text_xs()
                                            .font_family(font_mono_family())
                                            .text_color(move || theme().foreground),
                                    ),
                            ),
                    )
                })),
        )
}

/// Tabular archive contents viewer showing permissions, uncompressed size, and entry path.
pub fn ui_archive_viewer(
    meta: &ArchivePreviewMeta,
    col_mode: impl IntoReactive<SharedString>,
    col_size: impl IntoReactive<SharedString>,
    col_path: impl IntoReactive<SharedString>,
) -> impl IntoElement {
    let entries: Vec<ArchiveEntryPreview> = meta.entries.clone();
    let col_mode = col_mode.into_reactive();
    let col_size = col_size.into_reactive();
    let col_path = col_path.into_reactive();
    let sort = signal(None::<DataTableSort>);
    let selected = signal(None::<DataTableSelection>);

    let sorted_entries = computed(move || {
        let mut list = entries.clone();
        if let Some(active) = sort.get() {
            match active.key.as_str() {
                "mode" => {
                    list.sort_by(|a, b| a.mode.cmp(&b.mode).then_with(|| a.path.cmp(&b.path)))
                }
                "size" => {
                    list.sort_by(|a, b| a.size.cmp(&b.size).then_with(|| a.path.cmp(&b.path)))
                }
                "path" => list.sort_by(|a, b| a.path.cmp(&b.path)),
                _ => {}
            }
            if active.direction == DataTableSortDirection::Descending {
                list.reverse();
            }
        }
        list
    });

    let table_rows = computed(move || {
        sorted_entries.with(|list| {
            DataTableRows::new(list.len())
                .texts("mode", list.iter().map(|entry| entry.mode.as_str()))
                .texts("size", list.iter().map(|entry| format_bytes(entry.size)))
                .texts("path", list.iter().map(|entry| entry.path.as_str()))
        })
    });

    let mut table = ui_data_table("Archive entries")
        .flex_1()
        .min_h(px(0.0))
        .w_full()
        .font_family(font_mono_family())
        .columns(move || {
            let mut mode_col = ui_data_column("mode", col_mode.get());
            mode_col.width = Some(px(96.0));
            mode_col.min_width = Some(px(72.0));
            mode_col.sortable = true;

            let mut size_col = ui_data_column("size", col_size.get());
            size_col.width = Some(px(88.0));
            size_col.min_width = Some(px(68.0));
            size_col.align = DataTableAlign::End;
            size_col.sortable = true;

            let mut path_col = ui_data_column("path", col_path.get());
            path_col.min_width = Some(px(140.0));
            path_col.grow = Some(1.0);
            path_col.sortable = true;

            vec![mode_col, size_col, path_col]
        })
        .data(move || table_rows.get())
        .sort(move || sort.get())
        .selection(move || selected.get())
        .on_sort_change(move |next: &Option<DataTableSort>| sort.set(next.clone()))
        .on_column_press(move |press: &DataTableColumnPress| {
            let key = match press.column {
                0 => "mode",
                1 => "size",
                2 => "path",
                _ => return,
            };
            let next = sort.with_untracked(|cur| next_data_table_sort(cur.as_ref(), key));
            sort.set(next);
        })
        .on_selection_change(move |next: &Option<DataTableSelection>| selected.set(*next))
        .render_cell(move |cell: &DataTableCell| {
            let is_path = cell.key.as_str() == "path";
            let is_size = cell.key.as_str() == "size";
            text(cell.text.clone())
                .w_full()
                .text_xs()
                .font_family(font_mono_family())
                .number_of_lines(1)
                .when(is_size, |t| t.tabular_nums().text_right())
                .text_color(move || {
                    if is_path {
                        theme().foreground
                    } else {
                        theme().muted_foreground
                    }
                })
        });
    if is_terminal() {
        table = table.row_header(false);
    }
    table
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use nsh_core::clipboard::{ClipboardBackend, MemoryClipboard};
    use nsh_engine::{EngineConfig, Environment, Idiom, Os, Points, Size};
    use nsh_testing::{Headless, windowed_root};

    use super::*;
    use crate::ui::app_tokens;

    #[component]
    fn ArchiveTableHarness() -> impl IntoElement {
        let meta = ArchivePreviewMeta {
            format: "TAR".to_owned(),
            total_entries: 1,
            total_uncompressed_size: 512,
            truncated_entries: false,
            entries: vec![ArchiveEntryPreview {
                path: "etc/hosts".to_owned(),
                size: 512,
                compressed_size: None,
                mode: "-rw-r--r--".to_owned(),
                is_dir: false,
            }],
        };
        view()
            .w_full()
            .h_full()
            .flex_col()
            .child(ui_archive_viewer(&meta, "Mode", "Size", "Path"))
    }

    #[component]
    fn ArchiveSortHarness() -> impl IntoElement {
        let meta = ArchivePreviewMeta {
            format: "TAR".to_owned(),
            total_entries: 2,
            total_uncompressed_size: 2560,
            truncated_entries: false,
            entries: vec![
                ArchiveEntryPreview {
                    path: "bin/big".to_owned(),
                    size: 2048,
                    compressed_size: None,
                    mode: "-rwxr-xr-x".to_owned(),
                    is_dir: false,
                },
                ArchiveEntryPreview {
                    path: "etc/small".to_owned(),
                    size: 512,
                    compressed_size: None,
                    mode: "-rw-r--r--".to_owned(),
                    is_dir: false,
                },
            ],
        };
        view()
            .w_full()
            .h_full()
            .flex_col()
            .child(ui_archive_viewer(&meta, "Mode", "Size", "Path"))
    }

    #[test]
    fn archive_viewer_exposes_grid_column_header_and_cell_roles() {
        let config = EngineConfig {
            environment: Environment {
                os: Os::MacOs,
                idiom: Idiom::Desktop,
                ..Default::default()
            },
            viewport: Size::new(Points(720.0), Points(480.0)),
            ..EngineConfig::new(windowed_root::<ArchiveTableHarness>().tokens(app_tokens()))
        };
        let mut app = Headless::start(config).expect("start archive table harness");
        app.wait_for_within("etc/hosts", Duration::from_secs(2))
            .expect("archive entry visible");
        assert_eq!(app.screen().count("role:grid"), Ok(1));
        assert_eq!(app.screen().count("role:columnheader"), Ok(3));
        assert_eq!(app.screen().count("role:row"), Ok(2));
        assert_eq!(app.screen().count("role:cell"), Ok(3));
    }

    #[test]
    fn archive_viewer_sorts_by_raw_size_and_renders_in_terminal_idiom() {
        let config = EngineConfig {
            environment: Environment {
                os: Os::MacOs,
                idiom: Idiom::Desktop,
                ..Default::default()
            },
            viewport: Size::new(Points(720.0), Points(480.0)),
            ..EngineConfig::new(windowed_root::<ArchiveSortHarness>().tokens(app_tokens()))
        };
        let mut app = Headless::start(config).expect("start archive sort harness");
        app.wait_for_within("bin/big", Duration::from_secs(2))
            .expect("archive entries mounted");

        // Click Size header to sort ascending by raw byte size (512 B < 2.0 KiB).
        app.press("Size").expect("sort archive by Size ascending");
        app.wait_until("512 B row sorted above 2.0 KiB", Duration::from_secs(2), |s| {
            matches!(
                (s.layout("text:etc/small"), s.layout("text:bin/big")),
                (Ok(Some(small)), Ok(Some(big))) if small.bounds.origin.y.0 < big.bounds.origin.y.0
            )
        })
        .expect("numeric Size sort ordered etc/small before bin/big");

        let term_cfg = EngineConfig {
            environment: Environment {
                os: Os::MacOs,
                idiom: Idiom::Terminal,
                ..Default::default()
            },
            viewport: Size::new(Points(800.0), Points(480.0)),
            ..EngineConfig::new(windowed_root::<ArchiveSortHarness>().tokens(app_tokens()))
        };
        let mut term = Headless::start(term_cfg).expect("start terminal archive harness");
        term.wait_for_within("bin/big", Duration::from_secs(2))
            .expect("terminal archive row visible");
        assert_eq!(term.screen().count("role:grid"), Ok(1));
    }

    #[component]
    fn MarkdownViewerHarness() -> impl IntoElement {
        let md = SharedString::from(
            "# Service Docs\n\nSee [homepage](https://example.com) and `diving`.\n\n![Architecture](https://example.com/diagram.png)\n\n```sh\necho hello-md\n```\n\n| Key | Value |\n|---|---|\n| port | 8080 |",
        );
        view()
            .w_full()
            .h_full()
            .flex_col()
            .child(ui_markdown_viewer(Some(md), "Markdown preview"))
    }

    #[test]
    fn safe_http_link_filter_blocks_unsafe_schemes() {
        assert!(is_safe_external_http_url("https://example.com/docs"));
        assert!(is_safe_external_http_url("  http://localhost:8080  "));
        assert!(!is_safe_external_http_url("file:///etc/passwd"));
        assert!(!is_safe_external_http_url("javascript:alert(1)"));
        assert!(!is_safe_external_http_url("data:text/html,hi"));
        assert!(!is_safe_external_http_url("#section"));
        assert!(!is_safe_external_http_url("./README.md"));
    }

    #[test]
    fn markdown_viewer_renders_blocks_offline_images_and_code_copy_on_desktop() {
        let clipboard = Arc::new(MemoryClipboard::new(None));
        let config = EngineConfig {
            environment: Environment {
                os: Os::MacOs,
                idiom: Idiom::Desktop,
                ..Default::default()
            },
            viewport: Size::new(Points(720.0), Points(640.0)),
            clipboard: Some(clipboard.clone()),
            ..EngineConfig::new(windowed_root::<MarkdownViewerHarness>().tokens(app_tokens()))
        };
        let mut app = Headless::start(config).expect("start markdown viewer harness");
        app.wait_for_within("Service Docs", Duration::from_secs(3))
            .expect("rendered Markdown heading");
        assert!(app.shows("[Architecture]"));
        assert!(app.shows("echo hello-md"));
        assert!(app.shows("8080"));

        app.press("label:Copy")
            .expect("press code block copy action");
        assert_eq!(clipboard.text().as_deref(), Some("echo hello-md"));
    }

    #[test]
    fn markdown_viewer_renders_in_terminal_idiom() {
        let config = EngineConfig {
            environment: Environment {
                os: Os::MacOs,
                idiom: Idiom::Terminal,
                ..Default::default()
            },
            viewport: Size::new(Points(800.0), Points(480.0)),
            ..EngineConfig::new(windowed_root::<MarkdownViewerHarness>().tokens(app_tokens()))
        };
        let mut app = Headless::start(config).expect("start terminal markdown viewer harness");
        app.wait_for_within("Service Docs", Duration::from_secs(3))
            .expect("terminal rendered Markdown heading");
        assert!(app.shows("[Architecture]"));
        assert!(app.shows("echo hello-md"));
    }
}
