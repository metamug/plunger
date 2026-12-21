//! Tests that draw the whole window headless and drive it like a user would.

use super::*;
use crate::domain::model::{BodyMode, FieldKind, FormField, KeyValue, Outcome, RequestTab, ResponseData, ResponseTab, Variable};
use crate::domain::request::build_request;
use crate::store::secrets::test_support::MemoryStore;

fn app(state: PersistedState) -> ApiTesterApp {
    ApiTesterApp::new(state, Some(History::in_memory()), Box::new(MemoryStore::default()))
}

/// Runs a few real egui frames (layout and all) without a window.
fn draw(app: &mut ApiTesterApp) {
    let ctx = egui::Context::default();
    theme::apply_theme(&ctx, ThemeChoice::Dark);
    for _ in 0..3 {
        crate::test_support::pass(&ctx, egui::RawInput::default(), |ui| app.render_ui(ui));
    }
}

fn press_escape(app: &mut ApiTesterApp) {
    let ctx = egui::Context::default();
    crate::test_support::pass(&ctx, 
        egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        },
        |ui| app.handle_shortcuts(&ui.ctx().clone()),
    );
}

fn press_tab(app: &mut ApiTesterApp, modifiers: egui::Modifiers) {
    let ctx = egui::Context::default();
    crate::test_support::pass(&ctx, 
        egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::Tab,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }],
            ..Default::default()
        },
        |ui| app.handle_shortcuts(&ui.ctx().clone()),
    );
}

#[test]
fn escape_cancels_only_an_in_flight_request() {
    let mut app = app(PersistedState { url: "http://127.0.0.1:1".into(), ..Default::default() });
    app.trigger_send(&egui::Context::default());
    assert!(app.tab().is_loading());

    press_escape(&mut app);
    assert!(!app.tab().is_loading());

    press_escape(&mut app);
    assert!(!app.tab().is_loading());
}

#[test]
fn command_tab_cycles_forward_and_backward_with_wraparound() {
    let mut app = app(PersistedState::default());
    app.new_tab();
    app.new_tab();
    app.activate(0);

    press_tab(&mut app, egui::Modifiers::COMMAND);
    assert_eq!(app.active, 1);
    press_tab(&mut app, egui::Modifiers::COMMAND);
    assert_eq!(app.active, 2);
    press_tab(&mut app, egui::Modifiers::COMMAND);
    assert_eq!(app.active, 0);

    let previous = egui::Modifiers::COMMAND | egui::Modifiers::SHIFT;
    press_tab(&mut app, previous);
    assert_eq!(app.active, 2);
    press_tab(&mut app, previous);
    assert_eq!(app.active, 1);
}

#[test]
fn command_l_focuses_and_selects_the_url() {
    let mut a = app(PersistedState {
        url: "https://example.com/original".into(),
        ..Default::default()
    });
    let ctx = egui::Context::default();
    theme::apply_theme(&ctx, ThemeChoice::Dark);
    for _ in 0..2 {
        crate::test_support::pass(&ctx, egui::RawInput::default(), |ui| a.render_ui(ui));
    }

    let url_id = egui::Id::new(("url", a.tab().id));
    crate::test_support::pass(&ctx, 
        egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::L,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND,
            }],
            ..Default::default()
        },
        |ui| {
            a.handle_shortcuts(&ui.ctx().clone());
            a.render_ui(ui);
        },
    );

    assert_eq!(ctx.memory(|memory| memory.focused()), Some(url_id));
    crate::test_support::pass(&ctx, 
        egui::RawInput {
            events: vec![egui::Event::Text("https://example.org".into())],
            ..Default::default()
        },
        |ui| a.render_ui(ui),
    );
    assert_eq!(a.tab().state.url, "https://example.org");
}

#[test]
fn typing_a_query_into_the_url_fills_the_params_table() {
    let mut a = app(PersistedState::default());
    a.tab_mut().state.url = "https://h/x?include=events.player&q=a%20b".into();
    draw(&mut a);
    let named: Vec<(&str, &str)> =
        a.tab_mut().state.params.iter().filter(|p| !p.key.is_empty()).map(|p| (p.key.as_str(), p.value.as_str())).collect();
    assert_eq!(named, vec![("include", "events.player"), ("q", "a b")]);
}

#[test]
fn editing_a_param_row_rewrites_the_url_query() {
    let mut a = app(PersistedState { url: "https://h/x?a=1#top".into(), ..Default::default() });
    a.tab_mut().state.params[0].value = "two words".into();
    a.tab_mut().state.params.push(KeyValue { key: "b".into(), value: "&".into(), enabled: true });
    a.tab_mut().render_params_rows_changed_for_test();
    assert_eq!(a.tab_mut().state.url, "https://h/x?a=two%20words&b=%26#top");
    // The URL change came from the table, so the next frame keeps the rows as they are.
    draw(&mut a);
    assert_eq!(a.tab_mut().state.params[1].value, "&");
}

