//! Read-only code, diff, image, archive, and structured binary viewers.

use std::time::Duration;

use nsh_base::text_view::Image as MarkdownImage;
use nsh_base::{
    DiffLayout, TextViewCodeAction, TextViewImageContext, TextViewLinkPressEvent, TextViewLinks,
    TextViewPart, TextViewParts, diff_view, editor, text_view, theme,
};
use nsh_core::element::{ImageSrc, InContext};
use nsh_core::prelude::*;

use crate::domain::{ArchivePreviewMeta, StructuredPreviewMeta, format_bytes};
use crate::ui::button::{ButtonVariant, UiSize, ui_button};
use crate::ui::data::{
    ui_table, ui_table_body, ui_table_cell, ui_table_head, ui_table_header, ui_table_row,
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
    let entries = meta.entries.clone();
    let entry_count = entries.len();
    ui_table("Archive entries")
        .flex_1()
        .min_h(px(0.0))
        .rounded(radius_control)
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().card)
        .overflow_hidden()
        .child(
            ui_table_header().child(
                ui_table_row()
                    .gap_3()
                    .px_3()
                    .py_1p5()
                    .bg(move || theme().muted)
                    .border_b_1()
                    .border_color(move || theme().border)
                    .child(
                        ui_table_head().w(px(92.0)).flex_shrink_0().child(
                            text(col_mode)
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().muted_foreground),
                        ),
                    )
                    .child(
                        ui_table_head().w(px(76.0)).flex_shrink_0().child(
                            text(col_size)
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().muted_foreground),
                        ),
                    )
                    .child(
                        ui_table_head().flex_1().min_w(px(0.0)).child(
                            text(col_path)
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().muted_foreground),
                        ),
                    ),
            ),
        )
        .child(
            scroll()
                .flex_1()
                .min_h(px(0.0))
                .child(
                    ui_table_body().children(entries.into_iter().enumerate().map(
                        move |(idx, entry)| {
                            let size_text = format_bytes(entry.size);
                            ui_table_row()
                                .items_start()
                                .gap_3()
                                .px_3()
                                .py_1()
                                .when(idx + 1 < entry_count, |row| {
                                    row.border_b_1().border_color(move || theme().border)
                                })
                                .child(
                                    ui_table_cell().w(px(92.0)).flex_shrink_0().child(
                                        text(entry.mode)
                                            .text_xs()
                                            .font_family(font_mono_family())
                                            .text_color(move || theme().muted_foreground),
                                    ),
                                )
                                .child(
                                    ui_table_cell().w(px(76.0)).flex_shrink_0().child(
                                        text(size_text)
                                            .text_xs()
                                            .font_family(font_mono_family())
                                            .text_color(move || theme().muted_foreground),
                                    ),
                                )
                                .child(
                                    ui_table_cell().flex_1().min_w(px(0.0)).child(
                                        text(entry.path)
                                            .text_xs()
                                            .font_family(font_mono_family())
                                            .text_color(move || theme().foreground),
                                    ),
                                )
                        },
                    )),
                ),
        )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use nsh_core::clipboard::{ClipboardBackend, MemoryClipboard};
    use nsh_engine::{EngineConfig, Environment, Idiom, Os, Points, Size};
    use nsh_testing::{Headless, windowed_root};

    use super::*;
    use crate::domain::ArchiveEntryPreview;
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

    #[test]
    fn archive_viewer_exposes_table_column_header_and_cell_roles() {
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
        assert_eq!(app.screen().count("role:table"), Ok(1));
        assert_eq!(app.screen().count("role:columnheader"), Ok(3));
        assert_eq!(app.screen().count("role:cell"), Ok(3));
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
