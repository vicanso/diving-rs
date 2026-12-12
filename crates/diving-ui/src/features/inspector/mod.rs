//! Main Image Inspector workspace: single-line metric ribbon, LayerTimeline, detail canvas, and status bar.

pub mod dockerfile;
pub mod file_tree;
pub mod findings;
pub mod layer_timeline;
pub mod treemap;

use std::sync::Arc;

use diving_model::{DockerAnalyzeResult, DockerAnalyzeSummary};
use nsh_core::prelude::*;

use crate::domain::{
    AppState, InspectorTab, MobileInspectorPane, RegistryRetryTarget, format_bytes,
    format_runtime_compat, image_source_kind,
};
use crate::features::title_bar::inspector_tabs_control;
use crate::features::{active_failed_analyze_image, registry_auth_fix_button};
use crate::i18n::{UiLang, format_user_error, localize_risk_tag, t, tf};
use crate::ui::{
    BadgeTone, BannerTone, ButtonVariant, IconName, SegmentOption, UiSize,
    apply_scroll_edge_fade_horizontal_end, danger, font_mono_family, is_terminal, success,
    surface_subtle, text_tertiary, theme, typo_micro_label, typo_mono_data, ui_badge, ui_banner,
    ui_button, ui_empty_state, ui_icon, ui_popover_controlled, ui_resizable_split, ui_segmented,
    ui_separator, warning,
};

