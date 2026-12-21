// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! L3 端到端自动化验证：统一单层三区工具标签栏、`+` 与右键/中键关闭及无损跨区迁移、
//! VTE4 终端安全发送、Agent 快照闸门与三级回滚、设置热重载、多窗口实时同步与会话恢复。

use crate::automation::driver::{capture_widget_png, wait_for};
use crate::core::{CliOptions, PanelRegion, StaticToolKind};
use crate::dock::DockTabId;
use crate::services::AppServices;
use crate::settings::SettingsPage;
use crate::terminal::process::is_pid_alive;
use crate::window::commands::WindowCommand;
use crate::window::session::{launch_initial_windows, parse_restorable_entries};
use crate::window::shell::{HortusWindow, WindowInner};
use crate::window::state::RestoredTabsOverride;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_ffi::EditableConfigInputInfo;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::io::Cursor;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

fn render_window_texture(win: &adw::ApplicationWindow) -> Result<gtk4::gdk::Texture, String> {
    let width = win.width().max(1);
    let height = win.height().max(1);
    let paintable = gtk4::WidgetPaintable::new(Some(win));
    let snapshot = gtk4::Snapshot::new();
    paintable.snapshot(&snapshot, f64::from(width), f64::from(height));
    let node = snapshot
        .to_node()
        .ok_or_else(|| "窗口渲染节点为空".to_string())?;
    let renderer = gtk4::prelude::NativeExt::renderer(win)
        .ok_or_else(|| "窗口 GskRenderer 不可用".to_string())?;
    let bounds = gtk4::graphene::Rect::new(0.0, 0.0, width as f32, height as f32);
    Ok(renderer.render_texture(&node, Some(&bounds)))
}

fn capture_dual_window_png(
    win1: &adw::ApplicationWindow,
    win2: &adw::ApplicationWindow,
    out: &Path,
) -> Result<(), String> {
    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tex1 = render_window_texture(win1)?;
    let tex2 = render_window_texture(win2)?;
    let bytes1 = tex1.save_to_png_bytes();
    let bytes2 = tex2.save_to_png_bytes();
    let mut cur1 = Cursor::new(bytes1.as_ref());
    let mut cur2 = Cursor::new(bytes2.as_ref());
    let surf1 = gtk4::cairo::ImageSurface::create_from_png(&mut cur1)
        .map_err(|e| format!("读取窗口 1 PNG 失败：{e}"))?;
    let surf2 = gtk4::cairo::ImageSurface::create_from_png(&mut cur2)
        .map_err(|e| format!("读取窗口 2 PNG 失败：{e}"))?;
    let gap = 16;
    let total_w = surf1.width() + gap + surf2.width();
    let total_h = surf1.height().max(surf2.height());
    let canvas = gtk4::cairo::ImageSurface::create(gtk4::cairo::Format::ARgb32, total_w, total_h)
        .map_err(|e| format!("创建合成画布失败：{e}"))?;
    {
        let cr = gtk4::cairo::Context::new(&canvas).map_err(|e| e.to_string())?;
        cr.set_source_rgb(0.11, 0.12, 0.14);
        let _ = cr.paint();
        let _ = cr.set_source_surface(&surf1, 0.0, 0.0);
        let _ = cr.paint();
        let _ = cr.set_source_surface(&surf2, f64::from(surf1.width() + gap), 0.0);
        let _ = cr.paint();
    }
    let mut file = std::fs::File::create(out).map_err(|e| e.to_string())?;
    canvas
        .write_to_png(&mut file)
        .map_err(|e| format!("写出双窗口 PNG 失败：{e}"))?;
    Ok(())
}

fn capture_window_with_menu_button_popover(
    win: &adw::ApplicationWindow,
    btn: &gtk4::MenuButton,
    out: &Path,
) -> Result<(), String> {
    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tex_win = render_window_texture(win)?;
    let bytes_win = tex_win.save_to_png_bytes();
    let mut cur_win = Cursor::new(bytes_win.as_ref());
    let surf_win = gtk4::cairo::ImageSurface::create_from_png(&mut cur_win)
        .map_err(|e| format!("读取窗口 PNG 失败：{e}"))?;
    let win_w = surf_win.width();
    let win_h = surf_win.height();
    let canvas = gtk4::cairo::ImageSurface::create(gtk4::cairo::Format::ARgb32, win_w, win_h)
        .map_err(|e| format!("创建合成画布失败：{e}"))?;
    {
        let cr = gtk4::cairo::Context::new(&canvas).map_err(|e| e.to_string())?;
        let _ = cr.set_source_surface(&surf_win, 0.0, 0.0);
        let _ = cr.paint();

        if let Some(popover) = btn.popover()
            && popover.is_visible()
            && let Some(renderer) = gtk4::prelude::NativeExt::renderer(&popover)
        {
            let pw = popover.width().max(1);
            let ph = popover.height().max(1);
            let paint = gtk4::WidgetPaintable::new(Some(&popover));
            let snap = gtk4::Snapshot::new();
            paint.snapshot(&snap, f64::from(pw), f64::from(ph));
            if let Some(node) = snap.to_node() {
                let bounds = gtk4::graphene::Rect::new(0.0, 0.0, pw as f32, ph as f32);
                let ptex = renderer.render_texture(&node, Some(&bounds));
                let pbytes = ptex.save_to_png_bytes();
                let mut pcur = Cursor::new(pbytes.as_ref());
                if let Ok(psurf) = gtk4::cairo::ImageSurface::create_from_png(&mut pcur)
                    && let Some(rect) = btn.compute_bounds(win)
                {
                    let px = (f64::from(rect.x() + rect.width()) - f64::from(pw))
                        .clamp(8.0, f64::from(win_w - pw - 8).max(8.0));
                    let py = f64::from(rect.y() + rect.height())
                        .clamp(8.0, f64::from(win_h - ph - 8).max(8.0));
                    let _ = cr.set_source_surface(&psurf, px, py);
                    let _ = cr.paint();
                }
            }
        }
    }
    let mut file = std::fs::File::create(out).map_err(|e| e.to_string())?;
    canvas
        .write_to_png(&mut file)
        .map_err(|e| format!("写出带菜单 PNG 失败：{e}"))?;
    Ok(())
}

fn lexically_normalize(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Prefix(p) => normalized.push(p.as_os_str()),
            Component::RootDir => normalized.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            Component::Normal(part) => normalized.push(part),
        }
    }
    normalized
}

fn resolve_canonical_or_ancestor(path: &Path) -> PathBuf {
    let normalized = lexically_normalize(path);
    if let Ok(canon) = std::fs::canonicalize(&normalized) {
        return canon;
    }
    let mut existing = normalized.as_path();
    let mut suffix: Vec<std::ffi::OsString> = Vec::new();
    while !existing.exists() {
        let Some(name) = existing.file_name() else {
            return normalized;
        };
        suffix.push(name.to_os_string());
        let Some(parent) = existing.parent() else {
            return normalized;
        };
        existing = parent;
    }
    let mut resolved = std::fs::canonicalize(existing).unwrap_or_else(|_| existing.to_path_buf());
    for part in suffix.into_iter().rev() {
        resolved.push(part);
    }
    resolved
}

fn is_strict_descendant(path: &Path, root: &Path) -> bool {
    path != root && path.starts_with(root)
}

fn validate_path_in_sandbox(
    label: &str,
    raw: &Path,
    sandbox_roots: &[PathBuf],
    home: Option<&Path>,
) -> Result<PathBuf, String> {
    if raw.as_os_str().is_empty() {
        return Err(format!("{label} is empty"));
    }
    if !raw.is_absolute() {
        return Err(format!(
            "{label} must be an absolute path: {}",
            raw.display()
        ));
    }
    let resolved = resolve_canonical_or_ancestor(raw);
    if sandbox_roots.contains(&resolved) {
        return Err(format!(
            "{label} ({}) must be a dedicated subdirectory, not the temp root itself",
            resolved.display()
        ));
    }
    let matched_root = sandbox_roots
        .iter()
        .find(|root| is_strict_descendant(&resolved, root));
    let Some(sandbox_root) = matched_root else {
        let roots_desc: Vec<String> = sandbox_roots
            .iter()
            .map(|r| r.display().to_string())
            .collect();
        return Err(format!(
            "{label} ({}) must be a dedicated subdirectory under a temp sandbox ({})",
            resolved.display(),
            roots_desc.join(", ")
        ));
    };
    if let Some(home_dir) = home {
        for forbidden_rel in [".config", ".cache", ".local/share", ".local/state"] {
            let forbidden = resolve_canonical_or_ancestor(&home_dir.join(forbidden_rel));
            if resolved == forbidden || resolved.starts_with(&forbidden) {
                return Err(format!(
                    "{label} ({}) points inside user default directory {}",
                    resolved.display(),
                    forbidden.display()
                ));
            }
        }
        // Unless the temp sandbox itself sits inside HOME (e.g. Nix sandbox HOME=$TMPDIR),
        // forbid any path under HOME (including real home or simulated fake-home roots).
        if !sandbox_root.starts_with(home_dir)
            && (resolved == home_dir || resolved.starts_with(home_dir))
        {
            return Err(format!(
                "{label} ({}) must not reside inside HOME ({})",
                resolved.display(),
                home_dir.display()
            ));
        }
    }
    Ok(resolved)
}

fn build_sandbox_context(
    lookup_env: &impl Fn(&str) -> Option<PathBuf>,
    system_temp_dir: &Path,
) -> (Vec<PathBuf>, Option<PathBuf>) {
    let mut sandbox_roots = vec![resolve_canonical_or_ancestor(system_temp_dir)];
    let tmp_literal = resolve_canonical_or_ancestor(Path::new("/tmp"));
    if !sandbox_roots.contains(&tmp_literal) {
        sandbox_roots.push(tmp_literal);
    }
    if let Some(tmpdir) = lookup_env("TMPDIR").filter(|p| p.is_absolute()) {
        let resolved_tmp = resolve_canonical_or_ancestor(&tmpdir);
        if !sandbox_roots.contains(&resolved_tmp) {
            sandbox_roots.push(resolved_tmp);
        }
    }
    let home = lookup_env("HOME")
        .filter(|p| !p.as_os_str().is_empty() && p.is_absolute())
        .map(|p| resolve_canonical_or_ancestor(&p));
    (sandbox_roots, home)
}

pub(crate) fn validate_automation_isolation_with(
    lookup_env: impl Fn(&str) -> Option<PathBuf>,
    system_temp_dir: &Path,
    vault_paths: &[&Path],
) -> Result<(), String> {
    let (sandbox_roots, home) = build_sandbox_context(&lookup_env, system_temp_dir);

    for key in ["HORTUS_CONFIG_DIR", "HORTUS_CACHE_DIR", "HORTUS_DATA_DIR"] {
        let Some(val) = lookup_env(key).filter(|p| !p.as_os_str().is_empty()) else {
            return Err(format!(
                "{key} must be explicitly set to an isolated temporary directory"
            ));
        };
        validate_path_in_sandbox(key, &val, &sandbox_roots, home.as_deref())?;
    }

    for (idx, vault) in vault_paths.iter().enumerate() {
        let label = if idx == 0 {
            "vault".to_string()
        } else {
            format!("vault{}", idx + 1)
        };
        validate_path_in_sandbox(&label, vault, &sandbox_roots, home.as_deref())?;
    }

    Ok(())
}

fn read_session_vault_paths_readonly(cache_dir: &Path) -> Vec<PathBuf> {
    let store = hortus_config::Store {
        directories: hortus_config::Directories {
            config: cache_dir.to_path_buf(),
            cache: cache_dir.to_path_buf(),
            data: cache_dir.to_path_buf(),
        },
    };
    let Ok(state) = store.session() else {
        return Vec::new();
    };
    state
        .windows
        .unwrap_or_default()
        .into_iter()
        .filter(|entry| !entry.path.is_empty())
        .map(|entry| PathBuf::from(entry.path))
        .collect()
}

pub(crate) fn validate_restore_session_isolation_with(
    lookup_env: impl Fn(&str) -> Option<PathBuf>,
    system_temp_dir: &Path,
    extra_vaults: &[&Path],
) -> Result<(), String> {
    validate_automation_isolation_with(&lookup_env, system_temp_dir, extra_vaults)?;
    let (sandbox_roots, home) = build_sandbox_context(&lookup_env, system_temp_dir);
    let Some(cache_dir) = lookup_env("HORTUS_CACHE_DIR").filter(|p| !p.as_os_str().is_empty())
    else {
        return Err(
            "HORTUS_CACHE_DIR must be explicitly set to an isolated temporary directory"
                .to_string(),
        );
    };
    let session_vaults = read_session_vault_paths_readonly(&cache_dir);
    for (idx, vault_path) in session_vaults.iter().enumerate() {
        let label = format!("session.windows[{idx}].path");
        validate_path_in_sandbox(&label, vault_path, &sandbox_roots, home.as_deref())?;
    }
    Ok(())
}

