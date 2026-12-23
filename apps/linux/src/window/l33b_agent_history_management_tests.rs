// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! L33b 回归测试与隔离 Xvfb 视觉证据采集：
//! - 关键词检索（中英文大小写不敏感、标题与双格式 `transcript.json` 正文摘要）、适配器与 5 档状态筛选、清除筛选；
//! - 十进制 `KB`/`MB` 格式（零 `KiB`/`MiB`）、不可恢复条目原地展开详情、符号链接损坏快照不误判为可恢复；
//! - 行内重命名拒绝空串/空白（`history.invalid_title`），有效重命名写盘并同步更新列表与面板当前标题；
//! - 运行中/准备中及面板当前忙碌会话禁删双重护栏（`history.session_active`）；
//! - 带快照单删二次确认（含快照体积、总释放体积与「无法再恢复」警示；取消不删、确认后删除并复位当前会话且联动改动面板）；
//! - 无快照单删提示不改文件夹；
//! - 批量清理先预览再确认（空清理提示不弹窗；含快照警示并保留运行中会话；确认后仅删已结束会话并联动刷新）、关闭零泄漏。

use crate::agent::history_popover::{
    HistoryPopover, HistoryStateFilter, build_cleanup_confirmation, build_delete_confirmation,
    can_delete_history_item, format_history_bytes, is_history_item_recoverable,
};
use crate::agent::panel::{AgentPanel, AgentPanelCallbacks};
use crate::agent::session_controller::PanelSessionPhase;
use crate::editor::l19a_xtest_helper::GtkLogGuard;
use crate::i18n::{Key, Lang, current_lang, tr, tr_for};
use crate::platform::style::run_on_gtk_test_thread;
use crate::render::math::MathRenderService;
use crate::window::audit_l17b_lifecycle_tests::{pump_ms, pump_until};
use gtk4::gio;
use gtk4::prelude::*;
use hortus_config::AgentProfile;
use hortus_ffi::{DiagramEngine, WorkspaceCore};
use hortus_history::HistoryStore;
use libadwaita as adw;
use libadwaita::prelude::{AdwApplicationWindowExt, AdwDialogExt};
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

fn make_workspace(tmp: &tempfile::TempDir) -> (Arc<WorkspaceCore>, String, HistoryStore) {
    let vault = tmp.path().join("vault");
    let config = tmp.path().join("config");
    let data = tmp.path().join("data");
    let cache = tmp.path().join("cache");
    fs::create_dir_all(&vault).unwrap();
    fs::create_dir_all(&config).unwrap();
    fs::create_dir_all(&data).unwrap();
    fs::create_dir_all(&cache).unwrap();
    fs::write(vault.join("Plan.md"), "# Roadmap\n\nAlpha beta gamma.\n").unwrap();
    let core = WorkspaceCore::in_directories_with_data(
        config.to_string_lossy().into_owned(),
        cache.to_string_lossy().into_owned(),
        data.to_string_lossy().into_owned(),
    )
    .unwrap();
    let store = HistoryStore::new(core.data_directory());
    let vault_str = fs::canonicalize(&vault)
        .unwrap()
        .to_string_lossy()
        .into_owned();
    (core, vault_str, store)
}

fn make_profiles() -> Vec<AgentProfile> {
    vec![
        AgentProfile {
            id: "claude".into(),
            name: "Claude Code".into(),
            command: "claude-agent-acp".into(),
            args: vec![],
            env: BTreeMap::new(),
            adapter: Some("acp".into()),
            ..Default::default()
        },
        AgentProfile {
            id: "codex".into(),
            name: "Codex CLI".into(),
            command: "codex".into(),
            args: vec![],
            env: BTreeMap::new(),
            adapter: Some("codex".into()),
            ..Default::default()
        },
    ]
}