/// Renders the full Inspector view once an analysis result is present.
pub fn inspector_workspace(state: AppState) -> impl IntoElement {
    let lang = state.lang;
    let error_state = state.clone();

    view()
        .flex_1()
        .min_h(px(0.0))
        .flex_col()
        .child(when(
            move || error_state.analyze_error.get().is_some(),
            move || {
                let auth_s = error_state.clone();
                let retry_s = error_state.clone();
                let dismiss = error_state.clone();
                let err_sig = error_state.analyze_error;
                let failed_sig = error_state.failed_analyze_image;
                let current_sig = error_state.current_image;
                let input_sig = error_state.image_input;
                view().px_4().pt_2().child(ui_banner(
                    BannerTone::Danger,
                    move || {
                        let raw = err_sig.get().unwrap_or_default();
                        SharedString::from(format_user_error(lang.get(), &raw))
                    },
                    Some(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_1p5()
                            .child(registry_auth_fix_button(
                                auth_s,
                                RegistryRetryTarget::Analyze,
                                move || {
                                    active_failed_analyze_image(
                                        failed_sig.get(),
                                        current_sig.get(),
                                        input_sig.get(),
                                    )
                                },
                                move || err_sig.get().unwrap_or_default(),
                            ))
                            .child(ui_button(
                                move || SharedString::from(t(lang.get(), "landing.retry")),
                                ButtonVariant::Outline,
                                UiSize::Xs,
                                Some(IconName::Refresh),
                                false,
                                false,
                                move || retry_s.reanalyze_current_image(),
                            ))
                            .child(ui_button(
                                move || SharedString::from(t(lang.get(), "common.close")),
                                ButtonVariant::Ghost,
                                UiSize::Xs,
                                Some(IconName::Close),
                                false,
                                false,
                                move || dismiss.dismiss_analyze_error(),
                            ))
                            .into_element(),
                    ),
                ))
            },
        ))
        .child(dynamic(move || {
            let nav_state = state.clone();
            let Some(res) = state.result.get() else {
                return view()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .child(ui_empty_state(
                        IconName::Layers,
                        move || SharedString::from(t(lang.get(), "inspector.empty_title")),
                        move || SharedString::from(t(lang.get(), "inspector.empty_desc")),
                        Some(
                            ui_button(
                                move || SharedString::from(t(lang.get(), "nav.back_home")),
                                ButtonVariant::Primary,
                                UiSize::Md,
                                None,
                                false,
                                false,
                                move || nav_state.navigate_home(),
                            )
                            .into_element(),
                        ),
                    ))
                    .into_element();
            };
            let Some(summary) = state.summary.get() else {
                return view().into_element();
            };
            let summary = summary.0;

            let retry_state = state.clone();
            let terminal = is_terminal();
            let left_max = if terminal { px(320.0) } else { px(480.0) };
            let left_min = if terminal { px(184.0) } else { px(260.0) };
            let left_initial = if terminal {
                px((window().width.0 * 0.36).clamp(left_min.0, left_max.0))
            } else {
                px(state
                    .sidebar_width
                    .get_untracked()
                    .0
                    .clamp(left_min.0, left_max.0))
            };
            let layer_count = res.layers.len();
            let narrow_mobile = computed(move || {
                window().width < if is_terminal() { px(560.0) } else { px(768.0) }
            });
            let mobile_pane = state.mobile_inspector_pane;
            let pane_state = state.clone();
            let pane_res = res.clone();
            let pane_summary = summary.clone();

            view()
                .flex_1()
                .min_h(px(0.0))
                .flex_col()
                .when_some(res.stale_as_of.clone(), |col, stale_time| {
                    let s = retry_state.clone();
                    col.child(
                        view().px_4().pt_2().child(ui_banner(
                            BannerTone::Warning,
                            move || {
                                SharedString::from(tf(lang.get(), "stale.banner", &[&stale_time]))
                            },
                            Some(
                                ui_button(
                                    move || SharedString::from(t(lang.get(), "landing.retry")),
                                    ButtonVariant::Outline,
                                    UiSize::Xs,
                                    Some(IconName::Refresh),
                                    false,
                                    false,
                                    move || s.retry_stale_image(),
                                )
                                .into_element(),
                            ),
                        )),
                    )
                })
                .child(metric_ribbon(&state, &res, &summary, lang))
                .child(dynamic(move || {
                    if narrow_mobile.get() {
                        let tab_state = pane_state.clone();
                        let content_state = pane_state.clone();
                        let content_res = pane_res.clone();
                        let content_summary = pane_summary.clone();
                        view()
                            .flex_1()
                            .min_h(px(0.0))
                            .flex_col()
                            .child(
                                view()
                                    .w_full()
                                    .px_3()
                                    .py_1p5()
                                    .bg(move || theme().background)
                                    .border_b_1()
                                    .border_color(move || theme().border)
                                    .child(
                                        scroll()
                                            .horizontal()
                                            .w_full()
                                            .child(inspector_tabs_control(tab_state, false)),
                                    ),
                            )
                            .child(
                                view()
                                    .w_full()
                                    .px_3()
                                    .py_1p5()
                                    .bg(move || theme().background)
                                    .border_b_1()
                                    .border_color(move || theme().border)
                                    .child(ui_segmented(
                                        vec![
                                            SegmentOption::new(
                                                MobileInspectorPane::Layers,
                                                move || {
                                                    SharedString::from(format!(
                                                        "{} ({layer_count})",
                                                        t(lang.get(), "mobile.view_layers")
                                                    ))
                                                },
                                            ),
                                            SegmentOption::new(
                                                MobileInspectorPane::Workspace,
                                                move || {
                                                    SharedString::from(t(
                                                        lang.get(),
                                                        "mobile.view_workspace",
                                                    ))
                                                },
                                            ),
                                        ],
                                        mobile_pane,
                                        UiSize::Sm,
                                        "Mobile view switcher",
                                        move |next| mobile_pane.set(next),
                                    )),
                            )
                            .child(view().flex_1().min_h(px(0.0)).flex_col().child(dynamic(
                                move || {
                                    match mobile_pane.get() {
                                        MobileInspectorPane::Layers => {
                                            layer_timeline::layer_timeline_panel(
                                                content_state.clone(),
                                                content_res.clone(),
                                            )
                                            .into_element()
                                        }
                                        MobileInspectorPane::Workspace => right_workspace(
                                            content_state.clone(),
                                            content_res.clone(),
                                            content_summary.clone(),
                                        )
                                        .into_element(),
                                    }
                                },
                            )))
                            .into_element()
                    } else {
                        let desktop_state = pane_state.clone();
                        let desktop_split = pane_state.clone();
                        let desktop_resize = pane_state.clone();
                        let desktop_res = pane_res.clone();
                        let desktop_summary = pane_summary.clone();
                        view()
                            .flex_1()
                            .min_h(px(0.0))
                            .flex_col()
                            .child(view().flex_1().min_h(px(0.0)).child(ui_resizable_split(
                                left_initial,
                                left_min,
                                left_max,
                                layer_timeline::layer_timeline_panel(
                                    desktop_split.clone(),
                                    desktop_res.clone(),
                                ),
                                right_workspace(desktop_split, desktop_res, desktop_summary),
                                move |sizes: &Vec<Points>| {
                                    if let Some(first) = sizes.first().copied() {
                                        desktop_resize.set_sidebar_width(first);
                                    }
                                },
                            )))
                            .child(bottom_status_bar(desktop_state))
                            .into_element()
                    }
                }))
                .into_element()
        }))
}