#[test]
fn unticking_a_row_drops_it_from_the_url_but_keeps_it_in_the_table() {
    let mut a = app(PersistedState { url: "https://h/x?a=1&b=2".into(), ..Default::default() });
    a.tab_mut().state.params[0].enabled = false;
    a.tab_mut().render_params_rows_changed_for_test();
    assert_eq!(a.tab_mut().state.url, "https://h/x?b=2");
    draw(&mut a);
    assert_eq!((a.tab().state.params[0].key.as_str(), a.tab().state.params[0].enabled), ("a", false));
}

#[test]
fn old_saved_state_moves_its_params_into_the_url_once() {
    let mut a = app(PersistedState {
        url: "https://h/x".into(),
        params: vec![KeyValue { key: "page".into(), value: "2".into(), enabled: true }],
        ..Default::default()
    });
    draw(&mut a);
    assert_eq!(a.tab_mut().state.url, "https://h/x?page=2");
    let sent = build_request(&a.tab_mut().state, "").unwrap();
    assert_eq!(sent.url, "https://h/x?page=2");
}

fn busy_state() -> PersistedState {
    PersistedState {
        headers_text: "Accept: */*\nX-Trace: 1".into(),
        params: vec![KeyValue { key: "page".into(), value: "2".into(), enabled: true }],
        variables: vec![Variable { name: "host".into(), value: "localhost".into(), secret: false, remember: false }],
        multipart_fields: vec![
            FormField { key: "title".into(), kind: FieldKind::Text, value: "hi".into(), enabled: true },
            FormField { key: "doc".into(), kind: FieldKind::File, value: "C:/x/report.pdf".into(), enabled: true },
        ],
        ..Default::default()
    }
}

#[test]
fn every_request_tab_draws_and_keeps_one_spare_row() {
    let mut a = app(busy_state());
    for tab in [
        RequestTab::Params,
        RequestTab::Headers,
        RequestTab::Body,
        RequestTab::Options,
    ] {
        a.tab_mut().request_tab = tab;
        draw(&mut a);
    }
    a.variables_open = true; // the variables have a window now
    draw(&mut a);
    assert!(a.tab_mut().state.params.last().unwrap().is_blank());
    assert_eq!(a.tab_mut().state.params.iter().filter(|p| p.is_blank()).count(), 1);
    assert!(a.tab_mut().state.variables.last().unwrap().is_blank());
    assert!(a.tab_mut().header_rows.last().unwrap().0.is_empty());
    assert_eq!(a.tab_mut().state.headers_text, "Accept: */*\nX-Trace: 1", "drawing must not alter the headers");
}

#[test]
fn every_body_mode_draws_and_form_data_keeps_a_spare_row() {
    let mut a = app(busy_state());
    a.tab_mut().request_tab = RequestTab::Body;
    for mode in [BodyMode::None, BodyMode::Json, BodyMode::Xml, BodyMode::Multipart, BodyMode::UrlEncoded, BodyMode::Raw] {
        a.tab_mut().state.body_mode = mode;
        draw(&mut a);
    }
    // the last real row is a File, which counts as in use, so one blank follows it
    let fields = &a.tab_mut().state.multipart_fields;
    assert_eq!(fields.len(), 3);
    assert!(fields[2].is_blank() && fields[2].kind == FieldKind::Text);
    assert_eq!(fields[1].value, "C:/x/report.pdf");
}

#[test]
fn invalid_and_variable_json_bodies_draw() {
    let mut a = app(busy_state());
    a.tab_mut().request_tab = RequestTab::Body;
    a.tab_mut().state.body_mode = BodyMode::Json;
    for body in ["{\"a\":", "{\"n\": {{count}}}", "", "   "] {
        a.tab_mut().state.json_body = body.into();
        draw(&mut a);
    }
}

#[test]
fn every_pane_layout_draws_with_and_without_a_response() {
    use crate::app::tab::Pane;
    let mut a = app(busy_state());
    for pane in [Pane::Both, Pane::RequestExpanded, Pane::ResponseExpanded] {
        for request_tab in [RequestTab::Params, RequestTab::Headers, RequestTab::Body] {
            a.tab_mut().pane = pane;
            a.tab_mut().request_tab = request_tab;
            a.tab_mut().outcome = Outcome::Empty;
            draw(&mut a);
            a.tab_mut().outcome = Outcome::Response(Box::new(response("{\"a\": 1}", true, false)));
            draw(&mut a);
        }
    }
}