pub(crate) fn preflight_cli_isolation_with(
    opts: &CliOptions,
    lookup_env: impl Fn(&str) -> Option<PathBuf>,
    system_temp_dir: &Path,
) -> Result<(), String> {
    if opts.terminal_agent_json.is_some() {
        let Some(ref primary_vault) = opts.vault else {
            return Err(
                "refusing --terminal-agent-json without an isolated --vault directory".to_string(),
            );
        };
        let mut vaults: Vec<&Path> = vec![primary_vault.as_path()];
        if let Some(ref v2) = opts.terminal_agent_vault2 {
            vaults.push(v2.as_path());
        }
        validate_automation_isolation_with(&lookup_env, system_temp_dir, &vaults).map_err(
            |err| format!("refusing --terminal-agent-json outside isolated sandbox: {err}"),
        )?;
    } else if let Some(ref v2) = opts.terminal_agent_vault2 {
        let mut vaults: Vec<&Path> = Vec::new();
        if let Some(ref v1) = opts.vault {
            vaults.push(v1.as_path());
        }
        vaults.push(v2.as_path());
        validate_automation_isolation_with(&lookup_env, system_temp_dir, &vaults).map_err(
            |err| format!("refusing --terminal-agent-vault2 outside isolated sandbox: {err}"),
        )?;
    }

    if opts.restore_session_json.is_some() {
        let mut extra_vaults: Vec<&Path> = Vec::new();
        if let Some(ref v1) = opts.vault {
            extra_vaults.push(v1.as_path());
        }
        validate_restore_session_isolation_with(&lookup_env, system_temp_dir, &extra_vaults)
            .map_err(|err| {
                format!("refusing --restore-session-json outside isolated sandbox: {err}")
            })?;
    }

    Ok(())
}

