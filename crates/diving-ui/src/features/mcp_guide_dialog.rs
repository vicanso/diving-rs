//! Modal dialog explaining how to connect AI clients (Claude Code, Cursor, etc.) to `/mcp`.

use nsh_core::prelude::*;
use serde_json::json;

use crate::domain::AppState;
use crate::i18n::{t, tf};
use crate::ui::{
    BannerTone, ButtonVariant, UiSize, font_mono_family, radius_inset, theme, ui_banner, ui_button,
    ui_code_snippet, ui_dialog,
};

const MCP_TOOLS: &[(&str, &str)] = &[
    ("analyze_image", "mcp.tool_analyze_image"),
    ("get_findings", "mcp.tool_get_findings"),
    ("list_files", "mcp.tool_list_files"),
    ("read_file", "mcp.tool_read_file"),
    ("diff_images", "mcp.tool_diff_images"),
    ("latest_images", "mcp.tool_latest_images"),
];

const BEARER_PLACEHOLDER: &str = "Bearer <token>";

/// Modal dialog explaining how to configure Claude Code and generic JSON clients for `/mcp`.
pub fn mcp_guide_dialog(state: AppState) -> impl IntoElement {
    let lang = state.lang;
    let open = state.mcp_guide_open;
    let body_state = state.clone();
    let footer_state = state;

    ui_dialog(
        open,
        move || SharedString::from(t(lang.get(), "mcp.title")),
        px(640.0),
        move || dialog_body(body_state.clone()).into_element(),
        move || dialog_footer(footer_state.clone()).into_element(),
    )
}

fn section_heading(label: impl IntoReactive<SharedString>) -> impl IntoElement {
    text(label)
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(move || theme().foreground)
}

fn effective_endpoint(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        "./mcp".to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn format_claude_command(endpoint: &str, token_required: bool) -> String {
    if token_required {
        format!(
            "claude mcp add --transport http diving {endpoint} \\\n  --header \"Authorization: {BEARER_PLACEHOLDER}\""
        )
    } else {
        format!("claude mcp add --transport http diving {endpoint}")
    }
}

fn format_json_config(endpoint: &str, token_required: bool) -> String {
    let entry = if token_required {
        json!({
            "type": "http",
            "url": endpoint,
            "headers": {
                "Authorization": BEARER_PLACEHOLDER,
            },
        })
    } else {
        json!({
            "type": "http",
            "url": endpoint,
        })
    };
    serde_json::to_string_pretty(&json!({
        "mcpServers": {
            "diving": entry,
        },
    }))
    .unwrap_or_default()
}

fn dialog_body(state: AppState) -> impl IntoElement {
    let lang = state.lang;
    let endpoint_sig = state.mcp_endpoint;
    let host_sig = state.mcp_host;
    let host_blocked = state.mcp_host_blocked;
    let server_info = state.server_info;

    let token_required = computed(move || {
        server_info
            .get()
            .is_some_and(|info| info.mcp.token_required)
    });

    scroll()
        .w_full()
        .max_h(move || (window().height - px(188.0)).clamp(px(180.0), px(680.0)))
        .child(
            view()
                .flex_col()
                .gap_3()
                .child(
                    text(move || t(lang.get(), "mcp.intro"))
                        .text_sm()
                        .text_color(move || theme().muted_foreground),
                )
                .child(when(host_blocked, move || {
                    ui_banner(
                        BannerTone::Warning,
                        move || {
                            let host = host_sig.get();
                            let display = if host.is_empty() {
                                "localhost".to_owned()
                            } else {
                                host
                            };
                            SharedString::from(tf(lang.get(), "mcp.host_blocked", &[&display]))
                        },
                        None,
                    )
                }))
                .child(when(
                    move || token_required.get(),
                    move || {
                        ui_banner(
                            BannerTone::Info,
                            move || SharedString::from(t(lang.get(), "mcp.token_notice")),
                            None,
                        )
                    },
                ))
                .child(
                    view()
                        .flex_col()
                        .gap_1p5()
                        .child(section_heading(move || {
                            SharedString::from(t(lang.get(), "mcp.endpoint_label"))
                        }))
                        .child(ui_code_snippet(
                            move || SharedString::from(effective_endpoint(&endpoint_sig.get())),
                            "MCP endpoint URL",
                        )),
                )
                .child(
                    view()
                        .flex_col()
                        .gap_1p5()
                        .child(section_heading(move || {
                            SharedString::from(t(lang.get(), "mcp.claude_label"))
                        }))
                        .child(ui_code_snippet(
                            move || {
                                let ep = effective_endpoint(&endpoint_sig.get());
                                SharedString::from(format_claude_command(&ep, token_required.get()))
                            },
                            "Claude Code MCP command",
                        )),
                )
                .child(
                    view()
                        .flex_col()
                        .gap_1p5()
                        .child(section_heading(move || {
                            SharedString::from(t(lang.get(), "mcp.json_label"))
                        }))
                        .child(ui_code_snippet(
                            move || {
                                let ep = effective_endpoint(&endpoint_sig.get());
                                SharedString::from(format_json_config(&ep, token_required.get()))
                            },
                            "MCP JSON client config",
                        ))
                        .child(
                            text(move || t(lang.get(), "mcp.json_note"))
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        ),
                )
                .child(
                    view()
                        .flex_col()
                        .gap_1p5()
                        .child(section_heading(move || {
                            SharedString::from(t(lang.get(), "mcp.tools_label"))
                        }))
                        .child(view().flex_col().gap_1p5().children(MCP_TOOLS.iter().map(
                            |&(name, desc_key)| {
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        view()
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded(radius_inset)
                                            .bg(move || theme().muted)
                                            .border_1()
                                            .border_color(move || theme().border)
                                            .child(
                                                text(name)
                                                    .text_xs()
                                                    .font_family(font_mono_family())
                                                    .text_color(move || theme().foreground),
                                            ),
                                    )
                                    .child(
                                        text(move || t(lang.get(), desc_key))
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .text_xs()
                                            .text_color(move || theme().muted_foreground),
                                    )
                            },
                        ))),
                ),
        )
}