#[test]
fn a_dragged_divider_and_a_history_note_draw_and_double_click_resets() {
    use crate::app::tab::{HistoryMeta, Pane};
    let mut a = app(busy_state());
    a.tab_mut().request_tab = RequestTab::Body;
    a.tab_mut().state.body_mode = BodyMode::Json;
    a.tab_mut().state.json_body = "{\"a\": 1}".into();
    for height in [None, Some(10.0), Some(240.0), Some(5000.0)] {
        a.tab_mut().request_height = height;
        a.tab_mut().outcome = Outcome::Empty;
        draw(&mut a);
        a.tab_mut().opened_from = Some(HistoryMeta { created_at: "2026-10-09T06:11:03Z".into(), status: Some(200), elapsed_ms: Some(7), source: crate::store::history::Source::Mcp, error: None });
        draw(&mut a);
        a.tab_mut().opened_from = None;
        a.tab_mut().outcome = Outcome::Response(Box::new(response("{\"a\": 1}", true, false)));
        draw(&mut a);
    }
    // the editor is given more lines when it is given the room
    a.tab_mut().request_height = Some(500.0);
    draw(&mut a);
    assert!(a.tab().editor_rows > 8 && a.tab().editor_fill, "{} rows", a.tab().editor_rows);
    a.tab_mut().request_height = None;
    a.tab_mut().pane = Pane::Both;
    draw(&mut a);
    assert!(!a.tab().editor_fill);
}

#[test]
fn every_menu_action_runs_and_the_window_still_draws() {
    use super::actions::Action;
    let mut a = app(busy_state());
    a.tab_mut().outcome = Outcome::Response(Box::new(response("{\"a\": 1}", true, false)));
    let ctx = egui::Context::default();
    for action in Action::all() {
        // a file chooser would wait for a person
        if action == Action::ImportHar {
            continue;
        }
        a.run_action(&ctx, action);
        draw(&mut a);
    }
    assert!(!a.tabs.is_empty());
}

/// Every dialog, opened together, on a laptop-sized screen and a small one, in both themes: none of them may
/// reach past the edges (the window you cannot get to the button of is the bug this guards).
#[test]
fn every_dialog_stays_inside_a_small_screen_in_both_themes() {
    use super::actions::Action;
    for (width, height) in [(1024.0_f32, 600.0_f32), (800.0, 480.0)] {
        for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
            let mut a = app(busy_state());
            a.tab_mut().outcome = Outcome::Response(Box::new(response("{\"a\": 1}", true, false)));
            let ctx = egui::Context::default();
            theme::apply_theme(&ctx, choice);
            for action in Action::all() {
                if action == Action::ImportHar {
                    continue;
                }
                a.run_action(&ctx, action);
            }
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height));
            for _ in 0..4 {
                let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
                crate::test_support::pass(&ctx, input, |ui| a.render_ui(ui));
            }
            let mut seen = 0;
            ctx.memory(|m| {
                for layer in m.layer_ids() {
                    if layer.order == egui::Order::Background {
                        continue;
                    }
                    let Some(rect) = m.area_rect(layer.id) else { continue };
                    seen += 1;
                    assert!(
                        screen.expand(2.0).contains_rect(rect),
                        "{width}x{height} {choice:?}: a dialog ({:?}) reaches outside the screen: {rect:?}",
                        layer.id
                    );
                }
            });
            assert!(seen > 0, "no dialog was drawn, so nothing was checked");
        }
    }
}

#[test]
fn zoom_stays_in_range_and_the_sidebar_toggles() {
    use super::actions::Action;
    let mut a = app(PersistedState::default());
    let ctx = egui::Context::default();
    for _ in 0..40 {
        a.run_action(&ctx, Action::ZoomIn);
    }
    assert!(a.settings.zoom <= 2.5 + 0.001, "{}", a.settings.zoom);
    for _ in 0..40 {
        a.run_action(&ctx, Action::ZoomOut);
    }
    assert!(a.settings.zoom >= 0.6 - 0.001, "{}", a.settings.zoom);
    a.run_action(&ctx, Action::ZoomReset);
    assert!((a.settings.zoom - 1.0).abs() < 0.001);
    assert!(a.settings.show_sidebar);
    a.run_action(&ctx, Action::ToggleSidebar);
    assert!(!a.settings.show_sidebar);
    draw(&mut a);
    a.run_action(&ctx, Action::ToggleSidebar);
    assert!(a.settings.show_sidebar);
}

#[test]
fn request_menu_entries_open_their_tab_and_bring_back_a_folded_editor() {
    use super::actions::Action;
    use super::tab::Pane;
    let mut a = app(PersistedState::default());
    let ctx = egui::Context::default();
    a.tab_mut().pane = Pane::ResponseExpanded;
    a.run_action(&ctx, Action::ShowHeaders);
    assert!(a.tab().request_tab == RequestTab::Headers);
    assert_eq!(a.tab().pane, Pane::Both);
    a.run_action(&ctx, Action::ExpandRequest);
    assert_eq!(a.tab().pane, Pane::RequestExpanded);
    a.run_action(&ctx, Action::RestoreLayout);
    assert_eq!(a.tab().pane, Pane::Both);
    let before = a.tabs.len();
    a.run_action(&ctx, Action::DuplicateTab);
    assert_eq!(a.tabs.len(), before + 1);
}