#[allow(clippy::too_many_arguments)]
fn seed_session(
    core: &WorkspaceCore,
    store: &HistoryStore,
    vault: &str,
    adapter: &str,
    ext_id: &str,
    profile_id: &str,
    title: &str,
    target_state: &str,
    transcript_json: Option<serde_json::Value>,
) -> String {
    let rec = core.begin_agent_session(vault.to_string()).unwrap();
    let id = rec.id.clone();
    core.bind_agent_session_meta(
        id.clone(),
        adapter.to_string(),
        ext_id.to_string(),
        Some(profile_id.to_string()),
        Some(title.to_string()),
    )
    .unwrap();
    match target_state {
        "running" => {
            core.mark_agent_session(id.clone(), "running".into(), None)
                .unwrap();
        }
        "preparing" => {
            let meta_path = store.session_directory(&id).unwrap().join("session.json");
            let mut meta: serde_json::Value =
                serde_json::from_slice(&fs::read(&meta_path).unwrap()).unwrap();
            meta["state"] = serde_json::Value::String("preparing".into());
            fs::write(&meta_path, serde_json::to_vec_pretty(&meta).unwrap()).unwrap();
        }
        "exited" => {
            core.mark_agent_session(id.clone(), "running".into(), None)
                .unwrap();
            core.mark_agent_session(id.clone(), "exited".into(), Some(0))
                .unwrap();
        }
        "failed" => {
            core.mark_agent_session(id.clone(), "running".into(), None)
                .unwrap();
            core.mark_agent_session(id.clone(), "failed".into(), Some(1))
                .unwrap();
        }
        _ => {}
    }
    if let Some(val) = transcript_json {
        let dir = store.session_directory(&id).unwrap();
        fs::write(
            dir.join("transcript.json"),
            serde_json::to_vec_pretty(&val).unwrap(),
        )
        .unwrap();
    }
    id
}

fn collect_all_labels(widget: &gtk4::Widget) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(lbl) = widget.downcast_ref::<gtk4::Label>() {
        out.push(lbl.text().to_string());
    }
    let mut child = widget.first_child();
    while let Some(c) = child {
        out.extend(collect_all_labels(&c));
        child = c.next_sibling();
    }
    out
}

fn make_panel(
    win: &adw::ApplicationWindow,
    core: Arc<WorkspaceCore>,
    vault: &str,
) -> (AgentPanel, Rc<Cell<usize>>) {
    let dirty_count = Rc::new(Cell::new(0usize));
    let dirty_cb = Rc::clone(&dirty_count);
    let panel = AgentPanel::new();
    panel.set_callbacks(AgentPanelCallbacks {
        on_open_settings: Rc::new(|| {}),
        on_open_changes: Rc::new(|| {}),
        on_changes_dirty: Rc::new(move || dirty_cb.set(dirty_cb.get() + 1)),
        on_turn_settled: Rc::new(|| {}),
        on_toast: Rc::new(|_| {}),
        on_open_note: Rc::new(|_, _| {}),
        on_open_tag: Rc::new(|_| {}),
        on_open_external: Rc::new(|_| {}),
        on_export_diagram: Rc::new(|_, _| {}),
        on_query_active_note: Rc::new(|| None),
        on_query_active_selection: Rc::new(|| None),
        on_insert_reply: Rc::new(|_| {}),
    });
    panel.set_auto_preconnect_enabled(false);
    panel.set_vault_context(core, Some(vault.to_string()), None, None, BTreeMap::new());
    panel.set_profiles(make_profiles(), Some("claude".into()));
    let diagram_engine = DiagramEngine::new().unwrap();
    let math_service = Arc::new(MathRenderService::new());
    panel.set_render_services(
        diagram_engine,
        math_service,
        15.0,
        "monospace".into(),
        Some(win.upcast_ref()),
    );
    (panel, dirty_count)
}

fn run_with_app(app_id: &str, f: impl FnOnce(&adw::Application) + 'static) {
    let app = adw::Application::builder()
        .application_id(app_id)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    let f_cell = Rc::new(RefCell::new(Some(f)));
    let panic_slot: Rc<RefCell<Option<Box<dyn std::any::Any + Send>>>> =
        Rc::new(RefCell::new(None));
    let panic_cb = Rc::clone(&panic_slot);
    app.connect_activate(move |app| {
        let Some(f) = f_cell.borrow_mut().take() else {
            return;
        };
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            crate::platform::style::install_css();
            f(app);
        }));
        if let Err(payload) = res {
            *panic_cb.borrow_mut() = Some(payload);
        }
        app.quit();
    });
    app.run_with_args(&Vec::<String>::new());
    if let Some(payload) = panic_slot.borrow_mut().take() {
        std::panic::resume_unwind(payload);
    }
}