fn dialog_footer(state: AppState) -> impl IntoElement {
    let lang = state.lang;
    ui_button(
        move || SharedString::from(t(lang.get(), "common.close")),
        ButtonVariant::Primary,
        UiSize::Md,
        None,
        false,
        false,
        move || state.mcp_guide_open.set(false),
    )
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;
    use std::time::Duration;

    use nsh_engine::{EngineConfig, Environment, Idiom, Points, Size};
    use nsh_testing::{Headless, StubNetwork, StubResponse, windowed_root};

    use super::*;
    use crate::domain::DivingService;
    use crate::ui::app_tokens;

    fn stub_json(status: u16, json: &[u8]) -> StubResponse {
        let mut resp = StubResponse::default();
        resp.status = status;
        resp.headers = vec![("content-type".to_owned(), "application/json".to_owned())];
        resp.body = json.to_vec();
        resp
    }

    #[component]
    fn McpGuideHarness() -> impl IntoElement {
        let state = AppState::new(DivingService::web_with_origin(
            "https://diving.example.com/tools/diving/",
        ));
        provide_context(state.clone());
        state.init_web_launch();

        let open_state = state.clone();
        let ready_state = state.clone();
        view()
            .flex_1()
            .flex_col()
            .child(ui_button(
                "Open MCP",
                ButtonVariant::Primary,
                UiSize::Sm,
                None,
                false,
                false,
                move || open_state.open_mcp_guide(),
            ))
            .child(text(move || {
                ready_state.server_info.get().map_or_else(
                    || "server:pending".to_owned(),
                    |info| format!("server:mcp:{}", info.mcp.enabled),
                )
            }))
            .child(mcp_guide_dialog(state))
    }

    #[test]
    fn mcp_guide_renders_endpoint_commands_and_403_host_warning() {
        let mut forbidden = StubResponse::default();
        forbidden.status = 403;
        forbidden.headers = vec![("content-type".to_owned(), "text/plain".to_owned())];
        forbidden.body = b"forbidden host".to_vec();

        let routes = HashMap::from([
            (
                "GET https://diving.example.com/tools/diving/api/latest-images".to_owned(),
                stub_json(
                    200,
                    br#"{"images":["nginx:alpine"],"version":"0.12.3","mcp":{"enabled":true,"tokenRequired":false}}"#,
                ),
            ),
            (
                "POST https://diving.example.com/tools/diving/mcp".to_owned(),
                forbidden,
            ),
        ]);
        let network = Arc::new(StubNetwork::new(routes));
        let config = EngineConfig {
            environment: Environment {
                idiom: Idiom::Desktop,
                ..Default::default()
            },
            viewport: Size::new(Points(900.0), Points(760.0)),
            network: Some(network),
            ..EngineConfig::new(windowed_root::<McpGuideHarness>().tokens(app_tokens()))
        };
        let mut app = Headless::start_at_page(config, "https://diving.example.com/tools/diving/")
            .expect("start MCP guide headless harness");

        app.wait_for_within("text:server:mcp:true", Duration::from_secs(3))
            .expect("server metadata loaded");
        app.press("Open MCP").expect("open MCP guide dialog");

        app.wait_for_within("Connect AI via MCP", Duration::from_secs(3))
            .expect("MCP dialog title shown");
        app.wait_for_within(
            "text:https://diving.example.com/tools/diving/mcp",
            Duration::from_secs(3),
        )
        .expect("resolved MCP endpoint shown");
        assert!(app.shows(
            "claude mcp add --transport http diving https://diving.example.com/tools/diving/mcp"
        ));
        app.wait_for_within(
            "text:/The current address diving\\.example\\.com/",
            Duration::from_secs(3),
        )
        .expect("403 host warning banner rendered");
        app.wait_for_within("text:/mcpServers/", Duration::from_secs(1))
            .expect("MCP JSON snippet shown");
    }

    #[test]
    fn mcp_guide_dialog_fits_within_short_viewport_and_scrolls() {
        let routes = HashMap::from([(
            "GET https://diving.example.com/tools/diving/api/latest-images".to_owned(),
            stub_json(
                200,
                br#"{"images":["nginx:alpine"],"version":"0.12.3","mcp":{"enabled":true,"tokenRequired":false}}"#,
            ),
        )]);
        let network = Arc::new(StubNetwork::new(routes));
        let config = EngineConfig {
            environment: Environment {
                idiom: Idiom::Desktop,
                ..Default::default()
            },
            viewport: Size::new(Points(1280.0), Points(560.0)),
            network: Some(network),
            ..EngineConfig::new(windowed_root::<McpGuideHarness>().tokens(app_tokens()))
        };
        let mut app = Headless::start_at_page(config, "https://diving.example.com/tools/diving/")
            .expect("start MCP guide short-viewport harness");

        app.wait_for_within("text:server:mcp:true", Duration::from_secs(3))
            .expect("server metadata loaded");
        app.press("Open MCP").expect("open MCP guide dialog");
        app.wait_for_within("Connect AI via MCP", Duration::from_secs(3))
            .expect("MCP dialog title visible");
        app.wait_for_within("Close", Duration::from_secs(2))
            .expect("MCP Close button visible");

        let nodes = app.screen().layout_nodes();
        let title_node = nodes
            .iter()
            .find(|n| {
                n.text
                    .as_ref()
                    .is_some_and(|t| t.text.text == "Connect AI via MCP")
            })
            .expect("MCP title layout node");
        let close_node = nodes
            .iter()
            .find(|n| n.text.as_ref().is_some_and(|t| t.text.text == "Close"))
            .expect("MCP Close layout node");
        assert!(
            title_node.bounds.origin.y.0 >= 0.0,
            "dialog title must not clip above top of 560pt viewport (y={:.1})",
            title_node.bounds.origin.y.0
        );
        let close_bottom = close_node.bounds.origin.y.0 + close_node.bounds.size.height.0;
        assert!(
            close_bottom <= 560.0,
            "dialog footer Close button must stay inside 560pt viewport (bottom={close_bottom:.1})"
        );

        let body_scroll = nodes
            .iter()
            .find(|n| n.scroll.as_ref().is_some_and(|s| !s.horizontal))
            .expect("MCP dialog body scroll node");
        app.scroll(&format!("view:{}", body_scroll.id), px(300.0))
            .expect("scroll MCP dialog body");
        app.wait_for_within("latest_images", Duration::from_secs(2))
            .expect("bottom MCP tool visible after scrolling dialog body");
    }
}