#[test]
fn old_saved_settings_without_zoom_or_sidebar_load_with_defaults() {
    let s = Settings::default();
    assert!((s.zoom - 1.0).abs() < 0.001 && s.show_sidebar);
}

#[test]
fn workflows_are_listed_with_their_last_run_and_open_in_a_window() {
    use super::actions::Action;
    use crate::store::history::{NewWorkflowRun, Source};
    let mut a = app(PersistedState::default());
    let ctx = egui::Context::default();

    // nothing yet: no section, and the menu entries say so instead of failing
    draw(&mut a);
    assert!(a.workflows.is_empty());
    assert!(!a.action_enabled(Action::RunWorkflow), "nothing is open to run");
    a.run_action(&ctx, Action::ShowWorkflows);
    assert!(a.workflow_view.is_none());

    let h = a.history.as_ref().unwrap();
    h.save_workflow(
        "shop",
        r#"[{"label":"log in","method":"POST","url":"{{base}}/login","json":{"u":"{{u}}"},"extract":[{"name":"token","from":"json:$.token"}],"expect_status":200},
            {"url":"{{base}}/me","headers":{"Authorization":"Bearer {{token}}"}}]"#,
    )
    .unwrap();
    h.save_workflow("saved only", r#"[{"saved_request":"Orders list"}]"#).unwrap();
    let steps = r#"[{"step":1,"label":"log in","ok":true,"status":200,"elapsed_ms":9,"set":["token"],"error":null},
                    {"step":2,"label":"GET {{base}}/me","ok":false,"status":401,"elapsed_ms":3,"set":[],"error":"expected 2xx, got 401"}]"#;
    h.record_workflow_run(&NewWorkflowRun { workflow: "shop", started_at: "2026-10-10T09:00:00Z", source: Source::Mcp, ok: false, cancelled: false, steps })
        .unwrap();
    a.refresh_lists();

    assert_eq!(a.workflows.len(), 2);
    let shop = a.workflows.iter().find(|w| w.name == "shop").unwrap();
    assert_eq!(shop.steps.len(), 2);
    assert!(!shop.last.as_ref().unwrap().ok, "the failed run is the last one");
    assert!(a.workflows.iter().find(|w| w.name == "saved only").unwrap().last.is_none());
    draw(&mut a);

    // opening one shows it, with the recorded run, and Run becomes available
    a.open_workflow("shop");
    assert_eq!(a.workflow_view.as_ref().unwrap().name, "shop");
    draw(&mut a);
    assert!(a.action_enabled(Action::RunWorkflow));

    // the menu entry opens the first workflow when none is open
    a.workflow_view = None;
    a.run_action(&ctx, Action::ShowWorkflows);
    assert!(a.workflow_view.is_some());

    // deleting asks first: nothing is removed until it is confirmed
    a.apply_workflow_action(&ctx, super::workflows::ListAction::Delete("saved only".to_string()));
    draw(&mut a);
    assert_eq!(a.workflow_delete.as_deref(), Some("saved only"));
    assert_eq!(a.workflows.len(), 2);
    a.delete_workflow("saved only");
    assert!(a.workflow_delete.is_none());
    assert_eq!(a.workflows.len(), 1);
    a.history.as_ref().unwrap().save_workflow("saved only", r#"[{"saved_request":"Orders list"}]"#).unwrap();
    a.refresh_lists();

    // a workflow deleted behind the window's back closes it
    a.history.as_ref().unwrap().delete_workflow("shop").unwrap();
    a.history.as_ref().unwrap().delete_workflow("saved only").unwrap();
    a.refresh_lists();
    assert!(a.workflows.is_empty() && a.workflow_view.is_none());
    draw(&mut a);
}

#[test]
fn the_agents_dialog_draws_in_both_scopes_without_writing_anything() {
    let mut a = app(PersistedState::default());
    a.open_agents_dialog();
    draw(&mut a);
    let dialog = a.agents_dialog.as_mut().unwrap();
    dialog.scope = crate::headless::install::Scope::Project;
    dialog.plan();
    draw(&mut a);
    assert!(a.agents_dialog.is_some());
}

fn response(body: &str, json: bool, truncated: bool) -> ResponseData {
    ResponseData {
        sent_at: "2026-10-09T06:11:03Z".into(),
        status: 200,
        status_text: "OK".into(),
        ttfb_ms: 1,
        elapsed_ms: 12,
        size_bytes: body.len(),
        request_size_bytes: Some(0),
        headers: vec![("content-type".into(), "application/json".into())],
        redirect_chain: vec![],
        body: body.into(),
        raw_text: None,
        json_value: json.then(|| serde_json::from_str(body).unwrap()),
        truncated,
        total_size: truncated.then_some(99_999_999),
        binary: None,
        json_display: None,
        json_nodes: 0,
    }
}