fn compact_base_os(raw: &str) -> String {
    let stripped = raw.split(" (").next().unwrap_or(raw).trim();
    if let Some(rest) = stripped.strip_prefix("Red Hat Enterprise Linux ") {
        format!("RHEL {rest}")
    } else if let Some(rest) = stripped.strip_prefix("Debian GNU/Linux ") {
        format!("Debian {rest}")
    } else if let Some(rest) = stripped.strip_prefix("Alpine Linux ") {
        format!("Alpine {rest}")
    } else {
        stripped.to_owned()
    }
}

fn runtime_issue_short_key(issue: &str) -> Option<(&'static str, BadgeTone)> {
    match issue.trim() {
        "" => None,
        "glibc-too-old" => Some(("kpi.libc_too_old", BadgeTone::Danger)),
        "glibc-on-musl" => Some(("kpi.libc_glibc_on_musl", BadgeTone::Danger)),
        "musl-on-glibc" => Some(("kpi.libc_musl_on_glibc", BadgeTone::Warning)),
        _ => Some(("kpi.libc", BadgeTone::Warning)),
    }
}

fn metric_divider() -> impl IntoElement {
    view()
        .w(px(1.0))
        .h(px(12.0))
        .flex_shrink_0()
        .bg(move || theme().border)
        .accessibility_elements_hidden(true)
}