fn env_path_lookup(key: &str) -> Option<PathBuf> {
    std::env::var_os(key)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

pub fn preflight_cli_isolation(opts: &CliOptions) -> Result<(), String> {
    preflight_cli_isolation_with(opts, env_path_lookup, &std::env::temp_dir())
}

fn validate_terminal_agent_isolation(vault_paths: &[&Path]) -> Result<(), String> {
    validate_automation_isolation_with(env_path_lookup, &std::env::temp_dir(), vault_paths)
}

fn validate_restore_session_isolation(extra_vaults: &[&Path]) -> Result<(), String> {
    validate_restore_session_isolation_with(env_path_lookup, &std::env::temp_dir(), extra_vaults)
}

pub fn execute_terminal_agent_checks(
    win: &Rc<WindowInner>,
    json_path: PathBuf,
    media_dir: Option<PathBuf>,
    vault2_opt: Option<PathBuf>,
) {
    crate::services::ui_prefs::mark_process_automation_mode();
    let primary_vault = win
        .state
        .borrow()
        .vault_root()
        .map(PathBuf::from)
        .or_else(|| win.options.vault.clone());
    let Some(primary_vault) = primary_vault else {
        eprintln!(
            "hortus-gtk: refusing --terminal-agent-json without an isolated --vault directory"
        );
        std::process::exit(2);
    };
    let mut vaults: Vec<&Path> = vec![primary_vault.as_path()];
    if let Some(ref v2) = vault2_opt {
        vaults.push(v2.as_path());
    }
    if let Err(err) = validate_terminal_agent_isolation(&vaults) {
        eprintln!("hortus-gtk: refusing --terminal-agent-json outside isolated sandbox: {err}");
        std::process::exit(2);
    }

    let win = Rc::clone(win);
    glib::MainContext::default().spawn_local(async move {
        let result = run_suite(&win, media_dir.as_deref(), vault2_opt.as_deref()).await;
        if let Some(parent) = json_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let body = serde_json::to_string_pretty(&result).unwrap_or_else(|_| "{}".into());
        let _ = std::fs::write(&json_path, body);
        win.close_now_clean();
    });
}

#[allow(clippy::too_many_lines)]
async fn run_suite(
    win: &Rc<WindowInner>,
    media_dir: Option<&Path>,
    vault2_opt: Option<&Path>,
) -> serde_json::Value {
    let ready = wait_for(5000, || {
        let st = win.state.borrow();
        st.services.is_some() && st.vault_ctx.is_some() && st.scan_complete
    })
    .await;
    if !ready {
        return serde_json::json!({ "ok": false, "error": "services_or_vault_timeout" });
    }

    let (services, vault_root, temp_dir) = {
        let st = win.state.borrow();
        (
            st.services.clone().unwrap(),
            st.vault_root().unwrap_or_default(),
            st.temp_dir.clone(),
        )
    };
    let vault_path = PathBuf::from(&vault_root);

    // -------------------------------------------------------------------------
    // Part 0 (L3b D1/D2/D3): 单层工具标签栏结构、+ 添加、× 关闭、自动收起与布局持久化
    // -------------------------------------------------------------------------
    let single_bar_left = win
        .panels()
        .tool_dock
        .region_visible_tab_bars(PanelRegion::Left)
        == 1;
    let single_bar_right = win
        .panels()
        .tool_dock
        .region_visible_tab_bars(PanelRegion::Right)
        == 1;
    let all_regions_have_add = PanelRegion::ALL
        .iter()
        .all(|r| win.panels().tool_dock.region_has_add_button(*r));
    let sidebar_max_480_ok = (win.left_split.max_sidebar_width() - 480.0).abs() < 0.1
        && (win.right_split.max_sidebar_width() - 480.0).abs() < 0.1
        && (win.left_split.min_sidebar_width() - 180.0).abs() < 0.1
        && (win.right_split.min_sidebar_width() - 180.0).abs() < 0.1;

    // -------------------------------------------------------------------------
    // Part 1: VTE4 原生终端 + 右侧停靠 + 跨左右区无损迁移 + 发送安全 + 退出/回收
    // -------------------------------------------------------------------------
    win.open_note_at("alpha.md", None);
    let alpha_loaded = wait_for(4000, || {
        win.state
            .borrow()
            .tabs
            .get("alpha.md")
            .is_some_and(|t| t.source_loaded && t.reading_loaded)
    })
    .await;

    win.panels()
        .terminal_host
        .open_shell_in_region(PanelRegion::Right);
    let shell_ready = wait_for(4000, || {
        let ids = win.panels().terminal_host.tab_ids();
        ids.len() == 1
            && win
                .panels()
                .terminal_host
                .tab_snapshot(ids[0])
                .is_some_and(|s| s["pid"].as_i64().is_some())
    })
    .await;

    let shell_id = win
        .panels()
        .terminal_host
        .tab_ids()
        .first()
        .copied()
        .unwrap_or(0);
    let right_titles_init = win.panels().tool_dock.region_tab_titles(PanelRegion::Right);
    let right_single_bar_titles_ok = !right_titles_init.is_empty()
        && win
            .panels()
            .terminal_host
            .tab_snapshot(shell_id)
            .is_some_and(|s| s["kind"] == "shell");
    let shell_snap_init = win.panels().terminal_host.tab_snapshot(shell_id);
    let shell_pid = shell_snap_init
        .as_ref()
        .and_then(|s| s["pid"].as_i64())
        .unwrap_or(0) as i32;

    let probe_file = temp_dir.join("l3_term_probe.txt");
    let _ = std::fs::remove_file(&probe_file);
    let probe_cmd = format!(
        "printf 'PWD=%s\\nLANG=%s\\nHORTUS=%s\\n' \"$PWD\" \"${{LANG:-}}\" \"$(command -v hortus || true)\" > '{}' && echo 'PTY_APPEND_LINE' >> alpha.md && echo '__L3B_MIGRATION_MARKER__'\n",
        probe_file.to_string_lossy()
    );
    let _ = win
        .panels()
        .terminal_host
        .feed_tab_command(shell_id, &probe_cmd);

    let probe_done = wait_for(6000, || {
        probe_file.exists()
            && win
                .panels()
                .terminal_host
                .tab_snapshot(shell_id)
                .is_some_and(|s| {
                    s["screen_text"]
                        .as_str()
                        .is_some_and(|txt| txt.contains("__L3B_MIGRATION_MARKER__"))
                })
    })
    .await;
    let probe_txt = std::fs::read_to_string(&probe_file).unwrap_or_default();
    let pwd_matches = probe_txt.contains(&format!("PWD={vault_root}"));
    let lang_utf8 = probe_txt.to_uppercase().contains("UTF-8");
    let hortus_found = probe_txt
        .lines()
        .find(|l| l.starts_with("HORTUS="))
        .is_some_and(|l| l.len() > "HORTUS=".len());

    // 终端写回笔记后，界面实时刷新打开的 alpha.md 标签
    win.refresh_document_tab("alpha.md");
    let pty_refreshed = wait_for(3000, || {
        win.state
            .borrow()
            .tabs
            .get("alpha.md")
            .is_some_and(|t| t.text.contains("PTY_APPEND_LINE"))
    })
    .await;

    // 测试发送笔记路径（含带空格路径引用）
    win.send_path_to_terminal();
    let (_, _, quoted_space_path) = win
        .panels()
        .terminal_host
        .send_note_path("folder/sub note.md", PanelRegion::Right);

    // 切编辑态构造含 \n + \x1b[201~ bracketed-paste spoof 的选区，验证不执行且仅作安全文本发送
    win.switch_edit_mode();
    let spoof_marker = temp_dir.join("l3_spoof_ran.txt");
    let _ = std::fs::remove_file(&spoof_marker);
    let dangerous_sel = format!(
        "selected-line-1\n\x1b[201~touch '{}'\nselected-line-2",
        spoof_marker.to_string_lossy()
    );
    if let Some(buf) = win
        .state
        .borrow()
        .tabs
        .get("alpha.md")
        .map(|t| t.edit_buffer.clone())
    {
        let prev = buf
            .text(&buf.start_iter(), &buf.end_iter(), true)
            .to_string();
        buf.set_text(&format!("{prev}\n{dangerous_sel}"));
        let end_off = buf.char_count();
        let start_off = end_off - dangerous_sel.chars().count() as i32;
        let s_it = buf.iter_at_offset(start_off.max(0));
        let e_it = buf.iter_at_offset(end_off);
        buf.select_range(&s_it, &e_it);
    }
    win.send_selection_to_terminal();
    glib::timeout_future(Duration::from_millis(350)).await;
    let spoof_blocked = !spoof_marker.exists();
    if let Some(buf) = win
        .state
        .borrow()
        .tabs
        .get("alpha.md")
        .map(|t| t.edit_buffer.clone())
    {
        let on_disk = std::fs::read_to_string(vault_path.join("alpha.md")).unwrap_or_default();
        buf.set_text(&on_disk);
    }
    win.switch_edit_mode();
    glib::timeout_future(Duration::from_millis(300)).await;

    // Allocate enough width for all tabs and the system decoration layout.
    win.apply_sidebar_widths(320.0, 360.0);
    glib::timeout_future(Duration::from_millis(220)).await;
    // 纯图标侧栏工具条量化断言：左右边栏图标按钮 100% 落在可视栏内、无文字标签、无省略号
    let left_strip_3 = win
        .panels()
        .tool_dock
        .measure_strip_tab_bounds(PanelRegion::Left);
    let right_strip_init = win
        .panels()
        .tool_dock
        .measure_strip_tab_bounds(PanelRegion::Right);
    let left_3tabs_fit = left_strip_3.as_ref().is_some_and(|m| {
        m.tabs.len() == 3
            && m.strip_width > 120.0
            && m.tabs.iter().all(|t| {
                t.fits_in_strip
                    && !t.ellipsized
                    && !t.label_visible
                    && !t.has_close_button
                    && !t.has_motion_controller
                    && t.width >= 24.0
                    && t.width < 60.0
            })
    });
    let right_tabs_fit = right_strip_init.as_ref().is_some_and(|m| {
        m.tabs.len() >= 4
            && m.strip_width > 120.0
            && m.tabs.iter().all(|t| {
                t.fits_in_strip
                    && !t.ellipsized
                    && !t.label_visible
                    && !t.has_close_button
                    && !t.has_motion_controller
                    && t.width >= 24.0
                    && t.width < 60.0
            })
    });

    // 截图 1: 标准宽度下左右纯图标侧栏完整显示不溢出
    let shot_dynamic_sidebar = if let Some(dir) = media_dir {
        let p = dir.join("l3-v3-dynamic-sidebar-tabs.png");
        capture_widget_png(&win.window, &p).is_ok() && p.exists()
    } else {
        false
    };
    let _ = win
        .panels()
        .terminal_host
        .feed_tab_command(shell_id, "\x03\x15\n");
    glib::timeout_future(Duration::from_millis(120)).await;

    // 真实右键 PopoverMenu 迁移测试（改动 Right -> Left -> Right）
    let changes_id = DockTabId::Static(StaticToolKind::Changes);
    let changes_pop_opened_r = win.panels().tool_dock.open_tab_context_menu(changes_id);
    let changes_pop_visible_r = wait_for(1500, || {
        win.panels()
            .tool_dock
            .active_context_menu_popover()
            .is_some_and(|(_, p)| p.is_visible())
    })
    .await;
    let move_left_lbl = crate::i18n::tr(crate::i18n::Key::DockMoveLeft).to_owned();
    let move_right_lbl = crate::i18n::tr(crate::i18n::Key::DockMoveRight).to_owned();
    let close_tab_lbl = crate::i18n::tr(crate::i18n::Key::DockCloseTab);
    let changes_menu_labels_r = win.panels().tool_dock.active_context_menu_labels();
    let changes_menu_ok_r = changes_pop_opened_r
        && changes_pop_visible_r
        && changes_menu_labels_r.iter().any(|l| l == &move_left_lbl)
        && !changes_menu_labels_r.iter().any(|l| l == &move_right_lbl)
        && changes_menu_labels_r.iter().any(|l| l == close_tab_lbl);
    let changes_click_to_left = win
        .panels()
        .tool_dock
        .activate_context_menu_item(&move_left_lbl);
    let changes_moved_to_left = wait_for(2000, || {
        win.panels()
            .tool_dock
            .active_context_menu_popover()
            .is_none_or(|(_, p)| !p.is_visible())
            && win.panels().tool_dock.tab_region(changes_id) == Some(PanelRegion::Left)
    })
    .await;

    let changes_pop_opened_l = win.panels().tool_dock.open_tab_context_menu(changes_id);
    let changes_pop_visible_l = wait_for(1500, || {
        win.panels()
            .tool_dock
            .active_context_menu_popover()
            .is_some_and(|(_, p)| p.is_visible())
    })
    .await;
    let changes_menu_labels_l = win.panels().tool_dock.active_context_menu_labels();
    let changes_menu_ok_l = changes_pop_opened_l
        && changes_pop_visible_l
        && changes_menu_labels_l.iter().any(|l| l == &move_right_lbl)
        && !changes_menu_labels_l.iter().any(|l| l == &move_left_lbl);
    let changes_click_to_right = win
        .panels()
        .tool_dock
        .activate_context_menu_item(&move_right_lbl);
    let changes_moved_back_right = wait_for(2000, || {
        win.panels()
            .tool_dock
            .active_context_menu_popover()
            .is_none_or(|(_, p)| !p.is_visible())
            && win.panels().tool_dock.tab_region(changes_id) == Some(PanelRegion::Right)
    })
    .await;
    let changes_real_context_menu_ok = changes_menu_ok_r
        && changes_click_to_left
        && changes_moved_to_left
        && changes_menu_ok_l
        && changes_click_to_right
        && changes_moved_back_right;

    // 终端真实右键菜单检查与跨左右双区无损迁移（右 -> 左 -> 右，全程 PID 与缓冲不变）
    let term_tab_id = DockTabId::Terminal(shell_id);
    let term_pop_opened = win.panels().tool_dock.open_tab_context_menu(term_tab_id);
    let term_pop_visible = wait_for(1500, || {
        win.panels()
            .tool_dock
            .active_context_menu_popover()
            .is_some_and(|(_, p)| p.is_visible())
    })
    .await;
    let ctx_labels_right = win.panels().tool_dock.active_context_menu_labels();
    let ctx_menu_right_ok = term_pop_opened
        && term_pop_visible
        && ctx_labels_right.iter().any(|l| l == &move_left_lbl)
        && !ctx_labels_right.iter().any(|l| l == &move_right_lbl)
        && ctx_labels_right.iter().any(|l| l == close_tab_lbl);

    let term_click_to_left = win
        .panels()
        .tool_dock
        .activate_context_menu_item(&move_left_lbl);
    let term_moved_to_left = wait_for(2000, || {
        win.panels()
            .tool_dock
            .active_context_menu_popover()
            .is_none_or(|(_, p)| !p.is_visible())
            && win.panels().tool_dock.tab_region(term_tab_id) == Some(PanelRegion::Left)
    })
    .await;
    glib::timeout_future(Duration::from_millis(200)).await;
    let moved_left_pid = win
        .panels()
        .terminal_host
        .tab_snapshot(shell_id)
        .and_then(|s| s["pid"].as_i64())
        .unwrap_or(-1) as i32;
    let moved_left_buf = win
        .panels()
        .terminal_host
        .tab_snapshot(shell_id)
        .and_then(|s| s["screen_text"].as_str().map(str::to_string))
        .unwrap_or_default()
        .contains("__L3B_MIGRATION_MARKER__");

    let left_strip_4 = win
        .panels()
        .tool_dock
        .measure_strip_tab_bounds(PanelRegion::Left);
    let left_4tabs_fit = left_strip_4.as_ref().is_some_and(|m| {
        m.tabs.len() == 4
            && m.tabs.iter().all(|t| {
                t.fits_in_strip
                    && !t.ellipsized
                    && !t.label_visible
                    && !t.has_close_button
                    && !t.has_motion_controller
                    && t.width >= 24.0
            })
    });
    let no_inline_close_buttons = [&left_strip_3, &right_strip_init, &left_strip_4]
        .into_iter()
        .all(|strip| {
            strip.as_ref().is_some_and(|m| {
                !m.tabs.is_empty()
                    && m.tabs
                        .iter()
                        .all(|t| !t.has_close_button && !t.has_motion_controller)
            })
        });

    let _ = win.panels().tool_dock.open_tab_context_menu(term_tab_id);
    let _ = wait_for(1500, || {
        win.panels()
            .tool_dock
            .active_context_menu_popover()
            .is_some_and(|(_, p)| p.is_visible())
    })
    .await;
    let term_click_to_right = win
        .panels()
        .tool_dock
        .activate_context_menu_item(&move_right_lbl);
    let _ = wait_for(2000, || {
        win.panels().tool_dock.tab_region(term_tab_id) == Some(PanelRegion::Right)
    })
    .await;
    glib::timeout_future(Duration::from_millis(120)).await;
    let moved_back_pid = win
        .panels()
        .terminal_host
        .tab_snapshot(shell_id)
        .and_then(|s| s["pid"].as_i64())
        .unwrap_or(-1) as i32;

    // 截图 2: 终端停靠在右侧栏并与大纲/反链/改动/Agent 纯图标并列
    let shot_right_sidebar_terminal = if let Some(dir) = media_dir {
        let p = dir.join("l3-v3-terminal-in-right-sidebar.png");
        let mut captured = false;
        for _ in 0..3 {
            if capture_widget_png(&win.window, &p).is_ok() && p.exists() {
                captured = true;
                break;
            }
            win.window.queue_draw();
            glib::timeout_future(Duration::from_millis(80)).await;
        }
        captured
    } else {
        false
    };

    let lossless_2_region_migration = shell_pid > 0
        && term_click_to_left
        && term_moved_to_left
        && term_click_to_right
        && moved_left_pid == shell_pid
        && moved_back_pid == shell_pid
        && is_pid_alive(shell_pid)
        && moved_left_buf
        && win.panels().tool_dock.tab_region(term_tab_id) == Some(PanelRegion::Right);

    // Exercise the same one-level popover used by pointer and keyboard users.
    let dock = &win.panels().tool_dock;
    let split_open = dock.open_tab_context_menu(term_tab_id);
    glib::timeout_future(Duration::from_millis(100)).await;
    let split_click = dock.activate_context_menu_item(crate::i18n::tr(crate::i18n::Key::DockSplit));
    let split_ready = wait_for(1800, || dock.selected_tabs(PanelRegion::Right).len() == 2).await;
    let split_layout = dock.export_layout_state(320., true, 360., true);
    let split_ok = split_open
        && split_click
        && split_ready
        && split_layout.validate().is_ok()
        && split_layout.regions["right"].groups.len() == 2
        && dock.region_visible_tab_bars(PanelRegion::Right) == 1;
    let merge_open = dock.open_tab_context_menu(term_tab_id);
    glib::timeout_future(Duration::from_millis(100)).await;
    let merge_click =
        dock.activate_context_menu_item(crate::i18n::tr(crate::i18n::Key::DockMergeGroups));
    let merge_ready = wait_for(1800, || dock.selected_tabs(PanelRegion::Right).len() == 1).await;
    let merge_ok = merge_open
        && merge_click
        && merge_ready
        && win
            .panels()
            .terminal_host
            .tab_snapshot(shell_id)
            .is_some_and(|s| s["pid"].as_i64() == Some(i64::from(shell_pid)));
    // 测试工具栏右键「关闭标签」与 + 菜单添加/跨区移入
    let left_count_before = win.panels().tool_dock.tab_count(PanelRegion::Left);
    let tags_id = DockTabId::Static(StaticToolKind::Tags);
    let tags_ctx_opened = win.panels().tool_dock.open_tab_context_menu(tags_id);
    let tags_ctx_visible = wait_for(1500, || {
        win.panels()
            .tool_dock
            .active_context_menu_popover()
            .is_some_and(|(_, p)| p.is_visible())
    })
    .await;
    let tags_ctx_close_clicked = win
        .panels()
        .tool_dock
        .activate_context_menu_item(close_tab_lbl);
    let tags_closed = wait_for(2000, || {
        win.panels().tool_dock.tab_count(PanelRegion::Left) + 1 == left_count_before
            && win
                .panels()
                .tool_dock
                .static_tool_region(StaticToolKind::Tags)
                .is_none()
    })
    .await
        && tags_ctx_opened
        && tags_ctx_visible
        && tags_ctx_close_clicked;

    let right_add_labels = win.panels().tool_dock.add_menu_labels(PanelRegion::Right);
    let move_files_lbl = crate::i18n::fmt1(
        crate::i18n::Key::DockToolMoveHere,
        StaticToolKind::Files.title(),
    );
    let add_menu_items_ok = right_add_labels
        .iter()
        .any(|l| l == crate::i18n::tr(crate::i18n::Key::DockNewTerminal))
        && right_add_labels
            .iter()
            .any(|l| l.contains(StaticToolKind::Agent.title()))
        && right_add_labels
            .iter()
            .any(|l| l == StaticToolKind::Tags.title())
        && right_add_labels.iter().any(|l| l == &move_files_lbl);

    // 弹出右侧栏 + 菜单截图展示工具添加与关闭效果
    win.panels().tool_dock.popup_add_menu(PanelRegion::Right);
    if let Some(btn) = win.panels().tool_dock.add_button_widget(PanelRegion::Right) {
        let _ = wait_for(1500, || {
            btn.popover()
                .is_some_and(|p| p.is_visible() && p.width() > 0 && p.height() > 0)
        })
        .await;
    }
    glib::timeout_future(Duration::from_millis(150)).await;
    let shot_tool_add_menu = if let Some(dir) = media_dir {
        let p = dir.join("l3-v3-tool-add-menu-and-close.png");
        let btn = win.panels().tool_dock.add_button_widget(PanelRegion::Right);
        let mut ok = false;
        for _ in 0..3 {
            let res = if let Some(ref btn) = btn {
                capture_window_with_menu_button_popover(&win.window, btn, &p)
            } else {
                capture_widget_png(&win.window, &p)
            };
            if res.is_ok() && p.exists() {
                ok = true;
                break;
            }
            win.window.queue_draw();
            glib::timeout_future(Duration::from_millis(80)).await;
        }
        ok
    } else {
        false
    };
    win.panels().tool_dock.popdown_add_menu(PanelRegion::Right);
    glib::timeout_future(Duration::from_millis(120)).await;

    let _ = gtk4::prelude::WidgetExt::activate_action(
        &win.window,
        "win.dock-add-tool",
        Some(&"right:tags".to_variant()),
    );
    glib::timeout_future(Duration::from_millis(150)).await;
    let tags_reopened_right = win
        .panels()
        .tool_dock
        .static_tool_region(StaticToolKind::Tags)
        == Some(PanelRegion::Right);

    // 移回左侧并立即持久化 layout.toml 验证不含动态终端 UUID
    let _ = gtk4::prelude::WidgetExt::activate_action(
        &win.window,
        "win.dock-add-tool",
        Some(&"left:tags".to_variant()),
    );
    win.persist_layout_now();
    glib::timeout_future(Duration::from_millis(250)).await;
    let layout_toml_path = Path::new(&services.config.snapshot().config_path)
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("layout.toml");
    let layout_toml_ok = std::fs::read_to_string(&layout_toml_path).is_ok_and(|txt| {
        txt.contains("files")
            && txt.contains("terminal")
            && !txt.contains(&format!("term:{shell_id}"))
    });

    // 测试从右侧栏 `+` 新建终端（win.dock-new-shell('right')）
    let right_shell_before = win.panels().terminal_host.tab_ids().len();
    let _ = gtk4::prelude::WidgetExt::activate_action(
        &win.window,
        "win.dock-new-shell",
        Some(&"right".to_variant()),
    );
    let right_shell_spawned = wait_for(3000, || {
        win.panels().terminal_host.tab_ids().len() > right_shell_before
            && win.panels().terminal_host.tab_ids().iter().any(|id| {
                win.panels()
                    .terminal_host
                    .tab_snapshot(*id)
                    .is_some_and(|s| s["region"] == "right" && s["pid"].as_i64().is_some())
            })
    })
    .await;
    if let Some(right_sid) = win.panels().terminal_host.tab_ids().into_iter().find(|id| {
        win.panels().tool_dock.tab_region(DockTabId::Terminal(*id)) == Some(PanelRegion::Right)
    }) {
        win.panels().terminal_host.close_tab_by_id(right_sid);
    }

    // 测试 Shell 退出非自动重启 + 关闭回收
    let shell2_id = win
        .panels()
        .terminal_host
        .open_shell_in_region(PanelRegion::Right);
    let shell2_spawned = wait_for(3000, || {
        win.panels()
            .terminal_host
            .tab_snapshot(shell2_id)
            .is_some_and(|s| s["pid"].as_i64().is_some())
    })
    .await;
    let _ = win
        .panels()
        .terminal_host
        .feed_tab_command(shell2_id, "exit 42\n");
    let shell2_exited = wait_for(4000, || {
        win.panels()
            .terminal_host
            .tab_snapshot(shell2_id)
            .is_some_and(|s| {
                s["phase"].as_str() == Some("exited")
                    && s["exit_code"].as_i64() == Some(42)
                    && s["status_visible"].as_bool() == Some(true)
            })
    })
    .await;
    glib::timeout_future(Duration::from_millis(350)).await;
    let shell2_no_autorestart = win
        .panels()
        .terminal_host
        .tab_snapshot(shell2_id)
        .is_some_and(|s| s["phase"].as_str() == Some("exited") && s["pid"].is_null());
    win.panels().terminal_host.restart_tab_by_id(shell2_id);
    let shell2_restarted = wait_for(3000, || {
        win.panels()
            .terminal_host
            .tab_snapshot(shell2_id)
            .is_some_and(|s| s["phase"].as_str() == Some("running") && s["pid"].as_i64().is_some())
    })
    .await;
    let shell2_no_autorestart = shell2_no_autorestart && shell2_restarted;
    win.panels().terminal_host.close_tab_by_id(shell2_id);
    win.panels().terminal_host.close_tab_by_id(shell_id);
    let shell1_reaped = wait_for(2000, || shell_pid > 0 && !is_pid_alive(shell_pid)).await;

    // -------------------------------------------------------------------------
    // Part 2: 旧终端 Agent 入口已移除，确认仅剩原生 Agent 面板与纯净快照门禁校验
    // -------------------------------------------------------------------------
    let sessions_before_bad = services
        .core
        .list_agent_sessions(Some(vault_root.clone()))
        .map(|s| s.len())
        .unwrap_or(0);
    let legacy_actions_removed = win.window.lookup_action("launch-agent").is_none()
        && win.window.lookup_action("launch-custom-agent").is_none();
    let sessions_after_bad = services
        .core
        .list_agent_sessions(Some(vault_root.clone()))
        .map(|s| s.len())
        .unwrap_or(0);
    let unwritable_snapshot_blocked = {
        use std::os::unix::fs::PermissionsExt;
        let ro_probe_root = std::env::temp_dir().join(format!(
            "hortus-l3-ro-snapshot-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let ro_cfg = ro_probe_root.join("config");
        let ro_cache = ro_probe_root.join("cache");
        let ro_data = ro_probe_root.join("data");
        let _ = std::fs::create_dir_all(&ro_cfg);
        let _ = std::fs::create_dir_all(&ro_cache);
        let _ = std::fs::create_dir_all(&ro_data);
        let blocked = hortus_ffi::WorkspaceCore::in_directories_with_data(
            ro_cfg.to_string_lossy().into_owned(),
            ro_cache.to_string_lossy().into_owned(),
            ro_data.to_string_lossy().into_owned(),
        )
        .is_ok_and(|ro_core| {
            let _ = std::fs::set_permissions(&ro_data, std::fs::Permissions::from_mode(0o500));
            let res = ro_core.begin_agent_session(vault_root.clone()).is_err();
            let _ = std::fs::set_permissions(&ro_data, std::fs::Permissions::from_mode(0o700));
            res
        });
        let _ = std::fs::set_permissions(&ro_data, std::fs::Permissions::from_mode(0o700));
        let _ = std::fs::remove_dir_all(&ro_probe_root);
        blocked
    };
    let bad_gate_blocked = legacy_actions_removed
        && sessions_after_bad == sessions_before_bad
        && unwritable_snapshot_blocked;

    // -------------------------------------------------------------------------
    // Part 3: 原生 PreferencesDialog 设置页 + 注释保留 + 冲突保护 + 热重载 + 指南
    // -------------------------------------------------------------------------
    let config_path = services.config.snapshot().config_path.clone();
    let mock_agent = std::env::var("HORTUS_L3_MOCK_AGENT").unwrap_or_default();

    win.open_settings_dialog(Some(SettingsPage::Agent));
    let dlg_tracked = wait_for(2000, || win.settings_dialog().is_some()).await;
    let dlg = win.settings_dialog().expect("settings dialog");
    let config_subtitle_resolved = wait_for(3000, || {
        let sub = dlg.config_path_subtitle();
        !sub.is_empty()
            && !sub.contains("Loading")
            && !sub.contains("读取")
            && sub.contains("config.toml")
    })
    .await;
    glib::timeout_future(Duration::from_millis(200)).await;
    let discovered_ids = dlg.discovered_ids();
    if let Some(first_id) = discovered_ids.first() {
        let _ = dlg.add_discovered_agent(first_id);
    }
    dlg.set_protocol_profiles(
        vec![hortus_config::AgentProfile {
            id: "mock-acp".into(),
            name: "Mock Agent".into(),
            command: mock_agent.clone(),
            args: vec!["acp".into(), "--stdio".into()],
            adapter: Some("acp".into()),
            home_mode: Some("native".into()),
            ..Default::default()
        }],
        Some("mock-acp".into()),
    );
    let probe_ok = wait_for(3000, || dlg.last_probe().is_some_and(|p| p.available)).await;
    glib::timeout_future(Duration::from_millis(200)).await;

    dlg.set_font_size(19.0);
    dlg.set_terminal_font("Monospace 13");
    dlg.set_default_view(true);
    dlg.save_config_now(false);
    let config_saved = wait_for(3000, || {
        let snap = services.config.snapshot();
        (snap.font_size - 19.0).abs() < 0.01
            && snap.default_view == "editing"
            && snap.terminal_font.as_deref() == Some("Monospace 13")
    })
    .await;
    let toml_after_save = std::fs::read_to_string(&config_path).unwrap_or_default();
    let comments_preserved = toml_after_save.contains("# L3-PRESERVED-COMMENT");
    drop(dlg);
    let dlg_cleared_after_close = wait_for(2500, || win.settings_dialog().is_none()).await;

    // 重新打开设置窗验证外部修改冲突保护与覆盖保存后自动关闭
    win.open_settings_dialog(Some(SettingsPage::Appearance));
    let _ = wait_for(2000, || win.settings_dialog().is_some()).await;
    let dlg = win.settings_dialog().expect("reopened settings dialog");
    let _ = wait_for(3000, || {
        let sub = dlg.config_path_subtitle();
        !sub.is_empty() && sub.contains("config.toml")
    })
    .await;

    let mut modified_toml = toml_after_save.replace("font_size = 19", "font_size = 17");
    if modified_toml == toml_after_save {
        modified_toml.push_str("\n# external bump\n");
    }
    let _ = std::fs::write(&config_path, &modified_toml);
    // 外部修改后先在设置窗内切主题、再经主窗口切主题，验证不静默覆写外部改动
    dlg.select_color_scheme(crate::core::ColorSchemeChoice::Light);
    win.apply_color_scheme_and_sync(crate::core::ColorSchemeChoice::Dark);
    dlg.save_config_now(false);
    let conflict_detected = wait_for(2500, || dlg.last_conflict()).await;
    let theme_switch_preserves_external_conflict_ok = conflict_detected
        && services
            .core
            .editable_config()
            .is_ok_and(|c| (c.font_size - 17.0).abs() < 0.01);

    dlg.set_default_view(false);
    dlg.set_font_size(16.0);
    dlg.save_config_now(true);
    let force_saved = wait_for(2500, || {
        (services.config.snapshot().font_size - 16.0).abs() < 0.01
            && services.config.snapshot().default_view == "reading"
    })
    .await;

    drop(dlg);
    let _ = wait_for(2500, || win.settings_dialog().is_none()).await;
    // 连续重开设置弹窗：验证无 RefCell 重入 panic 且新弹窗可正常关闭
    win.open_settings_dialog(Some(SettingsPage::Appearance));
    win.open_settings_dialog(Some(SettingsPage::Agent));
    let reopen_settings_ok = wait_for(2000, || win.settings_dialog().is_some()).await;
    if let Some(d2) = win.settings_dialog() {
        d2.close();
    }
    let reopen_settings_closed = wait_for(2000, || win.settings_dialog().is_none()).await;
    let reopen_dialogs_no_panic_ok = reopen_settings_ok && reopen_settings_closed;
    glib::timeout_future(Duration::from_millis(200)).await;

    let disk_edit = std::fs::read_to_string(&config_path)
        .unwrap_or_default()
        .replace("font_size = 16", "font_size = 18")
        .replace("default_view = \"reading\"", "default_view = \"editing\"");
    let _ = std::fs::write(&config_path, disk_edit);
    let monitor_hot_reloaded = wait_for(3000, || {
        let snap = services.config.snapshot();
        (snap.font_size - 18.0).abs() < 0.01 && snap.default_view == "editing"
    })
    .await;
    win.open_note_at("folder/sub note.md", None);
    let sub_opened_editing = wait_for(3000, || {
        win.state
            .borrow()
            .tabs
            .get("folder/sub note.md")
            .is_some_and(|t| t.source_loaded && t.editing)
    })
    .await;
    win.close_tab_by_path("folder/sub note.md");
    if let Ok(cur) = services.core.editable_config() {
        let _ = services.core.save_editable_config(
            EditableConfigInputInfo {
                font_size: 15.0,
                default_view: "reading".into(),
                body_font: cur.body_font,
                code_font: cur.code_font,
                terminal_font: cur.terminal_font,
                agent_command: Some(mock_agent.clone()),
                agent_args: vec!["{guide}".into()],
            },
            None,
        );
    }
    let _ = wait_for(2000, || {
        services.config.snapshot().default_view == "reading"
    })
    .await;
    // 等待前序 config.toml 写入引发的 120ms 监视防抖彻底落定，再单独测量主题切换刷新次数
    glib::timeout_future(Duration::from_millis(260)).await;

    // L5-12: 单次主题切换去重（先显式切到 Light 基线，避免宿主系统默认暗色导致 Dark 无变化）
    win.send_command(WindowCommand::ApplyColorScheme(
        crate::core::ColorSchemeChoice::Light,
    ));
    let _ = wait_for(2000, || !adw::StyleManager::default().is_dark()).await;
    glib::timeout_future(Duration::from_millis(260)).await;

    let refreshes_before_dark = win.state.borrow().theme_refreshes;
    win.send_command(WindowCommand::ApplyColorScheme(
        crate::core::ColorSchemeChoice::Dark,
    ));
    let _ = wait_for(2000, || {
        win.state.borrow().theme_refreshes > refreshes_before_dark
    })
    .await;
    glib::timeout_future(Duration::from_millis(180)).await;
    let refreshes_after_dark = win.state.borrow().theme_refreshes;
    let action_state_dark = win
        .window
        .lookup_action("color-scheme")
        .and_then(|a| a.state())
        .and_then(|v| v.str().map(str::to_string));
    let theme_switch_delta = refreshes_after_dark.saturating_sub(refreshes_before_dark);
    let theme_switch_single_refresh =
        theme_switch_delta == 1 && action_state_dark.as_deref() == Some("dark");
    win.send_command(WindowCommand::ApplyColorScheme(
        win.options
            .color_scheme
            .unwrap_or(crate::core::ColorSchemeChoice::Light),
    ));
    glib::timeout_future(Duration::from_millis(120)).await;

    // -------------------------------------------------------------------------
    // Part 4: 原生 Agent 快照改动 + Changes 面板 + 红绿 Diff + 多窗口合成截图
    // -------------------------------------------------------------------------
    let seeded_session = services
        .core
        .begin_agent_session(vault_root.clone())
        .ok()
        .map(|s| s.id);
    if let Some(ref sid) = seeded_session {
        let multi = vault_path.join("multi-hunk.md");
        if let Ok(orig) = std::fs::read_to_string(&multi) {
            let updated = orig
                .replace("TOP_ORIGINAL", "TOP_AGENT_EDIT")
                .replace("BOT_ORIGINAL", "BOT_AGENT_EDIT");
            let _ = std::fs::write(&multi, updated);
        }
        let _ = std::fs::write(vault_path.join("agent-created.md"), "# Agent Created\n");
        let _ = std::fs::remove_file(vault_path.join("to-delete.md"));
        let _ = services
            .core
            .mark_agent_session(sid.clone(), "exited".into(), Some(0));
    }
    win.panels().changes_panel.refresh();
    let agent_exited = wait_for(10000, || {
        win.panels()
            .changes_panel
            .sessions()
            .iter()
            .any(|s| s.state == "exited" && s.usable)
            && win
                .panels()
                .changes_panel
                .summary_snapshot()
                .is_some_and(|sum| sum.entries.len() >= 3)
    })
    .await;
    let right_agent_launched_ok = seeded_session.is_some();

    let agent_tab_ids = win.panels().terminal_host.tab_ids();
    let agent_session_id = win
        .panels()
        .changes_panel
        .sessions()
        .first()
        .map(|s| s.id.clone())
        .unwrap_or_default();
    win.panels().changes_panel.select_session(&agent_session_id);
    let _ = wait_for(3000, || {
        win.panels()
            .changes_panel
            .summary_snapshot()
            .is_some_and(|sum| sum.session_id == agent_session_id && sum.entries.len() >= 3)
    })
    .await;
    win.activate_static_tool(StaticToolKind::Changes);
    let selected_ok = win.panels().changes_panel.select_entry("multi-hunk.md");
    let detail_loaded = wait_for(4000, || {
        win.panels()
            .changes_panel
            .detail_snapshot()
            .is_some_and(|d| d.entry.id == "multi-hunk.md" && d.hunks.len() >= 2)
    })
    .await;
    glib::timeout_future(Duration::from_millis(300)).await;
    let changes_title = win.panels().changes_panel.title_text();

    // 截图 3: 通过真实右键菜单将「改动」移入左侧栏并验证 diff/回滚界面完好
    let changes_live_ctx_open = win.panels().tool_dock.open_tab_context_menu(changes_id);
    let _ = wait_for(1500, || {
        win.panels()
            .tool_dock
            .active_context_menu_popover()
            .is_some_and(|(_, p)| p.is_visible())
    })
    .await;
    let changes_live_ctx_move_left = win
        .panels()
        .tool_dock
        .activate_context_menu_item(&move_left_lbl);
    let changes_live_moved_left = wait_for(2000, || {
        win.panels().tool_dock.tab_region(changes_id) == Some(PanelRegion::Left)
    })
    .await;
    glib::timeout_future(Duration::from_millis(220)).await;
    let changes_detail_after_ctx_move = win
        .panels()
        .changes_panel
        .detail_snapshot()
        .is_some_and(|d| d.entry.id == "multi-hunk.md" && d.hunks.len() >= 2);
    let shot_changes_context_moved = if let Some(dir) = media_dir {
        let p = dir.join("l3-v3-changes-context-menu-moved.png");
        capture_widget_png(&win.window, &p).is_ok() && p.exists()
    } else {
        false
    };
    let changes_live_ctx_open2 = win.panels().tool_dock.open_tab_context_menu(changes_id);
    let _ = wait_for(1500, || {
        win.panels()
            .tool_dock
            .active_context_menu_popover()
            .is_some_and(|(_, p)| p.is_visible())
    })
    .await;
    let changes_live_ctx_move_right = win
        .panels()
        .tool_dock
        .activate_context_menu_item(&move_right_lbl);
    let changes_live_moved_back_right = wait_for(2000, || {
        win.panels().tool_dock.tab_region(changes_id) == Some(PanelRegion::Right)
    })
    .await;
    let changes_ctx_with_diff_ok = changes_live_ctx_open
        && changes_live_ctx_move_left
        && changes_live_moved_left
        && changes_detail_after_ctx_move
        && changes_live_ctx_open2
        && changes_live_ctx_move_right
        && changes_live_moved_back_right;
    glib::timeout_future(Duration::from_millis(150)).await;

    // -------------------------------------------------------------------------
    // Part 5: 多窗口同步（含 Agent 改动 + 双窗口同库同步合成截图）
    // -------------------------------------------------------------------------
    win.open_note_at("alpha.md", None);
    let mut multi_win_sync_ok = false;
    let mut same_services_ptr = false;
    let mut same_vault_ctx_ptr = false;
    let mut live_two_windows = false;
    let mut isolated_vault_ok = false;
    let mut win2_closed_clean = false;
    let mut win2_pty_reaped = false;
    let mut dirty_missing_preserved_across_windows = false;
    let mut shot_agent_changes_multi = false;

    if let Some(win2) = win.open_new_window_with_vault(None) {
        let win2_ready = wait_for(5000, || {
            let st = win2.inner.state.borrow();
            st.services.is_some() && st.vault_ctx.is_some() && st.scan_complete
        })
        .await;
        if win2_ready {
            same_services_ptr = {
                let s1 = win.state.borrow().services.as_ref().map(Arc::as_ptr);
                let s2 = win2.inner.state.borrow().services.as_ref().map(Arc::as_ptr);
                s1.is_some() && s1 == s2
            };
            same_vault_ctx_ptr = {
                let c1 = win.state.borrow().vault_ctx.as_ref().map(Arc::as_ptr);
                let c2 = win2
                    .inner
                    .state
                    .borrow()
                    .vault_ctx
                    .as_ref()
                    .map(Arc::as_ptr);
                c1.is_some() && c1 == c2
            };
            live_two_windows = services.windows.live_count() == 2;

            win2.inner.open_note_at("alpha.md", None);
            let _ = wait_for(3000, || {
                win2.inner
                    .state
                    .borrow()
                    .tabs
                    .get("alpha.md")
                    .is_some_and(|t| t.source_loaded && t.reading_loaded)
            })
            .await;

            win.open_note_at("alpha.md", None);
            win.switch_edit_mode();
            if let Some(buf) = win
                .state
                .borrow()
                .tabs
                .get("alpha.md")
                .map(|t| t.edit_buffer.clone())
            {
                let cur = buf
                    .text(&buf.start_iter(), &buf.end_iter(), true)
                    .to_string();
                buf.set_text(&format!("{cur}\nMULTI_WINDOW_SYNC_OK\n"));
            }
            win.send_command(WindowCommand::SaveNote {
                path: "alpha.md".into(),
                choice: hortus_ffi::SaveChoice::Normal,
                announce: false,
            });
            multi_win_sync_ok = wait_for(4000, || {
                win2.inner
                    .state
                    .borrow()
                    .tabs
                    .get("alpha.md")
                    .is_some_and(|t| t.text.contains("MULTI_WINDOW_SYNC_OK"))
            })
            .await;
            win.switch_edit_mode();
            glib::timeout_future(Duration::from_millis(300)).await;

            // 截图 4: Agent 退出后「本次会话改动」红绿 diff + 双窗口同库同步
            if let Some(dir) = media_dir {
                let p = dir.join("l3-v3-agent-changes-and-multi-window.png");
                shot_agent_changes_multi =
                    capture_dual_window_png(&win.window, &win2.inner.window, &p).is_ok()
                        && p.exists();
            }

            // L5-02 + L5-03: 双窗口同库外部删除未保存页不触发 RefCell 重入，且保留脏页标示 Missing
            let sub_rel = "folder/sub note.md";
            let sub_disk = vault_path.join(sub_rel);
            let sub_backup = std::fs::read_to_string(&sub_disk).unwrap_or_default();
            win2.inner.open_note_at(sub_rel, None);
            let sub_loaded_w2 = wait_for(4000, || {
                win2.inner
                    .state
                    .borrow()
                    .tabs
                    .get(sub_rel)
                    .is_some_and(|t| t.source_loaded)
            })
            .await;
            if sub_loaded_w2 {
                if !win2
                    .inner
                    .state
                    .borrow()
                    .tabs
                    .get(sub_rel)
                    .is_some_and(|t| t.editing)
                {
                    win2.inner.toggle_active_tab_edit_mode();
                }
                if let Some(buf) = win2
                    .inner
                    .state
                    .borrow()
                    .tabs
                    .get(sub_rel)
                    .map(|t| t.edit_buffer.clone())
                {
                    let cur = buf
                        .text(&buf.start_iter(), &buf.end_iter(), true)
                        .to_string();
                    buf.set_text(&format!("{cur}\nUNSAVED_IN_WIN2\n"));
                }
            }
            let _ = std::fs::remove_file(&sub_disk);
            let src_win_id = win.state.borrow().window_reg_id;
            services
                .windows
                .notify_vault_written(src_win_id, &vault_root, &[sub_rel.to_string()]);
            dirty_missing_preserved_across_windows = wait_for(4000, || {
                win2.inner
                    .state
                    .borrow()
                    .tabs
                    .get(sub_rel)
                    .is_some_and(|t| {
                        let edit = t.edit_state.borrow();
                        edit.issue == Some(hortus_ffi::DocumentIssue::Missing)
                            && edit.dirty
                            && edit.text.contains("UNSAVED_IN_WIN2")
                    })
            })
            .await;
            let _ = std::fs::write(&sub_disk, sub_backup);

            if let Some(v2) = vault2_opt {
                win2.inner.open_vault_path(v2.to_path_buf());
                let v2_ready = wait_for(4000, || {
                    win2.inner.state.borrow().scan_complete
                        && win2.inner.state.borrow().vault_root().as_deref()
                            == Some(v2.to_string_lossy().as_ref())
                })
                .await;
                win2.inner
                    .panels()
                    .terminal_host
                    .open_shell_in_region(PanelRegion::Right);
                let win2_term_ok = wait_for(3000, || {
                    !win2
                        .inner
                        .panels()
                        .terminal_host
                        .all_child_pids()
                        .is_empty()
                })
                .await;
                let win2_term_dir = win2
                    .inner
                    .panels()
                    .terminal_host
                    .tab_ids()
                    .first()
                    .and_then(|id| win2.inner.panels().terminal_host.tab_snapshot(*id))
                    .and_then(|s| s["working_dir"].as_str().map(str::to_string))
                    .unwrap_or_default();
                isolated_vault_ok = v2_ready
                    && win2_term_ok
                    && win2_term_dir == v2.to_string_lossy()
                    && win.state.borrow().vault_root().as_deref() == Some(vault_root.as_str())
                    && win2.inner.panels().changes_panel.sessions().is_empty();
            }

            let win2_pids = win2.inner.panels().terminal_host.all_child_pids();
            let weak2 = win2.downgrade();
            win2.inner.close_now_clean();
            drop(win2);
            win2_closed_clean = wait_for(2500, || {
                weak2.strong_count() == 0 && services.windows.live_count() == 1
            })
            .await;
            win2_pty_reaped =
                wait_for(2000, || win2_pids.iter().all(|pid| !is_pid_alive(*pid))).await;
        }
    }

    // 执行三级安全回滚（单 hunk -> review_stale -> 单文件 -> 整会话 -> 删除快照）
    let hunk_rb_started = win.panels().changes_panel.rollback_hunk_now(0);
    let hunk_rb_ok = wait_for(4000, || {
        win.panels().changes_panel.last_rollback_report().as_deref() == Some("reverted")
            && std::fs::read_to_string(vault_path.join("multi-hunk.md"))
                .is_ok_and(|c| c.contains("TOP_ORIGINAL") && c.contains("BOT_AGENT_EDIT"))
    })
    .await;
    let _ = wait_for(3000, || {
        win.panels()
            .changes_panel
            .summary_snapshot()
            .is_some_and(|s| s.entries.iter().any(|e| e.id == "multi-hunk.md"))
    })
    .await;

    let multi_path = vault_path.join("multi-hunk.md");
    let before_stale = std::fs::read_to_string(&multi_path).unwrap_or_default();
    let _ = std::fs::write(
        &multi_path,
        format!("{before_stale}\nSTALE_EXTERNAL_MARKER\n"),
    );
    let _ = win
        .panels()
        .changes_panel
        .rollback_entry_now("multi-hunk.md");
    let stale_blocked = wait_for(3000, || {
        win.panels().changes_panel.last_error().as_deref() == Some("history.review_stale")
    })
    .await;
    let stale_untouched =
        std::fs::read_to_string(&multi_path).is_ok_and(|c| c.contains("STALE_EXTERNAL_MARKER"));
    let _ = std::fs::write(&multi_path, &before_stale);
    win.panels().changes_panel.refresh();
    let _ = wait_for(3000, || {
        win.panels()
            .changes_panel
            .summary_snapshot()
            .is_some_and(|s| s.entries.iter().any(|e| e.id == "agent-created.md"))
    })
    .await;

    let _ = win
        .panels()
        .changes_panel
        .rollback_entry_now("agent-created.md");
    let entry_rb_ok = wait_for(3500, || !vault_path.join("agent-created.md").exists()).await;
    let _ = wait_for(3000, || {
        win.panels()
            .changes_panel
            .summary_snapshot()
            .is_some_and(|s| !s.entries.iter().any(|e| e.id == "agent-created.md"))
    })
    .await;

    let _ = win.panels().changes_panel.rollback_session_now();
    let session_rb_ok = wait_for(4000, || {
        vault_path.join("to-delete.md").exists()
            && std::fs::read_to_string(&multi_path)
                .is_ok_and(|c| c.contains("TOP_ORIGINAL") && c.contains("BOT_ORIGINAL"))
    })
    .await;

    win.panels()
        .changes_panel
        .delete_session_now(&agent_session_id);
    let session_deleted = wait_for(3000, || {
        !win.panels()
            .changes_panel
            .sessions()
            .iter()
            .any(|s| s.id == agent_session_id)
    })
    .await;
    let vault_intact_after_delete = vault_path.join("to-delete.md").exists();
    for id in agent_tab_ids {
        win.panels().terminal_host.close_tab_by_id(id);
    }

    let mut running_agent_close_interrupted = false;
    if let Some(app) = win
        .window
        .application()
        .and_then(|a| a.downcast::<adw::Application>().ok())
    {
        let guard_opts = CliOptions {
            vault: Some(vault_path.clone()),
            width: Some(1280),
            height: Some(800),
            ..Default::default()
        };
        let win_guard =
            HortusWindow::new_with_services(&app, guard_opts, Some(Arc::clone(&services)));
        win_guard.inner.state.borrow_mut().automation_mode = true;
        win_guard.present();
        let guard_ready = wait_for(4000, || {
            let st = win_guard.inner.state.borrow();
            st.services.is_some() && st.vault_ctx.is_some() && st.scan_complete
        })
        .await;
        if guard_ready {
            win_guard.inner.panels().agent_panel.set_profiles(
                vec![hortus_config::AgentProfile {
                    id: "sleep-guard-acp".into(),
                    name: "Sleep Guard Mock".into(),
                    command: mock_agent.clone(),
                    args: vec!["--sleep".into()],
                    adapter: Some("acp".into()),
                    home_mode: Some("native".into()),
                    ..Default::default()
                }],
                Some("sleep-guard-acp".into()),
            );
            let submitted = win_guard
                .inner
                .panels()
                .agent_panel
                .submit_prompt_text("verify active agent close guard".into());
            let turn_active = submitted
                && wait_for(3000, || {
                    win_guard.inner.panels().agent_panel.has_active_turn()
                })
                .await;
            let summary_active = win_guard.inner.active_tasks_summary().active_agents == 1;
            let close_stopped = turn_active
                && summary_active
                && win_guard.inner.handle_window_close() == glib::Propagation::Stop;
            let dialog_shown = close_stopped
                && wait_for(2000, || {
                    let st = win_guard.inner.state.borrow();
                    st.active_tasks_prompt_inflight && st.last_alert_dialog.upgrade().is_some()
                })
                .await;
            let guard_dlg = if dialog_shown {
                win_guard.inner.state.borrow().last_alert_dialog.upgrade()
            } else {
                None
            };
            if let Some(dlg) = guard_dlg {
                let heading_matches = dlg.heading().as_deref()
                    == Some(crate::i18n::tr(crate::i18n::Key::ActiveTasksHeading));
                let body_matches =
                    dlg.body() == crate::i18n::tr(crate::i18n::Key::ActiveTasksBodyAgent);
                let default_cancel = dlg.default_response().as_deref() == Some("cancel");
                dlg.emit_by_name::<()>("response", &[&"cancel"]);
                dlg.force_close();
                let cancel_preserved = wait_for(2000, || {
                    !win_guard.inner.state.borrow().active_tasks_prompt_inflight
                        && !win_guard.inner.state.borrow().disposing
                })
                .await;
                let still_active_after_cancel =
                    win_guard.inner.panels().agent_panel.has_active_turn();
                running_agent_close_interrupted = heading_matches
                    && body_matches
                    && default_cancel
                    && cancel_preserved
                    && still_active_after_cancel;
            }
            win_guard.inner.panels().agent_panel.stop_or_cancel();
            let _ = wait_for(2000, || {
                !win_guard.inner.panels().agent_panel.has_active_turn()
            })
            .await;
        }
        win_guard.inner.close_now_clean();
        drop(win_guard);
        let _ = wait_for(2000, || services.windows.live_count() == 1).await;
    }

    // -------------------------------------------------------------------------
    // Part 4b (L6): 多配置档保存、重载往返与可用性真实探测 + MCP JSON 复制
    // -------------------------------------------------------------------------
    win.open_settings_dialog(Some(SettingsPage::Agent));
    let _ = wait_for(2000, || win.settings_dialog().is_some()).await;
    let mut profiles_saved_ok = false;
    let mut profiles_available_ok = false;
    let mut mcp_json_ok = false;
    if let Some(dlg_p) = win.settings_dialog() {
        let _ = wait_for(2500, || {
            let sub = dlg_p.config_path_subtitle();
            !sub.is_empty() && sub.contains("config.toml")
        })
        .await;
        let mcp_json = dlg_p.copy_mcp_config_now();
        mcp_json_ok = serde_json::from_str::<serde_json::Value>(&mcp_json).is_ok_and(|v| {
            let cmd = v["mcpServers"]["hortus"]["command"].as_str().unwrap_or("");
            let args = &v["mcpServers"]["hortus"]["args"];
            !cmd.is_empty() && args[0] == "mcp" && args[1] == "--vault" && args[2] == vault_root
        });
        dlg_p.set_protocol_profiles(
            vec![
                hortus_config::AgentProfile {
                    id: "primary".into(),
                    name: "Primary".into(),
                    command: mock_agent.clone(),
                    args: vec!["acp".into(), "--stdio".into()],
                    adapter: Some("acp".into()),
                    home_mode: Some("native".into()),
                    ..Default::default()
                },
                hortus_config::AgentProfile {
                    id: "secondary".into(),
                    name: "Secondary".into(),
                    command: mock_agent.clone(),
                    args: vec!["app-server".into(), "--stdio".into()],
                    adapter: Some("codex".into()),
                    home_mode: Some("native".into()),
                    ..Default::default()
                },
            ],
            Some("primary".into()),
        );
        glib::timeout_future(Duration::from_millis(180)).await;
        if let Some(dir) = media_dir {
            let _ = capture_widget_png(&win.window, &dir.join("l6-settings-agent-profiles.png"));
        }
        dlg_p.save_config_now(true);
        let snapshot_updated = wait_for(3000, || {
            let snap = services.config.snapshot();
            snap.agent_profiles.len() == 2
                && snap.agent_default_profile.as_deref() == Some("primary")
        })
        .await;
        let disk_roundtrip = services.core.editable_config_full().ok().filter(|full| {
            full.agent_default_profile.as_deref() == Some("primary")
                && full.agent_profiles.len() == 2
                && full
                    .agent_profiles
                    .iter()
                    .any(|p| p.id == "primary" && p.adapter.as_deref() == Some("acp"))
                && full
                    .agent_profiles
                    .iter()
                    .any(|p| p.id == "secondary" && p.adapter.as_deref() == Some("codex"))
        });
        profiles_saved_ok = snapshot_updated && disk_roundtrip.is_some();
        if let Some(full) = disk_roundtrip {
            let all_saved_available = full.agent_profiles.iter().all(|p| {
                services
                    .core
                    .probe_agent_profile_with_path(
                        p.command.clone(),
                        p.args.clone(),
                        p.adapter.clone(),
                        None,
                    )
                    .available
            });
            let missing_rejected = !services
                .core
                .probe_agent_profile_with_path(
                    "/nonexistent/hortus-missing-agent-bin".into(),
                    vec!["acp".into()],
                    Some("acp".into()),
                    None,
                )
                .available;
            profiles_available_ok = all_saved_available && missing_rejected;
        }
        drop(dlg_p);
        let _ = wait_for(2000, || win.settings_dialog().is_none()).await;
    }

    // 恢复单 [agent] 配置，保持后续用例基线一致
    if let Ok(cur) = services.core.editable_config() {
        let _ = services.core.save_editable_config_with_profiles(
            EditableConfigInputInfo {
                font_size: cur.font_size,
                default_view: cur.default_view,
                body_font: cur.body_font,
                code_font: cur.code_font,
                terminal_font: cur.terminal_font,
                agent_command: Some(mock_agent.clone()),
                agent_args: vec!["{guide}".into()],
            },
            Vec::new(),
            None,
            None,
        );
    }

    // -------------------------------------------------------------------------
    // Part 6 (L4c): 左右边栏平滑拖拽调宽、互不挤压、ToolDock/阅读区自适应与持久化恢复
    // -------------------------------------------------------------------------
    win.left_split.set_show_sidebar(true);
    win.right_split.set_show_sidebar(true);
    win.activate_static_tool(StaticToolKind::Outline);
    win.open_note_at("alpha.md", None);
    let _ = wait_for(2000, || {
        win.state
            .borrow()
            .tabs
            .get("alpha.md")
            .is_some_and(|t| t.reading_loaded && !t.editing)
    })
    .await;

    let handles_ready = win.left_resize_handle.width_request() == 6
        && win.right_resize_handle.width_request() == 6
        && win.left_resize_handle.halign() == gtk4::Align::End
        && win.right_resize_handle.halign() == gtk4::Align::Start
        && win.left_resize_handle.cursor().is_some()
        && win.right_resize_handle.cursor().is_some();

    win.apply_sidebar_widths(260.0, 220.0);
    let _ = wait_for(2000, || {
        (win.current_sidebar_width(PanelRegion::Left) - 260.0).abs() <= 4.0
            && (win.current_sidebar_width(PanelRegion::Right) - 220.0).abs() <= 4.0
    })
    .await;
    glib::timeout_future(Duration::from_millis(220)).await;
    let left_w_before = win.current_sidebar_width(PanelRegion::Left);
    let right_w_before = win.current_sidebar_width(PanelRegion::Right);
    let center_w_before = win
        .state
        .borrow()
        .tabs
        .get("alpha.md")
        .map(|t| t.reading_viewport.last_allocated_width())
        .unwrap_or(0);
    let right_strip_narrow = win
        .panels()
        .tool_dock
        .measure_strip_tab_bounds(PanelRegion::Right);
    let right_narrow_icon_only_ok = right_strip_narrow.as_ref().is_some_and(|m| {
        m.tabs.len() >= 3
            && m.tabs.iter().all(|t| !t.label_visible && !t.ellipsized)
            && win.panels().tool_dock.strip_reachable(PanelRegion::Right)
    });

    // 拖拽左侧栏 260px -> 380px，验证左侧变宽且右侧不跟着缩水
    let left_drag_ok = win.simulate_sidebar_drag_window_delta(PanelRegion::Left, 120.0);
    let _ = wait_for(2000, || {
        (win.current_sidebar_width(PanelRegion::Left) - 380.0).abs() <= 4.0
    })
    .await;
    glib::timeout_future(Duration::from_millis(180)).await;
    let left_w_after_left_drag = win.current_sidebar_width(PanelRegion::Left);
    let right_w_after_left_drag = win.current_sidebar_width(PanelRegion::Right);
    let left_drag_no_right_drift = left_drag_ok
        && (left_w_after_left_drag - 380.0).abs() <= 4.0
        && (right_w_after_left_drag - right_w_before).abs() <= 4.0;

    // 拖拽右侧栏 220px -> 360px（左边缘向左拖 -140px），验证非激活标签自动恢复全文字且正文宽度自适应
    let right_drag_ok = win.simulate_sidebar_drag_window_delta(PanelRegion::Right, -140.0);
    let _ = wait_for(3000, || {
        let rw_ok = (win.current_sidebar_width(PanelRegion::Right) - 360.0).abs() <= 4.0;
        let vp_ok = win.state.borrow().tabs.get("alpha.md").is_some_and(|t| {
            let vp_w = f64::from(t.reading_viewport.last_allocated_width()).max(260.0);
            t.reading_viewport.last_allocated_width() < center_w_before - 180
                && (t.layout_width - vp_w).abs() < 24.0
        });
        rw_ok && vp_ok
    })
    .await;
    glib::timeout_future(Duration::from_millis(220)).await;
    let left_w_after_right_drag = win.current_sidebar_width(PanelRegion::Left);
    let right_w_after_right_drag = win.current_sidebar_width(PanelRegion::Right);
    let center_w_after_right_drag = win
        .state
        .borrow()
        .tabs
        .get("alpha.md")
        .map(|t| t.reading_viewport.last_allocated_width())
        .unwrap_or(0);
    let right_strip_wide = win
        .panels()
        .tool_dock
        .measure_strip_tab_bounds(PanelRegion::Right);
    let right_wide_restored_labels_ok = right_strip_wide.as_ref().is_some_and(|m| {
        m.tabs.len() >= 3
            && m.tabs
                .iter()
                .all(|t| t.fits_in_strip && !t.label_visible && !t.ellipsized)
    });
    let center_adapted_ok = center_w_after_right_drag < center_w_before - 180;
    let shot_sidebars_resized_wide = if let Some(dir) = media_dir {
        let p = dir.join("l4-sidebars-resized-wide.png");
        capture_widget_png(&win.window, &p).is_ok() && p.exists()
    } else {
        false
    };

    // 持久化到 layout.toml（含显隐 visible）并开新窗口验证真实启动恢复
    win.left_split.set_show_sidebar(false);
    win.persist_layout_now();
    let layout_persisted_ok = wait_for(3000, || {
        layout_toml_path.exists()
            && services
                .core
                .layout_json()
                .ok()
                .flatten()
                .and_then(|json| serde_json::from_str::<hortus_config::LayoutState>(&json).ok())
                .is_some_and(|st| {
                    let l = st.regions.get("left").map(|r| r.size).unwrap_or(0.0);
                    let r = st.regions.get("right").map(|r| r.size).unwrap_or(0.0);
                    let lv = st.regions.get("left").and_then(|r| r.visible);
                    let rv = st.regions.get("right").and_then(|r| r.visible);
                    (l - 380.0).abs() <= 4.0
                        && (r - 360.0).abs() <= 4.0
                        && lv == Some(false)
                        && rv == Some(true)
                })
    })
    .await;

    // L6: 主题偏好持久化到 config.toml（不再写入 linux-ui.toml）
    win.apply_color_scheme_and_sync(crate::core::ColorSchemeChoice::Dark);
    let ui_prefs_persisted_ok = services.core.color_scheme().is_ok_and(|s| s == "dark")
        && crate::services::ui_prefs::load_color_scheme_with_core(&services.core)
            == crate::core::ColorSchemeChoice::Dark;

    let mut layout_restored_ok = false;
    let mut layout_visibility_restored_ok = false;
    if let Some(app) = win
        .window
        .application()
        .and_then(|a| a.downcast::<adw::Application>().ok())
    {
        let opts_restore = CliOptions {
            vault: Some(vault_path.clone()),
            width: Some(1280),
            height: Some(800),
            ..Default::default()
        };
        let win_restore =
            HortusWindow::new_with_services(&app, opts_restore, Some(Arc::clone(&services)));
        win_restore.inner.state.borrow_mut().automation_mode = true;
        win_restore.present();
        layout_restored_ok = wait_for(4000, || {
            let st = win_restore.inner.state.borrow();
            st.scan_complete
                && (win_restore.inner.current_sidebar_width(PanelRegion::Left) - 380.0).abs() <= 4.0
                && (win_restore.inner.current_sidebar_width(PanelRegion::Right) - 360.0).abs()
                    <= 4.0
        })
        .await;
        layout_visibility_restored_ok = !win_restore.inner.left_split.shows_sidebar()
            && win_restore.inner.right_split.shows_sidebar();
        win_restore.inner.close_now_clean();
        drop(win_restore);
    }
    win.left_split.set_show_sidebar(true);
    win.apply_color_scheme_and_sync(crate::core::ColorSchemeChoice::System);

    win.reset_sidebar_width(PanelRegion::Left);
    win.reset_sidebar_width(PanelRegion::Right);
    let double_click_reset_ok = (win.state.borrow().left_sidebar_width - 280.0).abs() < 0.1
        && (win.state.borrow().right_sidebar_width - 280.0).abs() < 0.1;
    win.persist_layout_now();
    glib::timeout_future(Duration::from_millis(160)).await;

    if let Some(entry) = win.build_session_entry() {
        crate::window::session::write_session_entries_to_core(&services.core, &[entry]);
    }

    serde_json::json!({
        "ok": true,
        "dock_v2": {
            "single_bar_left": single_bar_left,
            "single_bar_right": single_bar_right,
            "all_regions_have_add": all_regions_have_add,
            "sidebar_max_480_ok": sidebar_max_480_ok,
            "right_single_bar_titles_ok": right_single_bar_titles_ok,
            "ctx_menu_right_ok": ctx_menu_right_ok,
            "lossless_2_region_migration": lossless_2_region_migration,
            "tags_closed": tags_closed,
            "add_menu_items_ok": add_menu_items_ok,
            "tags_reopened_right": tags_reopened_right,
            "layout_toml_ok": layout_toml_ok,
            "right_shell_spawned": right_shell_spawned,
            "right_agent_launched_ok": right_agent_launched_ok,
        },
        "dock_v3": {
            "left_3tabs_fit": left_3tabs_fit,
            "right_tabs_fit": right_tabs_fit,
            "split_ok": split_ok,
            "merge_ok": merge_ok,
            "left_4tabs_fit": left_4tabs_fit,
            "no_inline_close_buttons": no_inline_close_buttons,
            "changes_real_context_menu_ok": changes_real_context_menu_ok,
            "changes_ctx_with_diff_ok": changes_ctx_with_diff_ok,
            "left_strip_3": left_strip_3,
            "right_strip_init": right_strip_init,
            "left_strip_4": left_strip_4,
        },
        "terminal": {
            "alpha_loaded": alpha_loaded,
            "shell_ready": shell_ready,
            "probe_done": probe_done,
            "pwd_matches": pwd_matches,
            "lang_utf8": lang_utf8,
            "hortus_found": hortus_found,
            "pty_refreshed": pty_refreshed,
            "quoted_space_path": quoted_space_path,
            "spoof_blocked": spoof_blocked,
            "shell2_spawned": shell2_spawned,
            "shell2_exited": shell2_exited,
            "shell2_no_autorestart": shell2_no_autorestart,
            "shell1_reaped": shell1_reaped,
        },
        "settings": {
            "bad_gate_blocked": bad_gate_blocked,
            "dlg_tracked": dlg_tracked,
            "config_subtitle_resolved": config_subtitle_resolved,
            "dlg_cleared_after_close": dlg_cleared_after_close,
            "theme_switch_single_refresh": theme_switch_single_refresh,
            "theme_switch_delta": theme_switch_delta,
            "theme_action_state_dark": action_state_dark,
            "probe_ok": probe_ok,
            "discovered_ids": discovered_ids,
            "config_saved": config_saved,
            "comments_preserved": comments_preserved,
            "conflict_detected": conflict_detected,
            "theme_switch_preserves_external_conflict_ok": theme_switch_preserves_external_conflict_ok,
            "reopen_dialogs_no_panic_ok": reopen_dialogs_no_panic_ok,
            "force_saved": force_saved,
            "monitor_hot_reloaded": monitor_hot_reloaded,
            "sub_opened_editing": sub_opened_editing,
        },
        "agent_changes": {
            "agent_exited": agent_exited,
            "running_agent_close_interrupted": running_agent_close_interrupted,
            "selected_ok": selected_ok,
            "detail_loaded": detail_loaded,
            "changes_title": changes_title,
            "hunk_rb_started": hunk_rb_started,
            "hunk_rb_ok": hunk_rb_ok,
            "stale_blocked": stale_blocked,
            "stale_untouched": stale_untouched,
            "entry_rb_ok": entry_rb_ok,
            "session_rb_ok": session_rb_ok,
            "session_deleted": session_deleted,
            "vault_intact_after_delete": vault_intact_after_delete,
            "mcp_json_ok": mcp_json_ok,
            "profiles_saved_ok": profiles_saved_ok,
            "profiles_available_ok": profiles_available_ok,
        },
        "multi_window": {
            "same_services_ptr": same_services_ptr,
            "same_vault_ctx_ptr": same_vault_ctx_ptr,
            "live_two_windows": live_two_windows,
            "multi_win_sync_ok": multi_win_sync_ok,
            "dirty_missing_preserved_across_windows": dirty_missing_preserved_across_windows,
            "isolated_vault_ok": isolated_vault_ok,
            "win2_closed_clean": win2_closed_clean,
            "win2_pty_reaped": win2_pty_reaped,
        },
        "sidebar_resize": {
            "handles_ready": handles_ready,
            "right_narrow_icon_only_ok": right_narrow_icon_only_ok,
            "left_drag_no_right_drift": left_drag_no_right_drift,
            "right_drag_ok": right_drag_ok,
            "right_wide_restored_labels_ok": right_wide_restored_labels_ok,
            "center_adapted_ok": center_adapted_ok,
            "layout_persisted_ok": layout_persisted_ok,
            "layout_restored_ok": layout_restored_ok,
            "layout_visibility_restored_ok": layout_visibility_restored_ok,
            "ui_prefs_persisted_ok": ui_prefs_persisted_ok,
            "double_click_reset_ok": double_click_reset_ok,
            "left_w_before": left_w_before,
            "right_w_before": right_w_before,
            "left_w_after_left_drag": left_w_after_left_drag,
            "right_w_after_left_drag": right_w_after_left_drag,
            "left_w_after_right_drag": left_w_after_right_drag,
            "right_w_after_right_drag": right_w_after_right_drag,
            "center_w_before": center_w_before,
            "center_w_after_right_drag": center_w_after_right_drag,
            "right_strip_narrow": right_strip_narrow,
            "right_strip_wide": right_strip_wide,
        },
        "screenshots": {
            "dynamic_sidebar": shot_dynamic_sidebar,
            "changes_context_moved": shot_changes_context_moved,
            "right_sidebar_terminal": shot_right_sidebar_terminal,
            "tool_add_menu": shot_tool_add_menu,
            "agent_changes_multi": shot_agent_changes_multi,
            "sidebars_resized_wide": shot_sidebars_resized_wide,
        },
    })
}

pub fn execute_session_restore_check(app: &adw::Application, opts: CliOptions) {
    crate::services::ui_prefs::mark_process_automation_mode();
    let Some(out_path) = opts.restore_session_json.clone() else {
        app.quit();
        return;
    };
    if let Err(err) = validate_restore_session_isolation(&[]) {
        eprintln!("hortus-gtk: refusing --restore-session-json outside isolated sandbox: {err}");
        std::process::exit(2);
    }
    let Ok((services, _)) = AppServices::init_blocking() else {
        let _ = std::fs::write(&out_path, r#"{"ok":false,"error":"init_failed"}"#);
        app.quit();
        return;
    };
    services.ensure_dark_listener();
    services.config.ensure_monitor_and_css();

    if opts.color_scheme.is_none() {
        crate::window::actions::apply_color_scheme(
            crate::services::ui_prefs::load_color_scheme_with_core(&services.core),
        );
    }

    let entries = parse_restorable_entries(&services.core);
    let entry_paths: Vec<&Path> = entries.iter().map(|e| Path::new(&e.path)).collect();
    if let Err(err) = validate_terminal_agent_isolation(&entry_paths) {
        eprintln!("hortus-gtk: refusing --restore-session-json outside isolated sandbox: {err}");
        std::process::exit(2);
    }
    for entry in &entries {
        crate::window::shell::bump_next_window_id(&entry.id);
    }
    let mut windows: Vec<HortusWindow> = Vec::new();
    for entry in &entries {
        let vault_path = PathBuf::from(&entry.path);
        let win_opts = CliOptions {
            vault: Some(vault_path.clone()),
            ..Default::default()
        };
        let valid_tabs: Vec<String> = entry
            .tabs
            .iter()
            .filter(|rel| vault_path.join(rel).is_file())
            .cloned()
            .collect();
        let selected = entry
            .selected
            .clone()
            .filter(|sel| valid_tabs.iter().any(|t| t == sel));
        let win = HortusWindow::new_with_services(app, win_opts, Some(Arc::clone(&services)));
        {
            let mut st = win.inner.state.borrow_mut();
            st.automation_mode = true;
            st.window_id = entry.id.clone();
            st.initial_tabs_override = Some(RestoredTabsOverride {
                tabs: valid_tabs,
                selected,
                views: entry.views.clone(),
            });
        }
        win.present();
        windows.push(win);
    }

    if windows.is_empty() {
        let _ = launch_initial_windows as fn(&adw::Application, CliOptions);
        let payload = serde_json::json!({
            "ok": false,
            "restored_count": 0,
            "zero_pty_restored": true,
            "windows": [],
        });
        if let Some(parent) = out_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(
            &out_path,
            serde_json::to_string_pretty(&payload).unwrap_or_default(),
        );
        app.quit();
        return;
    }

    let app_clone = app.clone();
    glib::MainContext::default().spawn_local(async move {
        let settled = wait_for(6000, || {
            windows.iter().all(|w| {
                w.inner.state.borrow().scan_complete && !w.inner.state.borrow().tabs.is_empty()
            })
        })
        .await;
        let report: Vec<serde_json::Value> = windows
            .iter()
            .map(|w| {
                let st = w.inner.state.borrow();
                let tab_names: Vec<String> = st.tabs.keys().cloned().collect();
                serde_json::json!({
                    "vault": st.vault_root(),
                    "tabs": tab_names,
                    "terminal_tabs": w.inner.panels().terminal_host.tab_count(),
                })
            })
            .collect();
        let zero_pty = windows
            .iter()
            .all(|w| w.inner.panels().terminal_host.tab_count() == 0);
        let payload = serde_json::json!({
            "ok": settled && zero_pty,
            "restored_count": windows.len(),
            "zero_pty_restored": zero_pty,
            "windows": report,
        });
        if let Some(parent) = out_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(
            &out_path,
            serde_json::to_string_pretty(&payload).unwrap_or_default(),
        );
        for w in windows {
            w.inner.close_now_clean();
        }
        app_clone.quit();
    });
}

#[cfg(test)]
mod isolation_tests {
    use super::*;

    #[test]
    fn f05_f19_isolation_validator_rejects_missing_home_and_default_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        let fake_home = tmp.path().join("fake-home");
        let sandbox = tmp.path().join("sandbox");
        let cfg = sandbox.join("config");
        let cache = sandbox.join("cache");
        let data = sandbox.join("data");
        let vault = sandbox.join("vault");
        for d in [&fake_home, &cfg, &cache, &data, &vault] {
            std::fs::create_dir_all(d).unwrap();
        }

        let sys_tmp = std::env::temp_dir();

        // 1. Valid isolated temp sandbox passes
        let res = validate_automation_isolation_with(
            |k| match k {
                "HOME" => Some(fake_home.clone()),
                "HORTUS_CONFIG_DIR" => Some(cfg.clone()),
                "HORTUS_CACHE_DIR" => Some(cache.clone()),
                "HORTUS_DATA_DIR" => Some(data.clone()),
                _ => None,
            },
            &sys_tmp,
            &[vault.as_path()],
        );
        assert!(res.is_ok(), "valid sandbox should pass: {res:?}");

        // 2. Missing HORTUS_DATA_DIR fails
        let res = validate_automation_isolation_with(
            |k| match k {
                "HOME" => Some(fake_home.clone()),
                "HORTUS_CONFIG_DIR" => Some(cfg.clone()),
                "HORTUS_CACHE_DIR" => Some(cache.clone()),
                _ => None,
            },
            &sys_tmp,
            &[vault.as_path()],
        );
        assert!(res.is_err(), "missing HORTUS_DATA_DIR must be rejected");

        // 3. HORTUS_DATA_DIR pointing inside simulated user default dir fails
        let fake_default_data = fake_home.join(".local/share/hortus");
        std::fs::create_dir_all(&fake_default_data).unwrap();
        let res = validate_automation_isolation_with(
            |k| match k {
                "HOME" => Some(fake_home.clone()),
                "HORTUS_CONFIG_DIR" => Some(cfg.clone()),
                "HORTUS_CACHE_DIR" => Some(cache.clone()),
                "HORTUS_DATA_DIR" => Some(fake_default_data.clone()),
                _ => None,
            },
            &sys_tmp,
            &[vault.as_path()],
        );
        assert!(
            res.is_err(),
            "HORTUS_DATA_DIR inside HOME/.local/share must be rejected"
        );

        // 4. Vault inside simulated user home tree fails
        let home_vault = fake_home.join("Notes");
        std::fs::create_dir_all(&home_vault).unwrap();
        let res = validate_automation_isolation_with(
            |k| match k {
                "HOME" => Some(fake_home.clone()),
                "HORTUS_CONFIG_DIR" => Some(cfg.clone()),
                "HORTUS_CACHE_DIR" => Some(cache.clone()),
                "HORTUS_DATA_DIR" => Some(data.clone()),
                _ => None,
            },
            &sys_tmp,
            &[home_vault.as_path()],
        );
        assert!(res.is_err(), "vault inside HOME must be rejected");

        // 5. Nix sandbox (HOME == TMPDIR) allows sibling subdir but still rejects HOME/.local/share
        let nix_home = tmp.path();
        let res_ok = validate_automation_isolation_with(
            |k| match k {
                "HOME" => Some(nix_home.to_path_buf()),
                "HORTUS_CONFIG_DIR" => Some(cfg.clone()),
                "HORTUS_CACHE_DIR" => Some(cache.clone()),
                "HORTUS_DATA_DIR" => Some(data.clone()),
                _ => None,
            },
            nix_home,
            &[vault.as_path()],
        );
        assert!(
            res_ok.is_ok(),
            "Nix sandbox HOME==TMPDIR should allow isolated subdir: {res_ok:?}"
        );
        let nix_default_data = nix_home.join(".local/share/hortus");
        let res_bad = validate_automation_isolation_with(
            |k| match k {
                "HOME" => Some(nix_home.to_path_buf()),
                "HORTUS_CONFIG_DIR" => Some(cfg.clone()),
                "HORTUS_CACHE_DIR" => Some(cache.clone()),
                "HORTUS_DATA_DIR" => Some(nix_default_data.clone()),
                _ => None,
            },
            nix_home,
            &[vault.as_path()],
        );
        assert!(
            res_bad.is_err(),
            "HOME/.local/share must be rejected even when HOME==TMPDIR"
        );

        // 6. Path equal to temp root itself or path traversal escaping temp root fails
        let res_root = validate_automation_isolation_with(
            |k| match k {
                "HOME" => Some(fake_home.clone()),
                "HORTUS_CONFIG_DIR" => Some(sys_tmp.clone()),
                "HORTUS_CACHE_DIR" => Some(cache.clone()),
                "HORTUS_DATA_DIR" => Some(data.clone()),
                _ => None,
            },
            &sys_tmp,
            &[vault.as_path()],
        );
        assert!(res_root.is_err(), "temp root itself must be rejected");
    }

    #[test]
    fn f05_f19_preflight_blocks_before_writes_and_rejects_home_restore_vaults() {
        let tmp = tempfile::tempdir().unwrap();
        let fake_home = tmp.path().join("fake-home");
        let home_vault = fake_home.join("vault");
        let sandbox = tmp.path().join("sandbox");
        let cfg = sandbox.join("config");
        let cache = sandbox.join("cache");
        let data = sandbox.join("data");
        let iso_vault = sandbox.join("vault");
        for d in [&fake_home, &home_vault, &cfg, &cache, &data, &iso_vault] {
            std::fs::create_dir_all(d).unwrap();
        }
        let sys_tmp = std::env::temp_dir();

        // 1. --terminal-agent-json without HORTUS_*_DIR fails preflight with zero files created in HOME
        let term_opts = CliOptions {
            vault: Some(iso_vault.clone()),
            terminal_agent_json: Some(sandbox.join("report.json")),
            ..Default::default()
        };
        let res = preflight_cli_isolation_with(
            &term_opts,
            |k| match k {
                "HOME" => Some(fake_home.clone()),
                _ => None,
            },
            &sys_tmp,
        );
        assert!(res.is_err(), "unset HORTUS_*_DIR must fail preflight");
        assert!(
            !fake_home.join(".config").exists(),
            "preflight failure must not create HOME/.config"
        );
        assert!(
            !fake_home.join(".cache").exists(),
            "preflight failure must not create HOME/.cache"
        );
        assert!(
            !fake_home.join(".local").exists(),
            "preflight failure must not create HOME/.local"
        );

        // 2. --restore-session-json rejects session.toml windows[*].path pointing inside HOME
        let session_path = cache.join("session.toml");
        std::fs::write(
            &session_path,
            format!(
                "last_vault = \"{}\"\n\n[[windows]]\nid = \"win-1\"\npath = \"{}\"\ntabs = [\"note.md\"]\n",
                home_vault.display(),
                home_vault.display()
            ),
        )
        .unwrap();
        let restore_opts = CliOptions {
            restore_session_json: Some(sandbox.join("restore.json")),
            ..Default::default()
        };
        let env_lookup = |k: &str| match k {
            "HOME" => Some(fake_home.clone()),
            "HORTUS_CONFIG_DIR" => Some(cfg.clone()),
            "HORTUS_CACHE_DIR" => Some(cache.clone()),
            "HORTUS_DATA_DIR" => Some(data.clone()),
            _ => None,
        };
        let res_home_win = preflight_cli_isolation_with(&restore_opts, env_lookup, &sys_tmp);
        assert!(
            res_home_win.is_err(),
            "session.toml windows[*].path inside HOME must be rejected"
        );

        // 3. --restore-session-json rejects legacy session.toml last_vault inside HOME
        std::fs::write(
            &session_path,
            format!("last_vault = \"{}\"\n", home_vault.display()),
        )
        .unwrap();
        let res_legacy = preflight_cli_isolation_with(&restore_opts, env_lookup, &sys_tmp);
        assert!(
            res_legacy.is_err(),
            "legacy session.toml last_vault inside HOME must be rejected"
        );

        // 4. --restore-session-json allows isolated sandbox vault + nonexistent /tmp entry
        std::fs::write(
            &session_path,
            format!(
                "last_vault = \"{}\"\n\n[[windows]]\nid = \"win-1\"\npath = \"{}\"\ntabs = [\"alpha.md\"]\n\n[[windows]]\nid = \"missing\"\npath = \"/tmp/hortus-nonexistent-vault-test\"\ntabs = [\"ghost.md\"]\n",
                iso_vault.display(),
                iso_vault.display()
            ),
        )
        .unwrap();
        let res_ok = preflight_cli_isolation_with(&restore_opts, env_lookup, &sys_tmp);
        assert!(
            res_ok.is_ok(),
            "isolated session.toml vaults should pass preflight: {res_ok:?}"
        );
    }
}