#[test]
fn every_response_state_draws() {
    let mut a = app(PersistedState::default());
    for outcome in [
        Outcome::Empty,
        Outcome::Failed("boom".into()),
        Outcome::Response(Box::new(response("{\"a\":[1,2,{\"b\":null}]}", true, false))),
        Outcome::Response(Box::new(ResponseData { binary: Some(vec![0, 1, 2, 255]), body: String::new(), size_bytes: 4, json_value: None, ..response("", false, false) })),
        Outcome::Response(Box::new(response("plain text", false, false))),
        Outcome::Response(Box::new(response("{\"a\":1}", true, true))),
    ] {
        a.tab_mut().outcome = outcome;
        for tab in [ResponseTab::Body, ResponseTab::Headers] {
            a.tab_mut().response_tab = tab;
            draw(&mut a);
        }
    }
}

#[test]
fn history_and_import_panels_draw() {
    let mut a = app(PersistedState::default());
    if let Some(h) = &a.history {
        h.insert(&busy_state(), Some(200), Some(5)).unwrap();
        h.insert(&PersistedState { url: "https://exämple.com/ü/🚀/long/long/long/long/long/long".into(), ..Default::default() }, None, None)
            .unwrap();
    }
    a.refresh_lists();
    assert_eq!(a.history_entries.len(), 2);
    a.open_curl_dialog();
    draw(&mut a);
}

#[test]
fn an_undefined_variable_stops_the_send_and_names_it() {
    let mut a = app(PersistedState { url: "http://{{host}}/x/{{id}}".into(), ..Default::default() });
    a.trigger_send(&egui::Context::default());
    assert!(!a.tab().is_loading(), "nothing should be in flight");
    let Outcome::Failed(msg) = &a.tab_mut().outcome else { panic!("expected a failure message") };
    assert!(msg.contains("{{host}}") && msg.contains("{{id}}"), "{msg}");
    assert_eq!(a.tab_mut().state.url, "http://{{host}}/x/{{id}}", "the template must be left untouched");
    assert!(a.history_entries.is_empty(), "a blocked send is not a request");
}

#[test]
fn a_bare_host_gets_its_scheme_in_the_field_but_a_template_does_not() {
    let mut a = app(PersistedState { url: "localhost:3000/x".into(), ..Default::default() });
    a.trigger_send(&egui::Context::default());
    assert_eq!(a.tab_mut().state.url, "http://localhost:3000/x");
    a.tab_mut().cancel();
    assert!(!a.tab().is_loading());

    a.tab_mut().state.url = "{{base}}/x".into();
    a.tab_mut().state.variables = vec![Variable { name: "base".into(), value: "localhost:1".into(), secret: false, remember: false }];
    a.trigger_send(&egui::Context::default());
    assert_eq!(a.tab_mut().state.url, "{{base}}/x");
    a.tab_mut().cancel();
}

#[test]
fn loading_history_keeps_session_variables_and_options() {
    let mut a = app(PersistedState {
        variables: vec![Variable { name: "keep".into(), value: "me".into(), secret: false, remember: false }],
        insecure_tls: true,
        ..Default::default()
    });
    let entry = {
        let h = a.history.as_ref().unwrap();
        h.insert(&PersistedState { url: "http://old/x".into(), ..Default::default() }, Some(200), Some(1)).unwrap();
        h.search_recent("", 1).unwrap().remove(0)
    };
    a.new_tab(); // not pristine any more once it has a URL
    a.tab_mut().state.url = "http://current".into();
    a.open_entry(&entry);
    assert_eq!(a.tab_mut().state.url, "http://old/x");
    assert_eq!(a.tab_mut().state.variables[0].name, "keep");
    assert!(a.tab_mut().state.insecure_tls);
}

fn remembering_app(store: &MemoryStore, state: PersistedState) -> ApiTesterApp {
    ApiTesterApp::new(state, Some(History::in_memory()), Box::new(store.clone()))
}