#[test]
fn l33b_search_filters_symlink_guard_and_non_recoverable_details() {
    run_on_gtk_test_thread(
        "l33b_search_filters_symlink_guard_and_non_recoverable_details",
        || {
            let _log_guard = GtkLogGuard::install();
            run_with_app("io.github.groundgrounder.Hortus.l33b.search", |app| {
                let tmp = tempfile::tempdir().unwrap();
                let (core, vault, store) = make_workspace(&tmp);

                // 1. ACP ended with Chinese + English transcript (Linux serde format)
                let id_acp = seed_session(
                    &core,
                    &store,
                    &vault,
                    "acp",
                    "acp-search-1",
                    "claude",
                    "Architecture Review",
                    "exited",
                    Some(json!({
                        "items": [
                            {"kind": "user", "text": "Please inspect Mermaid 布局算法 details"},
                            {"kind": "assistant", "text": "Found Sugiyama layering pass."}
                        ]
                    })),
                );

                // 2. Codex failed with Swift Codable format transcript
                let id_codex = seed_session(
                    &core,
                    &store,
                    &vault,
                    "codex",
                    "codex-fail-2",
                    "codex",
                    "Fix parser bug",
                    "failed",
                    Some(json!({
                        "items": [
                            {"user": {"_0": {"text": "Check Unicode CaseFold logic"}}},
                            {"assistant": {"_0": {"text": "Updated casefold helper."}}}
                        ]
                    })),
                );

                // 3. Running session
                let id_running = seed_session(
                    &core,
                    &store,
                    &vault,
                    "acp",
                    "acp-run-3",
                    "claude",
                    "Live refactor",
                    "running",
                    None,
                );

                // 4. Ended session whose snapshot directory is replaced by a symlink -> unusable
                let id_symlink = seed_session(
                    &core,
                    &store,
                    &vault,
                    "acp",
                    "acp-sym-4",
                    "claude",
                    "Broken snapshot",
                    "exited",
                    None,
                );
                let sym_snap = store
                    .session_directory(&id_symlink)
                    .unwrap()
                    .join("snapshot");
                let external_target = tmp.path().join("outside-snap");
                fs::create_dir_all(&external_target).unwrap();
                let _ = fs::remove_dir_all(&sym_snap);
                std::os::unix::fs::symlink(&external_target, &sym_snap).unwrap();

                let win = adw::ApplicationWindow::builder()
                    .application(app)
                    .default_width(600)
                    .default_height(500)
                    .build();
                let (panel, _dirty) = make_panel(&win, core.clone(), &vault);
                win.set_content(Some(panel.root()));
                win.present();
                pump_ms(80);

                let pop = panel.history_popover().clone();
                pop.reload();
                assert!(pump_until(3000, || !pop.is_loading() && pop.items().len() == 4));

                // Check symlink broken snapshot is NOT marked recoverable
                let sym_item = pop
                    .items()
                    .into_iter()
                    .find(|it| it.detail.base.id == id_symlink)
                    .expect("symlink item present");
                assert!(!sym_item.has_usable_snapshot);
                assert!(!is_history_item_recoverable(&sym_item));

                // Clicking non-recoverable item toggles inline details without crashing
                pop.click_primary_for_test(&id_symlink);
                assert_eq!(
                    pop.expanded_session_id_for_test().as_deref(),
                    Some(id_symlink.as_str())
                );
                let labels = collect_all_labels(pop.list_box().upcast_ref());
                assert!(
                    labels
                        .iter()
                        .any(|l| l.contains(tr(Key::AgentHistoryCannotResume)))
                );
                assert!(
                    labels
                        .iter()
                        .any(|l| l.contains(tr(Key::AgentHistoryNoSnapshot)))
                );
                pop.click_primary_for_test(&id_symlink);
                assert_eq!(pop.expanded_session_id_for_test(), None);

                // Decimal KB/MB formatting check in rendered UI
                for label in &labels {
                    assert!(
                        !label.contains("KiB") && !label.contains("MiB"),
                        "forbidden binary unit in {label}"
                    );
                }
                assert_eq!(format_history_bytes(1_500), "1.5 KB");

                // Keyword search: English case-insensitive matching transcript body
                pop.set_search_query_for_test("sUgIyAmA", 0);
                assert!(pump_until(3000, || {
                    !pop.is_loading()
                        && pop.items().len() == 1
                        && pop.items()[0].detail.base.id == id_acp
                }));
                let matched = &pop.items()[0];
                assert!(!matched.matched_in_title);
                assert!(
                    matched
                        .matched_snippet
                        .as_deref()
                        .is_some_and(|s| s.contains("Sugiyama"))
                );

                // Keyword search: Chinese transcript body match
                pop.set_search_query_for_test("布局算法", 0);
                assert!(pump_until(3000, || {
                    !pop.is_loading()
                        && pop.items().len() == 1
                        && pop.items()[0].detail.base.id == id_acp
                }));

                // Keyword search: Swift Codable transcript format match
                pop.set_search_query_for_test("casefold", 0);
                assert!(pump_until(3000, || {
                    !pop.is_loading()
                        && pop.items().len() == 1
                        && pop.items()[0].detail.base.id == id_codex
                }));

                // No-match empty state + Clear Filters reset
                pop.set_search_query_for_test("no-such-needle-xyz", 0);
                assert!(pump_until(3000, || !pop.is_loading() && pop.items().is_empty()));
                let empty_labels = collect_all_labels(pop.list_box().upcast_ref());
                assert!(
                    empty_labels
                        .iter()
                        .any(|l| l == tr(Key::AgentHistoryNoMatching))
                );
                pop.clear_filters();
                assert!(pump_until(3000, || !pop.is_loading() && pop.items().len() == 4));

                // Adapter filter: codex
                pop.set_adapter_filter_for_test(Some("codex"));
                assert!(pump_until(3000, || {
                    !pop.is_loading()
                        && pop.items().len() == 1
                        && pop.items()[0].detail.base.id == id_codex
                }));
                pop.clear_filters();
                assert!(pump_until(3000, || !pop.is_loading() && pop.items().len() == 4));

                // 5 state filter buckets
                pop.set_state_filter_for_test(HistoryStateFilter::Running);
                assert!(pump_until(3000, || {
                    !pop.is_loading()
                        && pop.items().len() == 1
                        && pop.items()[0].detail.base.id == id_running
                }));
                pop.set_state_filter_for_test(HistoryStateFilter::Failed);
                assert!(pump_until(3000, || {
                    !pop.is_loading()
                        && pop.items().len() == 1
                        && pop.items()[0].detail.base.id == id_codex
                }));
                pop.set_state_filter_for_test(HistoryStateFilter::Ended);
                assert!(pump_until(3000, || !pop.is_loading() && pop.items().len() == 2));
                pop.set_state_filter_for_test(HistoryStateFilter::Recoverable);
                assert!(pump_until(3000, || {
                    !pop.is_loading()
                        && pop.items().iter().all(is_history_item_recoverable)
                        && !pop.items().iter().any(|it| it.detail.base.id == id_symlink)
                }));

                panel.teardown();
                win.close();
                pump_ms(60);
            });
        },
    );
}

