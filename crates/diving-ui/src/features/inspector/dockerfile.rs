//! Tab 4 (`Dockerfile`): reconstructed Dockerfile viewer with Copy, Wrap, Export, and image metadata.

use std::sync::Arc;
use std::time::Duration;

use diving_model::DockerAnalyzeResult;
use nsh_core::prelude::*;

use crate::domain::{AppState, format_dockerfile};
use crate::i18n::{UiLang, t};
use crate::ui::{
    BadgeTone, ButtonVariant, IconName, UiSize, font_mono_family, is_terminal, radius_inset, theme,
    ui_badge, ui_button, ui_code_viewer, ui_collapsible, ui_disclosure_button, ui_empty_state,
    ui_switch, ui_toolbar, ui_toolbar_group,
};

/// Renders the `Dockerfile` toolbar, image metadata (`ENV` / `LABEL`), and read-only viewer.
pub fn dockerfile_tab(state: AppState, res: Arc<DockerAnalyzeResult>) -> impl IntoElement {
    let lang = state.lang;
    let wrap = state.dockerfile_wrap;
    let raw = state.dockerfile_raw;
    let copied = signal(false);
    let copy_seq = signal(0_u64);
    let show_meta = signal(false);

    let empty_dockerfile = res.dockerfile.trim().is_empty();
    let raw_dockerfile = res.dockerfile.clone();
    let formatted_dockerfile = format_dockerfile(&raw_dockerfile);
    let raw_for_copy = raw_dockerfile.clone();
    let fmt_for_copy = formatted_dockerfile.clone();
    let raw_for_export = raw_dockerfile.clone();
    let fmt_for_export = formatted_dockerfile.clone();
    let active_content = computed(move || {
        let body = if raw.get() {
            raw_dockerfile.clone()
        } else {
            formatted_dockerfile.clone()
        };
        (!body.is_empty()).then(|| SharedString::from(body))
    });
    let user = res.user.clone();
    let envs = res.envs.clone();
    let labels = res.labels.clone();
    let meta_count = envs.len() + labels.len();
    let wrap_state = state.clone();
    let raw_state = state.clone();
    let export_state = state;

    view()
        .flex_1()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .child(
            ui_collapsible(
                move || show_meta.get() && meta_count > 0,
                true,
                move || metadata_panel(envs.clone(), labels.clone(), lang),
            )
            .child(
                ui_toolbar("Dockerfile actions")
                    .flex_wrap()
                    .justify_between()
                    .gap_2()
                    .px_4()
                    .py_2()
                    .bg(move || theme().background)
                    .border_b_1()
                    .border_color(move || theme().border)
                    .child(
                        ui_toolbar_group("Dockerfile view options")
                            .flex_wrap()
                            .gap_3()
                            .when(!user.is_empty(), |r| {
                                r.child(ui_badge(
                                    move || {
                                        SharedString::from(format!(
                                            "{}: {user}",
                                            t(lang.get(), "kpi.user")
                                        ))
                                    },
                                    BadgeTone::Neutral,
                                ))
                            })
                            .when(meta_count > 0, |r| {
                                r.child(ui_disclosure_button(
                                    move || {
                                        SharedString::from(format!(
                                            "{} ({meta_count})",
                                            t(lang.get(), "dockerfile.metadata")
                                        ))
                                    },
                                    show_meta,
                                    UiSize::Sm,
                                    move || show_meta.set(!show_meta.get_untracked()),
                                ))
                            })
                            .child(ui_switch(
                                move || SharedString::from(t(lang.get(), "dockerfile.wrap")),
                                wrap,
                                empty_dockerfile,
                                move |next| wrap_state.set_dockerfile_wrap(next),
                            ))
                            .child(ui_switch(
                                move || SharedString::from(t(lang.get(), "dockerfile.raw")),
                                raw,
                                empty_dockerfile,
                                move |next| raw_state.set_dockerfile_raw(next),
                            )),
                    )
                    .child(
                        ui_toolbar_group("Dockerfile export actions")
                            .gap_2()
                            .child(dynamic(move || {
                                let is_copied = copied.get();
                                let raw_payload = raw_for_copy.clone();
                                let fmt_payload = fmt_for_copy.clone();
                                ui_button(
                                    move || {
                                        SharedString::from(if copied.get() {
                                            t(lang.get(), "common.copied")
                                        } else {
                                            t(lang.get(), "common.copy")
                                        })
                                    },
                                    ButtonVariant::Outline,
                                    UiSize::Sm,
                                    Some(if is_copied {
                                        IconName::Check
                                    } else {
                                        IconName::Copy
                                    }),
                                    empty_dockerfile,
                                    false,
                                    move || {
                                        let payload = if raw.get_untracked() {
                                            &raw_payload
                                        } else {
                                            &fmt_payload
                                        };
                                        if payload.trim().is_empty() {
                                            return;
                                        }
                                        drop(set_clipboard_text(payload.clone()));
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
                            }))
                            .child(ui_button(
                                move || SharedString::from(t(lang.get(), "dockerfile.export")),
                                ButtonVariant::Outline,
                                UiSize::Sm,
                                Some(IconName::Download),
                                empty_dockerfile,
                                false,
                                move || {
                                    let payload = if raw.get_untracked() {
                                        raw_for_export.clone()
                                    } else {
                                        fmt_for_export.clone()
                                    };
                                    export_state.export_dockerfile(payload);
                                },
                            )),
                    ),
            ),
        )
        .child(if empty_dockerfile {
            view()
                .flex_1()
                .min_h(px(0.0))
                .items_center()
                .justify_center()
                .p_4()
                .child(ui_empty_state(
                    IconName::Dockerfile,
                    move || {
                        SharedString::from(match lang.get() {
                            UiLang::En => "No Dockerfile instructions available",
                            UiLang::Zh => "暂无可重建的 Dockerfile 指令",
                        })
                    },
                    move || {
                        SharedString::from(match lang.get() {
                            UiLang::En => "This image contains no recorded layer build commands.",
                            UiLang::Zh => "该镜像未记录可用于重建的镜像层构建指令。",
                        })
                    },
                    None,
                ))
                .into_element()
        } else {
            view()
                .flex_1()
                .min_h(px(0.0))
                .p(if is_terminal() { px(4.0) } else { px(16.0) })
                .child(ui_code_viewer(
                    active_content,
                    Some(SharedString::from("Dockerfile")),
                    wrap,
                    "Reconstructed Dockerfile viewer",
                ))
                .into_element()
        })
}

fn metadata_panel(
    envs: Vec<String>,
    labels: Vec<String>,
    lang: Signal<UiLang>,
) -> impl IntoElement {
    scroll()
        .max_h(move || (window().height * 0.28).clamp(px(100.0), px(220.0)))
        .w_full()
        .bg(move || theme().background)
        .border_b_1()
        .border_color(move || theme().border)
        .child(
            view()
                .w_full()
                .px_4()
                .py_3()
                .flex_col()
                .gap_3()
                .when(!envs.is_empty(), |col| {
                    let count = envs.len();
                    col.child(
                        view()
                            .flex_col()
                            .gap_1p5()
                            .child(
                                text(move || {
                                    format!("{} ({count})", t(lang.get(), "dockerfile.envs"))
                                })
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().muted_foreground),
                            )
                            .children(envs.into_iter().map(|entry| {
                                view()
                                    .px_2()
                                    .py_1()
                                    .rounded(radius_inset)
                                    .bg(move || theme().muted)
                                    .child(
                                        text(entry)
                                            .text_xs()
                                            .font_family(font_mono_family())
                                            .text_color(move || theme().foreground),
                                    )
                            })),
                    )
                })
                .when(!labels.is_empty(), |col| {
                    let count = labels.len();
                    col.child(
                        view()
                            .flex_col()
                            .gap_1p5()
                            .child(
                                text(move || {
                                    format!("{} ({count})", t(lang.get(), "dockerfile.labels"))
                                })
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().muted_foreground),
                            )
                            .children(labels.into_iter().map(|entry| {
                                view()
                                    .px_2()
                                    .py_1()
                                    .rounded(radius_inset)
                                    .bg(move || theme().muted)
                                    .child(
                                        text(entry)
                                            .text_xs()
                                            .font_family(font_mono_family())
                                            .text_color(move || theme().foreground),
                                    )
                            })),
                    )
                }),
        )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::{Duration, SystemTime};

    use diving_core::Analyzer;
    use nsh_core::clipboard::{ClipboardBackend, MemoryClipboard};
    use nsh_engine::{Clock, EngineConfig, Environment, Idiom, Os, Points, Size};
    use nsh_testing::{Headless, windowed_root};

    use super::*;
    use crate::domain::DivingService;
    use crate::ui::app_tokens;

    fn sample_res(dockerfile: &str) -> Arc<DockerAnalyzeResult> {
        Arc::new(DockerAnalyzeResult {
            dockerfile: dockerfile.to_owned(),
            envs: vec!["PATH=/usr/bin".to_owned()],
            labels: vec!["org.demo=1".to_owned()],
            ..Default::default()
        })
    }

    #[component]
    fn DockerfileHarness() -> impl IntoElement {
        let analyzer = Analyzer::builder().build().expect("ephemeral analyzer");
        let state = AppState::new(DivingService::with_analyzer(analyzer));
        provide_context(state.clone());
        let mounted = signal(true);
        let empty_mode = signal(false);
        let non_empty = sample_res("FROM alpine:3.20\nCMD [\"sh\"]\n");
        let empty = sample_res("");

        view()
            .flex_1()
            .flex_col()
            .bg(move || theme().background)
            .child(
                view()
                    .flex_row()
                    .gap_2()
                    .child(ui_button(
                        "Unmount tab",
                        ButtonVariant::Ghost,
                        UiSize::Sm,
                        None,
                        false,
                        false,
                        move || mounted.set(false),
                    ))
                    .child(ui_button(
                        "Switch empty",
                        ButtonVariant::Ghost,
                        UiSize::Sm,
                        None,
                        false,
                        false,
                        move || empty_mode.set(true),
                    )),
            )
            .child(when(mounted, move || {
                let s = state.clone();
                let ne = non_empty.clone();
                let em = empty.clone();
                dynamic(move || {
                    let res = if empty_mode.get() {
                        em.clone()
                    } else {
                        ne.clone()
                    };
                    dockerfile_tab(s.clone(), res).into_element()
                })
            }))
    }

    #[test]
    fn copy_timer_safe_after_tab_unmount_and_empty_dockerfile_shows_empty_state() {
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
            ..EngineConfig::new(windowed_root::<DockerfileHarness>().tokens(app_tokens()))
        };
        let mut app = Headless::start(config).expect("start dockerfile harness");
        app.wait_for_within("Image Metadata (2)", Duration::from_secs(2))
            .expect("metadata toggle rendered");
        app.press("Image Metadata (2)").expect("expand metadata");
        app.wait_for_within("PATH=/usr/bin", Duration::from_secs(2))
            .expect("env metadata revealed");

        app.press("Copy").expect("copy dockerfile");
        assert!(
            clipboard
                .text()
                .as_deref()
                .is_some_and(|s| s.contains("FROM alpine:3.20"))
        );
        app.wait_for_within("Copied", Duration::from_secs(1))
            .expect("Copied feedback shown");

        app.press("Unmount tab").expect("unmount dockerfile tab");
        app.wait_for_gone("Copied", Duration::from_secs(2))
            .expect("dockerfile tab unmounted");
        app.fast_forward(Duration::from_millis(1600))
            .expect("1.5s copy timer after tab unmount must not panic");

        // Verify empty Dockerfile renders empty state and disables Copy/Export.
        let config_empty = EngineConfig {
            environment: Environment {
                os: Os::MacOs,
                idiom: Idiom::Desktop,
                ..Default::default()
            },
            viewport: Size::new(Points(1280.0), Points(820.0)),
            ..EngineConfig::new(windowed_root::<DockerfileEmptyHarness>().tokens(app_tokens()))
        };
        let mut app_empty = Headless::start(config_empty).expect("start empty dockerfile harness");
        app_empty
            .wait_for_within(
                "No Dockerfile instructions available",
                Duration::from_secs(2),
            )
            .expect("empty dockerfile state shown");
        assert_eq!(app_empty.screen().enabled("Copy"), Ok(false));
        assert_eq!(app_empty.screen().enabled("Export…"), Ok(false));
    }

    #[test]
    fn metadata_disclosure_toggles_expanded_a11y_and_collapses() {
        let config = EngineConfig {
            environment: Environment {
                os: Os::MacOs,
                idiom: Idiom::Desktop,
                ..Default::default()
            },
            viewport: Size::new(Points(1280.0), Points(820.0)),
            clock: Clock::manual(SystemTime::UNIX_EPOCH),
            ..EngineConfig::new(windowed_root::<DockerfileHarness>().tokens(app_tokens()))
        };
        let mut app = Headless::start(config).expect("start metadata disclosure harness");
        app.wait_for_within("Image Metadata (2)", Duration::from_secs(2))
            .expect("metadata disclosure rendered");
        assert_eq!(
            app.screen()
                .accessibility_state("role:button[Image Metadata (2)]")
                .map(|s| s.expanded),
            Ok(Some(false))
        );

        app.press("Image Metadata (2)").expect("expand metadata");
        app.wait_for_within("PATH=/usr/bin", Duration::from_secs(2))
            .expect("metadata panel opened");
        assert_eq!(
            app.screen()
                .accessibility_state("role:button[Image Metadata (2)]")
                .map(|s| s.expanded),
            Ok(Some(true))
        );

        app.press("Image Metadata (2)").expect("collapse metadata");
        assert_eq!(
            app.screen()
                .accessibility_state("role:button[Image Metadata (2)]")
                .map(|s| s.expanded),
            Ok(Some(false))
        );
        app.fast_forward(Duration::from_millis(600))
            .expect("advance reveal closing animation");
        app.wait_for_gone("PATH=/usr/bin", Duration::from_secs(2))
            .expect("metadata panel unmounted after reveal close");
    }

    #[component]
    fn DockerfileEmptyHarness() -> impl IntoElement {
        let analyzer = Analyzer::builder().build().expect("ephemeral analyzer");
        let state = AppState::new(DivingService::with_analyzer(analyzer));
        assert!(
            state.dockerfile_wrap.get_untracked(),
            "dockerfile_wrap must default to true"
        );
        assert!(
            !state.dockerfile_raw.get_untracked(),
            "dockerfile_raw must default to false"
        );
        provide_context(state.clone());
        dockerfile_tab(state, sample_res(""))
    }

    #[test]
    fn formatted_dockerfile_renders_by_default_and_raw_toggle_restores_original() {
        let clipboard = Arc::new(MemoryClipboard::new(None));
        let raw_df = "FROM alpine:3.20 # buildkit\nRUN apk update && apk add curl";

        #[component]
        fn RawSwitchHarness() -> impl IntoElement {
            let analyzer = Analyzer::builder().build().expect("ephemeral analyzer");
            let state = AppState::new(DivingService::with_analyzer(analyzer));
            provide_context(state.clone());
            dockerfile_tab(
                state,
                sample_res("FROM alpine:3.20 # buildkit\nRUN apk update && apk add curl"),
            )
        }

        let config = EngineConfig {
            environment: Environment {
                os: Os::MacOs,
                idiom: Idiom::Desktop,
                ..Default::default()
            },
            viewport: Size::new(Points(1280.0), Points(820.0)),
            clock: Clock::manual(SystemTime::UNIX_EPOCH),
            clipboard: Some(clipboard.clone()),
            ..EngineConfig::new(windowed_root::<RawSwitchHarness>().tokens(app_tokens()))
        };
        let mut app = Headless::start(config).expect("start raw switch harness");
        app.wait_for_within("Image Metadata (2)", Duration::from_secs(2))
            .expect("toolbar rendered");
        assert!(app.shows("FROM alpine:3.20"));
        assert!(app.shows("RUN apk update && \\"));
        assert!(
            app.screen().texts().contains(&"    apk add curl"),
            "missing indented apk add curl in {:?}",
            app.screen().texts()
        );

        app.press("Raw").expect("enable Raw switch");
        app.wait_for_within("FROM alpine:3.20 # buildkit", Duration::from_secs(2))
            .expect("raw dockerfile rendered");
        app.press("Copy").expect("copy raw dockerfile");
        assert_eq!(clipboard.text().as_deref(), Some(raw_df));

        app.press("Raw").expect("disable Raw switch");
        app.wait_for_within("RUN apk update && \\", Duration::from_secs(2))
            .expect("formatted dockerfile restored");
    }
}