#[test]
fn remembered_secrets_survive_a_restart_but_never_reach_the_state_file() {
    let store = MemoryStore::default();
    let mut first = remembering_app(
        &store,
        PersistedState {
            variables: vec![
                Variable { name: "apiKey".into(), value: "SEKRET-VALUE".into(), secret: true, remember: true },
                Variable { name: "forgetful".into(), value: "GONE-AFTER-RESTART".into(), secret: true, remember: false },
                Variable { name: "host".into(), value: "localhost".into(), secret: false, remember: false },
            ],
            remember_bearer: true,
            ..Default::default()
        },
    );
    first.bearer_token = "BEARER-VALUE".into();
    first.sync_secrets();
    assert!(first.secrets_error.is_none());

    // what eframe would write to disk
    let on_disk = serde_json::to_string(&first.tab_mut().state.redacted()).unwrap();
    for secret in ["SEKRET-VALUE", "BEARER-VALUE", "GONE-AFTER-RESTART"] {
        assert!(!on_disk.contains(secret), "{secret} leaked into the state file: {on_disk}");
    }

    let mut second = remembering_app(&store, serde_json::from_str(&on_disk).unwrap());
    second.restore_secrets();
    assert_eq!(second.bearer_token, "BEARER-VALUE");
    assert_eq!(second.tab_mut().state.variables[0].value, "SEKRET-VALUE");
    assert_eq!(second.tab_mut().state.variables[1].value, "", "an un-remembered secret is blank after a restart");
    assert_eq!(second.tab_mut().state.variables[2].value, "localhost");
}

#[test]
fn forgetting_secrets_empties_the_store_and_unticks_everything() {
    let store = MemoryStore::default();
    let mut a = remembering_app(
        &store,
        PersistedState {
            variables: vec![Variable { name: "tok".into(), value: "v".into(), secret: true, remember: true }],
            remember_bearer: true,
            ..Default::default()
        },
    );
    a.bearer_token = "b".into();
    a.sync_secrets();
    assert_eq!(store.data.borrow().len(), 2);

    a.forget_secrets();
    assert!(store.data.borrow().is_empty());
    assert!(!a.tab_mut().state.remember_bearer && !a.tab_mut().state.variables[0].remember);
    assert!(a.secrets_error.is_none());
}

#[test]
fn an_unreadable_store_shows_an_error_keeps_the_data_and_the_ui_still_draws() {
    let store = MemoryStore::default();
    store.data.borrow_mut().insert("var:apiKey".into(), "precious".into());
    *store.fail_reads.borrow_mut() = true;
    let mut a = remembering_app(
        &store,
        PersistedState {
            variables: vec![Variable { name: "apiKey".into(), value: String::new(), secret: true, remember: true }],
            remember_bearer: true,
            ..Default::default()
        },
    );
    a.restore_secrets();
    assert!(a.secrets_error.as_deref().is_some_and(|e| e.contains("locked")));

    a.variables_open = true;
    for tab in [RequestTab::Params, RequestTab::Headers] {
        a.tab_mut().request_tab = tab;
        draw(&mut a);
    }
    a.sync_secrets(); // an autosave right now must not wipe the stored value
    assert_eq!(store.data.borrow()["var:apiKey"], "precious");
}

fn entry(a: &ApiTesterApp, url: &str) -> HistoryEntry {
    let h = a.history.as_ref().unwrap();
    h.insert(&PersistedState { url: url.into(), ..Default::default() }, Some(200), Some(1)).unwrap();
    h.search_recent("", 1).unwrap().remove(0)
}

#[test]
fn opening_from_the_sidebar_reuses_a_blank_tab_then_adds_tabs_and_never_duplicates() {
    let mut a = app(PersistedState { url: String::new(), ..Default::default() });
    let one = entry(&a, "http://one");
    let two = entry(&a, "http://two");
    a.open_entry(&one);
    assert_eq!(a.tabs.len(), 1, "the blank tab is reused");
    a.open_entry(&two);
    assert_eq!((a.tabs.len(), a.active), (2, 1));
    a.open_entry(&one);
    assert_eq!((a.tabs.len(), a.active), (2, 0), "an already open request is switched to, not reopened");
}

#[test]
fn new_and_closed_tabs_keep_session_settings_and_never_leave_zero_tabs() {
    let mut a = app(PersistedState {
        variables: vec![Variable { name: "host".into(), value: "h".into(), secret: false, remember: false }],
        ..Default::default()
    });
    a.new_tab();
    assert_eq!(a.tabs.len(), 2);
    assert_eq!(a.tab().state.url, "");
    assert_eq!(a.tab().state.variables[0].name, "host");
    a.tab_mut().state.variables[0].value = "changed".into();
    a.activate(0);
    assert_eq!(a.tab().state.variables[0].value, "changed", "variables follow you across tabs");
    a.close_tab(0);
    a.close_tab(0);
    assert_eq!(a.tabs.len(), 1);
    assert!(a.tab().is_pristine());
    draw(&mut a);
}

#[test]
fn naming_a_history_row_saves_it_and_titles_its_tab() {
    let mut a = app(PersistedState { url: String::new(), ..Default::default() });
    let e = entry(&a, "http://h/fixtures/1");
    a.open_entry(&e);
    assert_eq!(a.tab().title(), "fixtures/1");
    a.start_rename(&e, "history");
    draw(&mut a);
    a.commit_rename(e.id, "  Fixture one ");
    assert_eq!(a.saved_entries.len(), 1);
    assert_eq!(a.tab().title(), "Fixture one");
    assert_eq!(a.tab().saved_id, Some(e.id));
    a.unsave(e.id);
    assert!(a.saved_entries.is_empty());
    assert_eq!(a.tab().title(), "fixtures/1");
}