fn metric_ribbon(
    state: &AppState,
    res: &Arc<DockerAnalyzeResult>,
    summary: &Arc<DockerAnalyzeSummary>,
    lang: Signal<UiLang>,
) -> impl IntoElement {
    let score = summary.score;
    let score_icon = if score >= 90 {
        IconName::Check
    } else {
        IconName::Alert
    };
    let score_color = move || {
        if score >= 95 {
            success()
        } else if score >= 85 {
            warning()
        } else {
            danger()
        }
    };
    let wasted_size = summary.wasted_size;
    let wasted_pct = format!("{:.1}%", summary.wasted_percent * 100.0);
    let has_waste = wasted_size > 0;
    let platform = format!("{}/{}", res.os, res.arch);
    let base_os = res.base_os.clone();
    let compact_os = compact_base_os(&base_os);
    let has_base_os = !base_os.is_empty();
    let show_compact_os = computed(move || window().width >= px(1080.0));
    let user = res.user.clone();
    let runtime_compat = res.runtime_compat.clone();
    let runtime_issue = runtime_issue_short_key(&runtime_compat.issue);
    let runtime_tone = format_runtime_compat(&runtime_compat, UiLang::En).map(|(_, tone)| tone);
    let all_tags: Vec<String> = res.tags.clone();
    let tag_count = all_tags.len();
    let has_tags = tag_count > 0;
    let details_open = signal(false);
    let jump_state = state.clone();

    let popover_btn = ui_button(
        move || {
            SharedString::from(if has_tags {
                tf(lang.get(), "kpi.details_count", &[&tag_count.to_string()])
            } else {
                t(lang.get(), "kpi.details").to_owned()
            })
        },
        if has_tags {
            ButtonVariant::Outline
        } else {
            ButtonVariant::Ghost
        },
        UiSize::Xs,
        Some(if has_tags {
            IconName::Shield
        } else {
            IconName::Layers
        }),
        false,
        false,
        || {},
    );

    let terminal = is_terminal();
    view()
        .w_full()
        .h(if terminal { px(16.0) } else { px(36.0) })
        .flex_row()
        .items_center()
        .justify_between()
        .gap(if terminal { px(8.0) } else { px(12.0) })
        .px(if terminal { px(8.0) } else { px(16.0) })
        .bg(move || {
            if terminal {
                theme().background
            } else {
                surface_subtle()
            }
        })
        .border_b_1()
        .border_color(move || theme().border)
        .child(
            apply_scroll_edge_fade_horizontal_end(scroll().horizontal())
                .flex_1()
                .min_w(px(0.0))
                .h_full()
                .child(
                    view()
                        .h_full()
                        .flex_row()
                        .items_center()
                        .gap_3()
                        .child(metric_pair(
                            move || SharedString::from(t(lang.get(), "kpi.efficiency")),
                            view()
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .child(ui_icon(score_icon, px(13.0), score_color))
                                .child(
                                    text(format!("{score}%"))
                                        .text_xs()
                                        .font_family(font_mono_family())
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .tabular_nums()
                                        .text_color(score_color),
                                ),
                        ))
                        .child(metric_divider())
                        .child(metric_mono_pair(
                            move || SharedString::from(t(lang.get(), "kpi.image_size")),
                            format_bytes(res.total_size),
                        ))
                        .child(metric_divider())
                        .child(metric_mono_pair(
                            move || SharedString::from(t(lang.get(), "kpi.compressed")),
                            format_bytes(res.size),
                        ))
                        .child(metric_divider())
                        .child(metric_pair(
                            move || SharedString::from(t(lang.get(), "kpi.wasted")),
                            text(if has_waste {
                                format!("{} ({wasted_pct})", format_bytes(wasted_size))
                            } else {
                                "0 B".to_owned()
                            })
                            .text_xs()
                            .font_family(font_mono_family())
                            .font_weight(FontWeight::MEDIUM)
                            .tabular_nums()
                            .text_color(move || {
                                if has_waste {
                                    warning()
                                } else {
                                    theme().foreground
                                }
                            }),
                        ))
                        .child(when(
                            move || has_base_os && show_compact_os.get(),
                            move || {
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap_3()
                                    .flex_shrink_0()
                                    .child(metric_divider())
                                    .child(metric_mono_pair(
                                        move || SharedString::from(t(lang.get(), "kpi.base_os")),
                                        compact_os.clone(),
                                    ))
                            },
                        )),
                ),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .flex_shrink_0()
                .when_some(runtime_issue, |row, (issue_key, issue_tone)| {
                    row.child(ui_badge(
                        move || SharedString::from(t(lang.get(), issue_key)),
                        issue_tone,
                    ))
                })
                .child(ui_popover_controlled(
                    details_open,
                    Align::End,
                    popover_btn,
                    move || {
                        let platform_val = platform.clone();
                        let base_os_val = base_os.clone();
                        let user_val = user.clone();
                        let rc = runtime_compat.clone();
                        let tags = all_tags.clone();
                        let findings_state = jump_state.clone();

                        view()
                            .w(px(340.0))
                            .p_3()
                            .flex_col()
                            .gap_2()
                            .child(detail_meta_row(
                                move || SharedString::from(t(lang.get(), "kpi.platform")),
                                text(platform_val)
                                    .text_xs()
                                    .font_family(font_mono_family())
                                    .text_color(move || theme().popover_foreground),
                            ))
                            .when(!base_os_val.is_empty(), |col| {
                                col.child(detail_meta_row(
                                    move || SharedString::from(t(lang.get(), "kpi.base_os")),
                                    text(base_os_val)
                                        .text_xs()
                                        .font_family(font_mono_family())
                                        .text_color(move || theme().popover_foreground),
                                ))
                            })
                            .when(!user_val.is_empty(), |col| {
                                col.child(detail_meta_row(
                                    move || SharedString::from(t(lang.get(), "kpi.user")),
                                    text(user_val)
                                        .text_xs()
                                        .font_family(font_mono_family())
                                        .text_color(move || theme().popover_foreground),
                                ))
                            })
                            .when_some(runtime_tone, |col, tone| {
                                col.child(detail_meta_row(
                                    move || SharedString::from(t(lang.get(), "kpi.libc")),
                                    ui_badge(
                                        move || {
                                            SharedString::from(
                                                format_runtime_compat(&rc, lang.get())
                                                    .map(|(label, _)| label)
                                                    .unwrap_or_default(),
                                            )
                                        },
                                        tone,
                                    ),
                                ))
                            })
                            .when(!tags.is_empty(), |col| {
                                col.child(ui_separator())
                                    .child(
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .justify_between()
                                            .gap_2()
                                            .child(
                                                text(move || t(lang.get(), "kpi.risk_signals"))
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(move || theme().muted_foreground),
                                            )
                                            .child(ui_button(
                                                move || {
                                                    SharedString::from(t(
                                                        lang.get(),
                                                        "kpi.view_findings",
                                                    ))
                                                },
                                                ButtonVariant::Ghost,
                                                UiSize::Xs,
                                                None,
                                                false,
                                                false,
                                                move || {
                                                    let _ = details_open.try_set(false);
                                                    findings_state
                                                        .active_tab
                                                        .set(InspectorTab::Findings);
                                                },
                                            )),
                                    )
                                    .child(view().flex_row().flex_wrap().gap_1p5().children(
                                        tags.into_iter().map(move |tag| {
                                            ui_badge(
                                                move || {
                                                    SharedString::from(localize_risk_tag(
                                                        lang.get(),
                                                        &tag,
                                                    ))
                                                },
                                                BadgeTone::Neutral,
                                            )
                                        }),
                                    ))
                            })
                            .into_element()
                    },
                )),
        )
}