#[test]
fn l33b_rename_active_guard_single_delete_cleanup_and_panel_sync() {
    run_on_gtk_test_thread(
        "l33b_rename_active_guard_single_delete_cleanup_and_panel_sync",
        || {
            let _log_guard = GtkLogGuard::install();
            run_with_app("io.github.groundgrounder.Hortus.l33b.manage", |app| {
                let tmp = tempfile::tempdir().unwrap();
                let (core, vault, store) = make_workspace(&tmp);

                let id_ended_snap = seed_session(
                    &core,
                    &store,
                    &vault,
                    "acp",
                    "acp-end-1",
                    "claude",
                    "Old Title",
                    "exited",
                    None,
                );
                let id_ended_plain = seed_session(
                    &core,
                    &store,
                    &vault,
                    "codex",
                    "codex-end-2",
                    "codex",
                    "No Snap Session",
                    "exited",
                    None,
                );
                let snap_dir = store.session_directory(&id_ended_snap).unwrap();
                let plain_dir = store.session_directory(&id_ended_plain).unwrap();

                // Remove snapshot from id_ended_plain to verify no-snapshot warning copy
                let _ = fs::remove_dir_all(plain_dir.join("snapshot"));

                let id_running = seed_session(
                    &core,
                    &store,
                    &vault,
                    "acp",
                    "acp-run-3",
                    "claude",
                    "Active Session",
                    "running",
                    None,
                );
                let id_preparing = seed_session(
                    &core,
                    &store,
                    &vault,
                    "acp",
                    "acp-prep-4",
                    "claude",
                    "Prep Session",
                    "preparing",
                    None,
                );
                let running_dir = store.session_directory(&id_running).unwrap();
                let prep_dir = store.session_directory(&id_preparing).unwrap();

                let win = adw::ApplicationWindow::builder()
                    .application(app)
                    .default_width(640)
                    .default_height(520)
                    .build();
                let (panel, dirty_count) = make_panel(&win, core.clone(), &vault);
                win.set_content(Some(panel.root()));
                win.present();
                pump_ms(80);

                let pop: HistoryPopover = panel.history_popover().clone();
                // Bind ended session as currently displayed in panel
                panel.bind_session_for_test(
                    &id_ended_snap,
                    Some("Old Title"),
                    PanelSessionPhase::Exited,
                );

                pop.reload();
                assert!(pump_until(3000, || !pop.is_loading() && pop.items().len() == 4));

                // 1. Inline rename rejects blank/whitespace with history.invalid_title
                pop.begin_rename_for_test(&id_ended_snap);
                pop.set_rename_draft_for_test("   ");
                pop.commit_rename_for_test(&id_ended_snap);
                assert_eq!(
                    pop.rename_error_for_test().as_deref(),
                    Some(tr(Key::AgentHistoryTitleRequired))
                );

                // 2. Valid rename persists to disk and updates AgentPanel current title
                pop.set_rename_draft_for_test("Renamed Plan Session");
                pop.commit_rename_for_test(&id_ended_snap);
                assert!(pump_until(3000, || {
                    !pop.is_busy()
                        && !pop.is_loading()
                        && panel.active_session_title_for_test().as_deref()
                            == Some("Renamed Plan Session")
                }));
                assert_eq!(
                    store.record(&id_ended_snap).unwrap().title.as_deref(),
                    Some("Renamed Plan Session")
                );

                // 3. Active session delete guard (running / preparing / busy panel session)
                let items = pop.items();
                let run_item = items
                    .iter()
                    .find(|it| it.detail.base.id == id_running)
                    .unwrap();
                let prep_item = items
                    .iter()
                    .find(|it| it.detail.base.id == id_preparing)
                    .unwrap();
                assert!(!can_delete_history_item(run_item, None));
                assert!(!can_delete_history_item(prep_item, None));
                assert!(!pop.request_delete_item(run_item.clone()));
                assert_eq!(
                    pop.banner_text().as_deref(),
                    Some(tr(Key::AgentHistoryActive))
                );
                assert!(running_dir.exists());

                // Panel-busy guard even if disk state is exited
                let snap_item = items
                    .iter()
                    .find(|it| it.detail.base.id == id_ended_snap)
                    .unwrap();
                assert!(!can_delete_history_item(snap_item, Some(&id_ended_snap)));

                // 4. Snapshot delete confirmation copy (cancel keeps disk, confirm deletes + resets panel + refreshes Changes)
                let snap_conf = build_delete_confirmation(snap_item, None, Lang::ZhHans).unwrap();
                assert!(snap_conf.has_usable_snapshot);
                assert!(snap_conf.message.contains("快照"));
                assert!(snap_conf.message.contains("无法再恢复"));
                assert!(
                    snap_conf
                        .message
                        .contains(&format_history_bytes(snap_item.snapshot_bytes))
                );
                assert!(
                    snap_conf
                        .message
                        .contains(&format_history_bytes(snap_item.disk_bytes))
                );

                let plain_item = items
                    .iter()
                    .find(|it| it.detail.base.id == id_ended_plain)
                    .unwrap();
                let plain_conf = build_delete_confirmation(plain_item, None, Lang::ZhHans).unwrap();
                assert!(!plain_conf.has_usable_snapshot);
                assert!(plain_conf.message.contains("不会修改你的文件夹内容"));

                // Present real AlertDialog and cancel -> session remains
                assert!(pop.request_delete_item(snap_item.clone()));
                assert!(pop.has_active_dialog_for_test());
                pump_ms(120);
                if let Some(dlg) = win
                    .visible_dialog()
                    .and_then(|d| d.downcast::<adw::AlertDialog>().ok())
                {
                    dlg.force_close();
                }
                pump_ms(80);
                assert!(snap_dir.exists());

                // Confirm single delete -> disk gone, panel reset to Idle, Changes notified
                let dirty_before = dirty_count.get();
                pop.confirm_delete_for_test(snap_conf);
                assert!(pump_until(3000, || {
                    !pop.is_busy() && !snap_dir.exists()
                }));
                assert_eq!(panel.phase(), PanelSessionPhase::Idle);
                assert_eq!(panel.active_local_session_id_for_test(), None);
                assert_eq!(panel.active_session_title_for_test(), None);
                assert!(dirty_count.get() > dirty_before);

                // 5. Batch cleanup preview & confirm (keeps running/preparing, deletes ended)
                let preview = core
                    .preview_cleanup_ended_agent_sessions(Some(vault.clone()), vec![])
                    .unwrap();
                assert_eq!(preview.session_count, 1);
                assert_eq!(preview.session_ids, vec![id_ended_plain.clone()]);
                assert!(preview.skipped_active_count >= 2);
                let cleanup_conf = build_cleanup_confirmation(preview, current_lang()).unwrap();
                let dirty_before_cleanup = dirty_count.get();
                pop.execute_cleanup_for_test(cleanup_conf);
                assert!(pump_until(3000, || {
                    !pop.is_busy() && !plain_dir.exists()
                }));
                assert!(running_dir.exists());
                assert!(prep_dir.exists());
                assert!(dirty_count.get() > dirty_before_cleanup);

                // Empty cleanup preview shows notice without dialog
                pop.request_cleanup_ended();
                assert!(pump_until(3000, || {
                    !pop.is_busy()
                        && pop.banner_text().as_deref() == Some(tr(Key::AgentHistoryNoCleanup))
                }));
                assert!(!pop.has_active_dialog_for_test());

                // Zero Rc leak on teardown
                let weak_panel = panel.downgrade();
                panel.teardown();
                win.close();
                drop(pop);
                drop(panel);
                pump_ms(120);
                assert_eq!(weak_panel.strong_count(), 0);
            });
        },
    );
}