#[test]
fn renaming_to_an_existing_saved_name_shows_the_conflict() {
    let mut a = app(PersistedState::default());
    let (first, second) = {
        let h = a.history.as_ref().unwrap();
        (
            h.save_new(&PersistedState { url: "http://a".into(), ..Default::default() }, "First").unwrap(),
            h.save_new(&PersistedState { url: "http://b".into(), ..Default::default() }, "Second").unwrap(),
        )
    };

    a.commit_rename(second, "First");

    assert!(
        a.notice.as_ref().unwrap().0.contains("exact name already exists"),
        "{:?}",
        a.notice
    );
    assert_eq!(
        a.history.as_ref().unwrap().get(second).unwrap().unwrap().name.as_deref(),
        Some("Second")
    );
    assert_eq!(a.history.as_ref().unwrap().get(first).unwrap().unwrap().name.as_deref(), Some("First"));
}

#[test]
fn saving_a_new_tab_creates_a_saved_request_and_saving_again_updates_it() {
    let mut a = app(PersistedState { url: "http://h/users".into(), ..Default::default() });
    a.save_active();
    assert_eq!(a.saved_entries.len(), 1);
    assert!(a.renaming.is_some(), "a new save asks for a name right away");
    let id = a.tab().saved_id.unwrap();
    a.tab_mut().state.url = "http://h/users?page=2".into();
    a.save_active();
    assert_eq!(a.saved_entries.len(), 1);
    assert_eq!(a.saved_entries[0].url, "http://h/users?page=2");
    assert_eq!(a.saved_entries[0].id, id);
    assert!(a.history_entries.is_empty(), "saving is not sending");
}

#[test]
fn imported_requests_open_in_a_tab_and_the_dialogs_draw() {
    let mut a = app(PersistedState { url: "http://busy".into(), ..Default::default() });
    a.open_curl_dialog();
    if let ImportDialog::Curl { text, .. } = &mut a.import {
        *text = format!("curl 'https://h/x?q=1' {}", "-H 'X-Long: aaaaaaaaaaaaaaaaaaaa' ".repeat(80));
    }
    draw(&mut a);
    a.open_parsed(crate::convert::curl_import::parse_curl("curl https://h/x?q=1").unwrap());
    assert_eq!(a.tabs.len(), 2);
    assert_eq!(a.tab().state.params[0].key, "q");
    assert!(matches!(a.import, ImportDialog::Closed));
}

#[test]
fn open_tabs_survive_a_restart_without_their_secrets() {
    let mut a = app(PersistedState { url: "http://one".into(), ..Default::default() });
    a.new_tab();
    a.tab_mut().state.url = "http://two?api_key=SECRET".into();
    a.tab_mut().name = Some("Two".into());
    let open = OpenTabs { tabs: a.tabs.iter().map(Tab::to_saved).collect(), active: a.active };
    let json = serde_json::to_string(&open).unwrap();
    assert!(!json.contains("SECRET"));

    let mut b = app(PersistedState::default());
    b.restore_tabs(serde_json::from_str(&json).unwrap());
    assert_eq!((b.tabs.len(), b.active), (2, 1));
    assert_eq!(b.tab().title(), "Two");
    assert_eq!(b.tabs[0].state.url, "http://one");
}

