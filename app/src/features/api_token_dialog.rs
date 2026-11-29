//! Web API Bearer token modal shown on `--api-token` / `DIVING_API_TOKEN` servers.

use nsh_core::prelude::*;

use crate::domain::AppState;
use crate::i18n::t;
use crate::ui::{
    BannerTone, ButtonVariant, IconName, UiSize, ui_banner, ui_button, ui_dialog, ui_field,
    ui_password_input_with_submit,
};

/// Modal dialog prompting for or managing the session-scoped `Authorization: Bearer` API token.
pub fn api_token_dialog(state: AppState) -> impl IntoElement {
    let lang = state.lang;
    let body_state = state.clone();
    let footer_state = state.clone();

    ui_dialog(
        state.api_token_modal_open,
        move || SharedString::from(t(lang.get(), "api_token.title")),
        px(460.0),
        move || dialog_body(body_state.clone()).into_element(),
        move || dialog_footer(footer_state.clone()).into_element(),
    )
}

fn dialog_body(state: AppState) -> impl IntoElement {
    let lang = state.lang;
    let rejected_sig = state.api_token_rejected;
    let input_sig = state.api_token_input;
    let submit_state = state;

    view()
        .flex_col()
        .gap_3()
        .child(dynamic(move || {
            if rejected_sig.get() {
                ui_banner(
                    BannerTone::Danger,
                    move || SharedString::from(t(lang.get(), "api_token.invalid")),
                    None,
                )
                .into_element()
            } else {
                ui_banner(
                    BannerTone::Info,
                    move || SharedString::from(t(lang.get(), "api_token.intro")),
                    None,
                )
                .into_element()
            }
        }))
        .child(ui_field(
            move || SharedString::from(t(lang.get(), "api_token.button")),
            None,
            || None::<SharedString>,
            ui_password_input_with_submit(
                input_sig,
                move || t(lang.get(), "api_token.placeholder").to_owned(),
                "API Token",
                UiSize::Md,
                true,
                Some(Box::new(move |_| submit_state.submit_api_token_modal())),
            ),
        ))
}