fn detail_meta_row(
    label: impl IntoReactive<SharedString>,
    value: impl IntoElement,
) -> impl IntoElement {
    view()
        .w_full()
        .flex_row()
        .items_start()
        .justify_between()
        .gap_3()
        .child(
            text(label)
                .flex_shrink_0()
                .text_xs()
                .text_color(move || theme().muted_foreground),
        )
        .child(view().flex_1().min_w(px(0.0)).items_end().child(value))
}

fn metric_pair(
    label: impl IntoReactive<SharedString>,
    value: impl IntoElement,
) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap_1p5()
        .flex_shrink_0()
        .child(
            typo_micro_label(text(label))
                .font_weight(FontWeight::NORMAL)
                .text_color(move || theme().muted_foreground),
        )
        .child(value)
}

fn metric_mono_pair(
    label: impl IntoReactive<SharedString>,
    value: impl IntoReactive<SharedString>,
) -> impl IntoElement {
    metric_pair(
        label,
        typo_mono_data(text(value))
            .font_weight(FontWeight::MEDIUM)
            .text_color(move || theme().foreground),
    )
}

fn right_workspace(
    state: AppState,
    res: Arc<DockerAnalyzeResult>,
    summary: Arc<DockerAnalyzeSummary>,
) -> impl IntoElement {
    let active_tab = state.active_tab;

    view()
        .flex_1()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .overflow_hidden()
        .flex_col()
        .bg(move || theme().background)
        .child(dynamic(move || match active_tab.get() {
            InspectorTab::FileTree => {
                file_tree::file_tree_tab(state.clone(), res.clone()).into_element()
            }
            InspectorTab::Treemap => {
                treemap::treemap_tab(state.clone(), res.clone()).into_element()
            }
            InspectorTab::Findings => {
                findings::findings_tab(state.clone(), res.clone(), summary.clone()).into_element()
            }
            InspectorTab::Dockerfile => {
                dockerfile::dockerfile_tab(state.clone(), res.clone()).into_element()
            }
        }))
}