#[test]
fn l33b_capture_visual_evidence_when_env_set() {
    let Ok(out_dir_raw) = std::env::var("HORTUS_L33B_EVIDENCE_DIR") else {
        return;
    };
    let out_dir = std::path::PathBuf::from(out_dir_raw);
    run_on_gtk_test_thread("l33b_capture_visual_evidence_when_env_set", move || {
        let _log_guard = GtkLogGuard::install();
        run_with_app(
            "io.github.groundgrounder.Hortus.l33b.evidence",
            move |app| {
                let tmp = tempfile::tempdir().unwrap();
                let (core, vault, store) = make_workspace(&tmp);

                let id_hit = seed_session(
                    &core,
                    &store,
                    &vault,
                    "acp",
                    "acp-visual-1",
                    "claude",
                    "Mermaid layout polish",
                    "exited",
                    Some(json!({
                        "items": [
                            {"kind": "user", "text": "Refine Mermaid Sugiyama spacing and edge routing"},
                            {"kind": "assistant", "text": "Adjusted Sugiyama rank gap and orthogonal label padding."}
                        ]
                    })),
                );
                seed_session(
                    &core,
                    &store,
                    &vault,
                    "codex",
                    "codex-visual-2",
                    "codex",
                    "History search indexing",
                    "exited",
                    Some(json!({
                        "items": [
                            {"kind": "user", "text": "Optimize Sugiyama search snippet extraction"},
                            {"kind": "assistant", "text": "Added Unicode casefold snippet truncation."}
                        ]
                    })),
                );
                seed_session(
                    &core,
                    &store,
                    &vault,
                    "acp",
                    "acp-visual-3",
                    "claude",
                    "Active drafting session",
                    "running",
                    Some(json!({
                        "items": [
                            {"kind": "user", "text": "Draft release notes for Sugiyama update"}
                        ]
                    })),
                );

                let style_mgr = adw::StyleManager::default();
                style_mgr.set_color_scheme(adw::ColorScheme::ForceLight);

                let win = adw::ApplicationWindow::builder()
                    .application(app)
                    .default_width(520)
                    .default_height(560)
                    .title("Hortus")
                    .build();
                let (panel, _dirty) = make_panel(&win, core.clone(), &vault);
                panel.bind_session_for_test(
                    &id_hit,
                    Some("Mermaid layout polish"),
                    PanelSessionPhase::Exited,
                );
                win.set_content(Some(panel.root()));
                win.present();
                pump_ms(220);

                let pop = panel.history_popover().clone();
                pop.reload();
                assert!(
                    pump_until(3000, || !pop.is_loading() && pop.items().len() == 3),
                    "expected 3 seeded history items, got {} (loading={}, banner={:?})",
                    pop.items().len(),
                    pop.is_loading(),
                    pop.banner_text()
                );
                panel.history_button().popup();
                assert!(
                    pump_until(3000, || !pop.is_loading() && pop.items().len() == 3),
                    "expected 3 items after popup, got {}",
                    pop.items().len()
                );
                pop.set_search_query_for_test("Sugiyama", 0);
                assert!(
                    pump_until(3000, || !pop.is_loading() && pop.items().len() == 3),
                    "expected 3 Sugiyama hits, got {}",
                    pop.items().len()
                );
                pump_ms(320);

                let overlay = Some((panel.history_button(), pop.popover()));
                capture_window_png(
                    &win,
                    overlay,
                    &out_dir.join("agent-history-search-light.png"),
                )
                .expect("capture light search");

                // Dark mode
                style_mgr.set_color_scheme(adw::ColorScheme::ForceDark);
                pump_ms(320);
                capture_window_png(
                    &win,
                    overlay,
                    &out_dir.join("agent-history-search-dark.png"),
                )
                .expect("capture dark search");

                // Light mode: snapshot delete confirmation AlertDialog
                style_mgr.set_color_scheme(adw::ColorScheme::ForceLight);
                let target = pop
                    .items()
                    .into_iter()
                    .find(|it| it.detail.base.id == id_hit)
                    .expect("target session");
                assert!(pop.request_delete_item(target));
                pump_ms(320);
                capture_window_png(
                    &win,
                    None,
                    &out_dir.join("agent-history-delete-confirm-light.png"),
                )
                .expect("capture delete confirm dialog");

                let _ = tr_for(Lang::En, Key::AgentHistoryDeleteHeading);
                panel.teardown();
                win.close();
                pump_ms(120);
            },
        );
    });
}