fn dialog_footer(state: AppState) -> impl IntoElement {
    let lang = state.lang;
    let has_token = state.api_token;
    let input_sig = state.api_token_input;
    let clear_state = state.clone();
    let cancel_state = state.clone();
    let save_state = state;

    view()
        .w_full()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_2()
        .child(when(
            move || has_token.get().is_some(),
            move || {
                let s = clear_state.clone();
                ui_button(
                    move || SharedString::from(t(lang.get(), "api_token.clear")),
                    ButtonVariant::Ghost,
                    UiSize::Md,
                    None,
                    false,
                    false,
                    move || s.clear_api_token_and_close(),
                )
            },
        ))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(ui_button(
                    move || SharedString::from(t(lang.get(), "api_token.cancel")),
                    ButtonVariant::Outline,
                    UiSize::Md,
                    None,
                    false,
                    false,
                    move || cancel_state.api_token_modal_open.set(false),
                ))
                .child(ui_button(
                    move || SharedString::from(t(lang.get(), "api_token.save")),
                    ButtonVariant::Primary,
                    UiSize::Md,
                    Some(IconName::Check),
                    move || input_sig.with(|v| v.trim().is_empty()),
                    false,
                    move || save_state.submit_api_token_modal(),
                )),
        )
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;
    use std::time::Duration;

    use diving_model::DockerAnalyzeResult;
    use nsh_core::platform::HttpRequest;
    use nsh_engine::{EngineConfig, Environment, Idiom, Points, Size};
    use nsh_testing::{
        Headless, StubHandler, StubNetwork, StubReply, StubResponse, StubRoute, windowed_root,
    };

    use super::*;
    use crate::domain::DivingService;
    use crate::ui::{UiSize, app_tokens};

    fn json_response(status: u16, json: &[u8]) -> StubResponse {
        let mut resp = StubResponse::default();
        resp.status = status;
        resp.headers = vec![("content-type".to_owned(), "application/json".to_owned())];
        resp.body = json.to_vec();
        resp
    }

    #[component]
    fn ApiTokenRetryHarness() -> impl IntoElement {
        let state = AppState::new(DivingService::web_with_origin(
            "https://diving.example.com/",
        ));
        state.set_api_token(None);
        provide_context(state.clone());

        let analyze_state = state.clone();
        let status_state = state.clone();
        view()
            .flex_1()
            .flex_col()
            .child(ui_button(
                "Start Analyze",
                ButtonVariant::Primary,
                UiSize::Sm,
                None,
                false,
                false,
                move || analyze_state.analyze("secret:1".to_owned(), None),
            ))
            .child(text(move || {
                status_state.result.get().map_or_else(
                    || "pending".to_owned(),
                    |res| format!("loaded:{}", res.name),
                )
            }))
            .child(api_token_dialog(state))
    }

    #[test]
    fn api_token_modal_opens_on_401_and_retries_with_bearer_header() {
        let result_json = serde_json::to_vec(&DockerAnalyzeResult {
            name: "secret:1".to_owned(),
            arch: "amd64".to_owned(),
            size: 512,
            total_size: 1024,
            ..Default::default()
        })
        .expect("serialize analyze result");

        let analyze_handler: StubHandler =
            Arc::new(move |request: HttpRequest, reply: StubReply| {
                let authorized = request
                    .headers
                    .iter()
                    .any(|(k, v)| k.eq_ignore_ascii_case("authorization") && v == "Bearer my-tok");
                if authorized {
                    reply.send(json_response(200, &result_json));
                } else {
                    reply.send(json_response(
                        401,
                        br#"{"message":"missing or invalid API token","category":"auth"}"#,
                    ));
                }
            });

        let routes: HashMap<String, StubRoute> = HashMap::from([
            (
                "GET https://diving.example.com/api/latest-images".to_owned(),
                StubRoute::Response(json_response(
                    200,
                    br#"{"images":[],"version":"test","mcp":{"enabled":false,"tokenRequired":true}}"#,
                )),
            ),
            (
                "GET https://diving.example.com/api/analyze?image=secret%3A1&lang=en".to_owned(),
                StubRoute::Handler(analyze_handler),
            ),
        ]);

        let network = Arc::new(StubNetwork::new(routes));
        let config = EngineConfig {
            environment: Environment {
                idiom: Idiom::Desktop,
                ..Default::default()
            },
            viewport: Size::new(Points(800.0), Points(640.0)),
            network: Some(network.clone()),
            ..EngineConfig::new(windowed_root::<ApiTokenRetryHarness>().tokens(app_tokens()))
        };
        let mut app = Headless::start_at_page(config, "https://diving.example.com/")
            .expect("start API token headless harness");

        app.wait_for_within("Start Analyze", Duration::from_secs(3))
            .expect("initial harness button rendered");
        app.press("Start Analyze")
            .expect("trigger protected analyze");
        app.wait_for_within("API Token Required", Duration::from_secs(3))
            .expect("API Token Required modal opens on 401");
        assert!(
            app.shows("The API token was rejected (401 Unauthorized). Please enter a valid token.")
        );

        app.type_text("API Token", "my-tok")
            .expect("enter API token");
        app.press("Save & Retry").expect("submit API token retry");

        app.wait_for_within("text:loaded:secret:1", Duration::from_secs(3))
            .expect("retried request loads analysis result");
        app.wait_for_gone("API Token Required", Duration::from_secs(2))
            .expect("modal closes after saving token");

        let analyze_reqs: Vec<_> = network
            .requests()
            .into_iter()
            .filter(|req| req.url.contains("/api/analyze"))
            .collect();
        assert_eq!(analyze_reqs.len(), 2);
        assert!(
            analyze_reqs[1]
                .headers
                .iter()
                .any(|(k, v)| k.eq_ignore_ascii_case("authorization") && v == "Bearer my-tok"),
            "retry missing Authorization Bearer header: {analyze_reqs:?}"
        );
    }
}