#[test]
fn requests_an_agent_sends_show_up_in_the_window_on_their_own() {
    let path = std::env::temp_dir().join(format!("plunger-live-{}.sqlite3", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let mut a = ApiTesterApp::new(PersistedState::default(), Some(History::open_at(&path)), Box::new(MemoryStore::default()));
    assert!(a.history_entries.is_empty());

    // A separate connection, as `plunger mcp` would have.
    let agent = History::open_at(&path);
    agent
        .insert_from(&PersistedState { url: "http://agent/x".into(), ..Default::default() }, Some(200), Some(3), crate::store::history::Source::Mcp)
        .unwrap();

    a.last_db_poll = Instant::now() - DB_POLL * 2;
    a.poll_database(&egui::Context::default());
    assert_eq!(a.history_entries.len(), 1);
    assert_eq!(a.history_entries[0].source, crate::store::history::Source::Mcp);
    draw(&mut a); // the agent tag renders
}

#[test]
fn both_themes_draw() {
    let mut a = app(busy_state());
    for choice in [ThemeChoice::Light, ThemeChoice::Dark] {
        let ctx = egui::Context::default();
        theme::apply_theme(&ctx, choice);
        crate::test_support::pass(&ctx, egui::RawInput::default(), |ui| a.render_ui(ui));
    }
}

#[test]
fn the_sidebar_filter_narrows_history_and_saved() {
    let mut a = app(PersistedState::default());
    let h = a.history.as_ref().unwrap();
    for url in ["http://api/users", "http://api/orders"] {
        h.insert(&PersistedState { url: url.into(), ..Default::default() }, Some(200), Some(1)).unwrap();
    }
    h.save_new(&PersistedState { url: "http://api/login".into(), ..Default::default() }, "Sign in").unwrap();
    a.refresh_lists();
    assert_eq!((a.history_entries.len(), a.saved_entries.len()), (2, 1));

    a.sidebar_filter = "orders".into();
    a.refresh_lists();
    assert_eq!((a.history_entries.len(), a.saved_entries.len()), (1, 0));

    a.sidebar_filter = "sign".into();
    a.refresh_lists();
    assert_eq!(a.saved_entries.len(), 1);

    a.sidebar_filter.clear();
    a.refresh_lists();
    assert_eq!(a.history_entries.len(), 2);
}

/// Help > Documentation and Report an issue call `open_url`; eframe 0.36 drops that silently unless its
/// `links` feature is on (it was lost in the 0.29 to 0.36 upgrade, and nothing else notices).
#[test]
fn eframe_keeps_the_links_feature_so_help_can_open_the_browser() {
    let manifest = include_str!("../../Cargo.toml");
    let eframe = manifest.lines().find(|l| l.starts_with("eframe = { version = \"0.36\"")).expect("the eframe line");
    assert!(eframe.contains("\"links\""), "{eframe}");
}

#[test]
fn saved_requests_and_workflows_are_shown_by_group_and_groups_fold() {
    let mut a = app(PersistedState::default());
    let state = |url: &str| PersistedState { url: url.into(), ..Default::default() };
    let h = a.history.as_ref().unwrap();
    let create = h.save_new(&state("{{base}}/issue"), "create issue").unwrap();
    let list = h.save_new(&state("{{gitlab}}/projects"), "list projects").unwrap();
    h.save_new(&state("{{base}}/ping"), "health").unwrap();
    h.set_group(create, Some("Jira/Issues")).unwrap();
    h.set_group(list, Some("GitLab")).unwrap();
    h.save_workflow("close", r#"[{"url": "{{base}}/x"}]"#).unwrap();
    h.save_workflow("open", r#"[{"url": "{{base}}/y"}]"#).unwrap();
    h.set_workflow_group("close", Some("Jira")).unwrap();
    a.refresh_lists();

    let order: Vec<(String, Option<String>)> = a.saved_entries.iter().map(|e| (e.name.clone().unwrap(), e.group.clone())).collect();
    assert_eq!(order[0], ("health".to_string(), None), "ungrouped first");
    assert_eq!(order[1].1.as_deref(), Some("GitLab"));
    assert_eq!(order[2].1.as_deref(), Some("Jira/Issues"));
    let workflows: Vec<(&str, Option<&str>)> = a.workflows.iter().map(|w| (w.name.as_str(), w.group.as_deref())).collect();
    assert_eq!(workflows, vec![("open", None), ("close", Some("Jira"))]);

    draw(&mut a);
    a.collapsed_groups.insert("Jira".to_string());
    a.collapsed_groups.insert("GitLab".to_string());
    draw(&mut a);
    // while filtering, folded groups are opened so a match cannot be hidden
    a.sidebar_filter = "issue".to_string();
    a.refresh_lists();
    draw(&mut a);
    assert!(a.saved_entries.iter().any(|e| e.name.as_deref() == Some("create issue")));
}
/// Every piece of text egui lays out in one frame, placeholders included.
fn drawn_text(app: &mut ApiTesterApp) -> Vec<String> {
    fn collect(shape: &egui::Shape, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(text) => out.push(text.galley.text().to_string()),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, out)),
            _ => {}
        }
    }
    let ctx = egui::Context::default();
    theme::apply_theme(&ctx, ThemeChoice::Dark);
    let mut out = Vec::new();
    let mut full = ctx.run_ui(egui::RawInput::default(), |ui| app.render_ui(ui));
    for clipped in &full.shapes {
        collect(&clipped.shape, &mut out);
    }
    full.textures_delta.clear();
    out
}

#[test]
fn url_encoded_hint_is_a_placeholder_not_a_permanent_sentence() {
    let mut a = app(busy_state());
    a.tab_mut().request_tab = RequestTab::Body;
    a.tab_mut().state.body_mode = BodyMode::UrlEncoded;
    a.tab_mut().state.urlencoded_body = "a=1".into();
    let texts = drawn_text(&mut a);
    assert!(
        !texts.iter().any(|t| t == "One key=value per line"),
        "the hint sentence must not be drawn above a filled form body: {texts:?}"
    );
}