fn capture_window_png(
    window: &adw::ApplicationWindow,
    popover_overlay: Option<(&gtk4::MenuButton, &gtk4::Popover)>,
    output_path: &Path,
) -> Result<(), String> {
    for _ in 0..30 {
        let width = window.width().max(1);
        let height = window.height().max(1);
        let paintable = gtk4::WidgetPaintable::new(Some(window));
        let snapshot = gtk4::Snapshot::new();
        paintable.snapshot(&snapshot, f64::from(width), f64::from(height));
        if let Some((anchor_btn, pop)) = popover_overlay {
            let pop_w = pop.width().max(1) as f32;
            let pop_h = pop.height().max(1) as f32;
            if pop.is_visible()
                && pop_w > 1.0
                && pop_h > 1.0
                && let Some(bounds) = anchor_btn.compute_bounds(window)
            {
                let x = (bounds.x() + bounds.width() - pop_w)
                    .clamp(8.0, (width as f32 - pop_w - 8.0).max(8.0));
                let y = (bounds.y() + bounds.height() + 4.0)
                    .clamp(8.0, (height as f32 - pop_h - 8.0).max(8.0));
                snapshot.save();
                snapshot.translate(&gtk4::graphene::Point::new(x, y));
                let pop_paintable = gtk4::WidgetPaintable::new(Some(pop));
                pop_paintable.snapshot(&snapshot, f64::from(pop_w), f64::from(pop_h));
                snapshot.restore();
            }
        }
        let Some(node) = snapshot.to_node() else {
            pump_ms(60);
            continue;
        };
        let Some(renderer) = gtk4::prelude::NativeExt::renderer(window) else {
            pump_ms(60);
            continue;
        };
        let bounds = gtk4::graphene::Rect::new(0.0, 0.0, width as f32, height as f32);
        let texture = renderer.render_texture(&node, Some(&bounds));
        if let Some(parent) = output_path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        texture
            .save_to_png(output_path)
            .map_err(|e| format!("save_to_png failed: {e}"))?;
        return Ok(());
    }
    Err("failed to capture window PNG".into())
}