fn bottom_status_bar(state: AppState) -> impl IntoElement {
    let lang = state.lang;
    let tab = state.active_tab;
    let source = state.current_image;
    let terminal = is_terminal();

    view()
        .min_h(if terminal { px(16.0) } else { px(24.0) })
        .w_full()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(if terminal { px(8.0) } else { px(12.0) })
        .px(if terminal { px(8.0) } else { px(14.0) })
        .py(if terminal { px(0.0) } else { px(2.0) })
        .bg(move || theme().background)
        .border_t_1()
        .border_color(move || theme().border)
        .child(
            text(move || {
                if is_terminal() {
                    t(lang.get(), "status.hints_tui")
                } else {
                    match tab.get() {
                        InspectorTab::FileTree => t(lang.get(), "status.hints_files"),
                        _ => t(lang.get(), "status.hints_general"),
                    }
                }
            })
            .flex_1()
            .min_w(px(0.0))
            .number_of_lines(1)
            .text_xs()
            .text_color(text_tertiary),
        )
        .child(view().flex_shrink_0().child(ui_badge(
            move || {
                let kind = image_source_kind(&source.get());
                SharedString::from(t(lang.get(), kind.i18n_key()))
            },
            BadgeTone::Neutral,
        )))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use diving_core::{Analyzer, ImageLayer, RuntimeCompat};
    use diving_model::{FileTreeItem, Op};
    use nsh_engine::{EngineConfig, Environment, Idiom, Os, Points, Size};
    use nsh_testing::{Headless, windowed_root};

    use super::*;
    use crate::domain::{DivingService, SharedRef};
    use crate::ui::app_tokens;

    #[component]
    fn InspectorCompactRibbonHarness() -> impl IntoElement {
        let analyzer = Analyzer::builder().build().expect("ephemeral analyzer");
        let state = AppState::new(DivingService::with_analyzer(analyzer));
        provide_context(state.clone());
        let res = Arc::new(DockerAnalyzeResult {
            os: "linux".to_owned(),
            arch: "amd64".to_owned(),
            base_os: "debian:12".to_owned(),
            user: "root".to_owned(),
            size: 12_000_000,
            total_size: 24_000_000,
            tags: vec![
                "[Potential Secrets]".to_owned(),
                "[Runs as Root]".to_owned(),
                "[High Layer Count: 42]".to_owned(),
            ],
            runtime_compat: RuntimeCompat {
                entrypoint: "/app/server".to_owned(),
                libc: "glibc".to_owned(),
                required_glibc: "2.38".to_owned(),
                os_glibc: "2.36".to_owned(),
                issue: "glibc-too-old".to_owned(),
                needed_libs: Vec::new(),
            },
            layers: vec![ImageLayer {
                digest: "sha256:one".to_owned(),
                cmd: "COPY . /app".to_owned(),
                size: 12_000_000,
                unpack_size: 24_000_000,
                ..Default::default()
            }],
            ..Default::default()
        });
        let summary = SharedRef::new(res.summary());
        state.result.set(Some(res));
        state.summary.set(Some(summary));
        state.current_image.set("demo:v1".to_owned());
        state.show_status_notice("Global notice only".to_owned());

        let lang_state = state.clone();
        view()
            .flex_1()
            .flex_col()
            .bg(move || theme().background)
            .child(ui_button(
                "Switch ZH",
                ButtonVariant::Ghost,
                UiSize::Sm,
                None,
                false,
                false,
                move || lang_state.lang.set(UiLang::Zh),
            ))
            .child(inspector_workspace(state))
    }

    #[test]
    fn metric_ribbon_localizes_tags_omits_duplicate_notice_and_hides_wrapped_dividers() {
        let config = EngineConfig {
            environment: Environment {
                os: Os::MacOs,
                idiom: Idiom::Desktop,
                ..Default::default()
            },
            viewport: Size::new(Points(960.0), Points(640.0)),
            ..EngineConfig::new(
                windowed_root::<InspectorCompactRibbonHarness>().tokens(app_tokens()),
            )
        };
        let mut app = Headless::start(config).expect("start inspector ribbon harness");
        app.wait_for_within("Details · 3", Duration::from_secs(2))
            .expect("Details trigger rendered");

        // Status notice must not be duplicated in inspector bottom_status_bar, and risk tags live in Details popover.
        assert!(!app.shows("Global notice only"));
        assert!(!app.shows("Potential Secrets"));
        // Runtime compat alert surfaces inline when issue is present.
        assert!(app.shows("host glibc too old"));

        // All visible 1x12 dividers stay on a single horizontal strip.
        let nodes = app.screen().layout_nodes();
        let dividers: Vec<_> = nodes
            .iter()
            .filter(|n| {
                (n.bounds.size.width.0 - 1.0).abs() < 0.2
                    && (n.bounds.size.height.0 - 12.0).abs() < 0.2
            })
            .collect();
        assert!(!dividers.is_empty(), "expected metric dividers");
        let first_y = dividers[0].bounds.origin.y.0;
        for div in dividers {
            assert!(
                (div.bounds.origin.y.0 - first_y).abs() < 2.0,
                "metric dividers must stay on a single row"
            );
        }

        // Clicking Details · 3 reveals platform, base OS, user, libc compat, and risk tags.
        app.press("Details · 3").expect("open details popover");
        app.wait_for_within("Potential Secrets", Duration::from_secs(2))
            .expect("risk tags rendered inside Details popover");
        assert!(app.shows("linux/amd64"));
        assert!(app.shows("debian:12"));
        assert!(app.shows("root"));
        assert!(app.shows("Runtime libc"));

        // Switch to ZH and reopen Details popover to verify localization.
        app.press("Switch ZH").expect("switch to ZH");
        app.wait_for_within("镜像详情 · 3", Duration::from_secs(2))
            .expect("ZH details button localized");
        assert!(app.shows("宿主 glibc 过低"));
        app.press("镜像详情 · 3")
            .expect("reopen ZH details popover");
        app.wait_for_within("疑似存在密钥", Duration::from_secs(2))
            .expect("ZH risk tag localized");
        assert!(app.shows("以 root 运行"));
        assert!(app.shows("镜像层数过多：42"));
    }

    #[component]
    fn InspectorErrorBannerHarness() -> impl IntoElement {
        let analyzer = Analyzer::builder().build().expect("ephemeral analyzer");
        let state = AppState::new(DivingService::with_analyzer(analyzer));
        state
            .analyze_error
            .set(Some("Tar fail: corrupt header".to_owned()));
        let zh_state = state.clone();
        view()
            .flex_1()
            .flex_col()
            .bg(move || theme().background)
            .child(ui_button(
                "Switch ZH",
                ButtonVariant::Ghost,
                UiSize::Sm,
                None,
                false,
                false,
                move || zh_state.set_lang(UiLang::Zh),
            ))
            .child(inspector_workspace(state))
    }

    #[test]
    fn inspector_error_banner_formats_and_updates_on_lang_toggle() {
        let config = EngineConfig {
            environment: Environment {
                os: Os::MacOs,
                idiom: Idiom::Desktop,
                ..Default::default()
            },
            viewport: Size::new(Points(960.0), Points(640.0)),
            ..EngineConfig::new(windowed_root::<InspectorErrorBannerHarness>().tokens(app_tokens()))
        };
        let mut app = Headless::start(config).expect("start inspector error banner harness");
        app.wait_for_within(
            "Unable to read local archive: corrupt header",
            Duration::from_secs(2),
        )
        .expect("EN formatted error banner shown in Inspector");
        assert!(!app.shows("Tar fail:"));

        app.press("Switch ZH").expect("toggle ZH");
        app.wait_for_within(
            "无法读取本地镜像归档：corrupt header",
            Duration::from_secs(2),
        )
        .expect("ZH formatted error banner updated live in Inspector");

        app.press("关闭").expect("dismiss error banner");
        app.wait_for_gone(
            "无法读取本地镜像归档：corrupt header",
            Duration::from_secs(2),
        )
        .expect("Inspector error banner dismissed");
    }

    #[component]
    fn InspectorMobileResponsiveHarness() -> impl IntoElement {
        let analyzer = Analyzer::builder().build().expect("ephemeral analyzer");
        let state = AppState::new(DivingService::with_analyzer(analyzer));
        provide_context(state.clone());

        let res = Arc::new(DockerAnalyzeResult {
            os: "linux".to_owned(),
            arch: "amd64".to_owned(),
            base_os: "alpine:3.20".to_owned(),
            size: 7_000_000,
            total_size: 10_000_000,
            layers: vec![
                ImageLayer {
                    digest: "sha256:layer0".to_owned(),
                    cmd: "FROM alpine:3.20".to_owned(),
                    size: 5_000_000,
                    unpack_size: 8_000_000,
                    ..Default::default()
                },
                ImageLayer {
                    digest: "sha256:layer1".to_owned(),
                    cmd: "COPY app /usr/local/bin/app".to_owned(),
                    size: 2_000_000,
                    unpack_size: 2_000_000,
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
                        name: "alpine-release".to_owned(),
                        size: 120,
                        op: Op::Added,
                        mode: "-rw-r--r--".to_owned(),
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
                vec![FileTreeItem {
                    name: "app".to_owned(),
                    size: 2_000_000,
                    op: Op::Added,
                    mode: "-rwxr-xr-x".to_owned(),
                    ..Default::default()
                }],
            ],
            ..Default::default()
        });
        let summary = SharedRef::new(res.summary());
        state.result.set(Some(res));
        state.summary.set(Some(summary));
        state.current_image.set("mobile-demo:v1".to_owned());
        state.selected_layer.set(1);

        view()
            .flex_1()
            .flex_col()
            .bg(move || theme().background)
            .child(inspector_workspace(state))
    }

    #[test]
    fn mobile_narrow_viewport_switches_layers_and_returns_to_workspace_on_layer_select() {
        let config = EngineConfig {
            environment: Environment::default(),
            viewport: Size::new(Points(390.0), Points(844.0)),
            ..EngineConfig::new(
                windowed_root::<InspectorMobileResponsiveHarness>().tokens(app_tokens()),
            )
        };
        let mut app = Headless::start(config).expect("start mobile inspector harness");

        app.wait_for_within("Modifications", Duration::from_secs(2))
            .expect("Workspace pane active initially below 768pt");
        assert!(app.shows("Layers (2)"));
        assert!(app.shows("Inspector"));
        assert!(app.shows("File Tree (1)"));
        assert!(app.shows("Treemap"));
        assert!(!app.shows("#N→1"));

        app.press("Layers (2)").expect("switch to Layers pane");
        app.wait_for_within("#N→1", Duration::from_secs(2))
            .expect("layer timeline rendered");
        assert!(app.shows("FROM alpine:3.20"));
        assert!(!app.shows("Modifications"));

        app.press("FROM alpine:3.20").expect("select layer 01 row");
        app.wait_for_within("Modifications", Duration::from_secs(2))
            .expect("clicking a layer returns to Inspector workspace");
        assert!(!app.shows("#N→1"));
        assert!(app.shows("FROM alpine:3.20"));
    }
}
