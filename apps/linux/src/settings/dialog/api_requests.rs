// Hortus - Linux GTK4 + libadwaita 原生界面
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! 设置页 API 配置档显式网络请求（拉取模型列表与测试连接）、精细作用域取消与弹出层管理。

use super::{SettingsDialog, SettingsInner};
use crate::agent::protocol_bridge::current_process_proxy_env;
use crate::i18n::{Key, fmt1, tr};
use crate::services::api_secret_store::ApiSecretStore;
use crate::settings::agent_profile_form::{
    EditableProfile, format_api_probe_elapsed, is_local_api_base_url, localize_api_error_key,
    parse_optional_max_steps, parse_optional_max_tokens, parse_optional_temperature,
    resolve_api_proxy_for_request, validate_api_base_url,
};
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use hortus_ffi::{
    ApiAgentRuntimeHandle, ApiConnectionConfigInfo, ApiProbeResultInfo, ApiProviderFormat,
    ApiRequestCancellation, CoreError,
};
use std::rc::Rc;
use std::sync::Arc;

/// API Agent 运行时工厂接缝：生产使用 `ApiAgentRuntimeHandle::new()`，测试注入 `new_mock(...)`。
pub trait ApiRuntimeFactory: Send + Sync {
    fn build(&self) -> Result<Arc<ApiAgentRuntimeHandle>, CoreError>;
}

pub struct LiveApiRuntimeFactory;

impl ApiRuntimeFactory for LiveApiRuntimeFactory {
    fn build(&self) -> Result<Arc<ApiAgentRuntimeHandle>, CoreError> {
        Ok(ApiAgentRuntimeHandle::new())
    }
}

#[derive(Clone, Debug)]
pub(super) enum ApiProbeFeedback {
    Success(ApiProbeResultInfo),
    Error(String),
}

enum ApiKeySource {
    Inline(String),
    Store {
        store: Arc<dyn ApiSecretStore>,
        profile_id: String,
    },
}

struct ApiConnectionPrep {
    format: ApiProviderFormat,
    base_url: String,
    proxy_mode: hortus_ffi::AgentProxyMode,
    proxy_url: Option<String>,
    key_source: ApiKeySource,
}

fn resolve_api_connection_config(
    prep: ApiConnectionPrep,
) -> Result<ApiConnectionConfigInfo, String> {
    let api_key = match prep.key_source {
        ApiKeySource::Inline(k) => k,
        ApiKeySource::Store { store, profile_id } => match store.read_key(&profile_id) {
            Ok(Some(k)) => k,
            Ok(None) => String::new(),
            Err(_) => return Err(tr(Key::SettingsApiKeyReadFailed).to_string()),
        },
    };
    Ok(ApiConnectionConfigInfo {
        format: prep.format,
        base_url: prep.base_url,
        api_key,
        proxy_mode: prep.proxy_mode,
        proxy_url: prep.proxy_url,
        connect_timeout_ms: None,
        first_byte_timeout_ms: None,
        idle_timeout_ms: None,
    })
}

impl SettingsDialog {
    pub(super) fn cancel_api_models_popup(inner: &Rc<SettingsInner>) {
        let source = inner.state.borrow_mut().api_popup_source.take();
        if let Some(src) = source {
            src.remove();
        }
        inner.api_models_popover.popdown();
    }

    /// 仅取消 API 探测请求并清空探测结果，保留在途或已加载的模型列表。
    pub(super) fn cancel_api_probe(inner: &Rc<SettingsInner>) {
        {
            let mut st = inner.state.borrow_mut();
            if let Some(cancel) = st.api_probe_cancel.take() {
                cancel.cancel();
                #[cfg(test)]
                {
                    st.api_probe_cancel_triggered = true;
                }
            }
            st.api_probe_gen = st.api_probe_gen.wrapping_add(1);
            st.api_probe_testing = false;
            st.api_probe_result = None;
        }
        Self::sync_conn_test_ui(inner);
    }

    /// 取消全部 API 请求（探测与拉取模型），并按需清空当前配置档的模型列表缓存显示。
    pub(super) fn cancel_all_api_requests(
        inner: &Rc<SettingsInner>,
        clear_models_for: Option<&str>,
    ) {
        Self::cancel_api_models_popup(inner);
        {
            let mut st = inner.state.borrow_mut();
            if let Some(cancel) = st.api_probe_cancel.take() {
                cancel.cancel();
                #[cfg(test)]
                {
                    st.api_probe_cancel_triggered = true;
                }
            }
            st.api_probe_gen = st.api_probe_gen.wrapping_add(1);
            st.api_probe_testing = false;
            st.api_probe_result = None;

            if let Some(cancel) = st.api_models_cancel.take() {
                cancel.cancel();
            }
            st.api_models_gen = st.api_models_gen.wrapping_add(1);
            st.api_models_loading = false;

            if let Some(profile_id) = clear_models_for {
                st.api_models_list.remove(profile_id);
                st.api_models_empty.remove(profile_id);
                st.api_models_error.remove(profile_id);
                st.services.api_models_cache.remove_profile(profile_id);
            }
        }
        Self::sync_api_models_ui(inner);
        Self::sync_conn_test_ui(inner);
    }

    pub(super) fn selected_api_profile(
        inner: &SettingsInner,
    ) -> Option<(usize, hortus_config::ApiAgentProfile)> {
        let st = inner.state.borrow();
        let idx = st.selected_profile?;
        match st.profiles.get(idx) {
            Some(EditableProfile::Api(api)) => Some((idx, api.clone())),
            _ => None,
        }
    }

    fn apply_api_key_status_ui(
        inner: &SettingsInner,
        saved_res: Result<bool, ()>,
        draft_non_empty: bool,
        is_local: bool,
    ) {
        inner
            .api_key_status_label
            .remove_css_class("hortus-settings-probe-err");
        inner
            .api_key_status_label
            .remove_css_class("hortus-settings-probe-ok");
        inner.api_key_status_label.add_css_class("dim-label");

        let (label_text, show_clear) = match saved_res {
            Err(()) => {
                inner.api_key_status_label.remove_css_class("dim-label");
                inner
                    .api_key_status_label
                    .add_css_class("hortus-settings-probe-err");
                (tr(Key::SettingsApiKeyReadFailed), draft_non_empty)
            }
            Ok(has_saved) => {
                if draft_non_empty {
                    (tr(Key::SettingsApiKeyPendingSave), true)
                } else if has_saved {
                    (tr(Key::SettingsApiKeyStored), true)
                } else if is_local {
                    (tr(Key::SettingsApiKeyLocalOptional), false)
                } else {
                    (tr(Key::SettingsApiKeyPendingSave), false)
                }
            }
        };
        inner.api_key_status_label.set_label(label_text);
        inner.api_key_clear_btn.set_visible(show_clear);
    }

    pub(super) fn refresh_api_key_status_for_selected(inner: &Rc<SettingsInner>) {
        let Some((_, api)) = Self::selected_api_profile(inner) else {
            inner.api_key_status_row.set_visible(false);
            return;
        };
        inner.api_key_status_row.set_visible(true);
        let is_local = is_local_api_base_url(&api.base_url);
        let (store, removed, draft_non_empty, cached_status, status_gen) = {
            let mut st = inner.state.borrow_mut();
            let draft_non_empty = st
                .api_key_drafts
                .get(&api.id)
                .is_some_and(|s| !s.is_empty());
            let removed = st.api_key_removals.contains(&api.id);
            let cached_status = st.api_key_stored_cache.get(&api.id).copied();
            if draft_non_empty || removed || cached_status.is_some() {
                (
                    None,
                    removed,
                    draft_non_empty,
                    cached_status,
                    st.api_key_status_gen,
                )
            } else {
                st.api_key_status_gen = st.api_key_status_gen.wrapping_add(1);
                (
                    Some(Arc::clone(&st.services.api_secrets)),
                    false,
                    false,
                    None,
                    st.api_key_status_gen,
                )
            }
        };

        // 有非空草稿、已标记清除或已有内存缓存时，严格零磁盘 I/O 直接刷新 UI。
        if draft_non_empty {
            Self::apply_api_key_status_ui(inner, Ok(false), true, is_local);
            return;
        }
        if removed {
            Self::apply_api_key_status_ui(inner, Ok(false), false, is_local);
            return;
        }
        if let Some(cached) = cached_status {
            Self::apply_api_key_status_ui(inner, cached, false, is_local);
            return;
        }

        // 首次查询该配置档的磁盘密钥存在性：先展示非阻塞占位态，再在后台线程池读盘并按代次校验回填。
        Self::apply_api_key_status_ui(inner, Ok(false), false, is_local);
        let Some(store) = store else { return };
        let profile_id = api.id.clone();
        let weak = Rc::downgrade(inner);
        glib::MainContext::default().spawn_local(async move {
            let pid_bg = profile_id.clone();
            let res = gio::spawn_blocking(move || {
                store
                    .read_key(&pid_bg)
                    .map(|opt| opt.is_some())
                    .map_err(|_| ())
            })
            .await
            .unwrap_or(Err(()));

            let Some(this) = weak.upgrade() else { return };
            let should_apply = {
                let mut st = this.state.borrow_mut();
                if st.api_key_status_gen != status_gen {
                    return;
                }
                st.api_key_stored_cache.insert(profile_id.clone(), res);
                let draft_now = st
                    .api_key_drafts
                    .get(&profile_id)
                    .is_some_and(|s| !s.is_empty());
                let removed_now = st.api_key_removals.contains(&profile_id);
                st.selected_profile
                    .and_then(|idx| st.profiles.get(idx))
                    .and_then(EditableProfile::as_api)
                    .filter(|cur| cur.id == profile_id)
                    .map(|cur| (draft_now, removed_now, is_local_api_base_url(&cur.base_url)))
            };
            if let Some((draft_now, removed_now, is_local_now)) = should_apply {
                let effective = if removed_now { Ok(false) } else { res };
                Self::apply_api_key_status_ui(&this, effective, draft_now, is_local_now);
            }
        });
    }

    pub(super) fn sync_api_models_ui(inner: &Rc<SettingsInner>) {
        let Some((_, api)) = Self::selected_api_profile(inner) else {
            inner.api_models_spinner.set_visible(false);
            inner.api_models_spinner.set_spinning(false);
            inner.api_models_cancel_btn.set_visible(false);
            inner.api_fetch_models_btn.set_sensitive(false);
            inner.api_model_status_row.set_visible(false);
            return;
        };
        let (loading, models_opt, was_empty, err_opt) = {
            let st = inner.state.borrow();
            let models_opt = st
                .api_models_list
                .get(&api.id)
                .cloned()
                .or_else(|| st.services.api_models_cache.models(&api.id));
            (
                st.api_models_loading,
                models_opt,
                st.api_models_empty.get(&api.id).copied().unwrap_or(false),
                st.api_models_error.get(&api.id).cloned(),
            )
        };
        let url_non_empty = !inner.api_base_url_entry.text().trim().is_empty();
        inner
            .api_fetch_models_btn
            .set_sensitive(url_non_empty && !loading);
        inner.api_fetch_models_btn.set_label(if loading {
            tr(Key::SettingsApiFetchingModels)
        } else {
            tr(Key::SettingsApiFetchModelsBtn)
        });
        inner.api_models_spinner.set_visible(loading);
        inner.api_models_spinner.set_spinning(loading);
        inner.api_models_cancel_btn.set_visible(loading);

        if let Some(err_msg) = err_opt {
            inner.api_model_status_row.set_visible(true);
            inner.api_loaded_models_btn.set_visible(false);
            inner.api_model_hint_label.set_visible(true);
            inner.api_model_hint_label.remove_css_class("dim-label");
            inner
                .api_model_hint_label
                .add_css_class("hortus-settings-probe-err");
            inner.api_model_hint_label.set_label(&err_msg);
        } else if let Some(models) = models_opt
            && !models.is_empty()
        {
            inner.api_model_status_row.set_visible(true);
            inner.api_model_hint_label.set_visible(false);
            inner.api_loaded_models_btn.set_visible(true);
            inner
                .api_loaded_models_btn
                .set_label(&fmt1(Key::SettingsApiLoadedModelsCount, models.len()));
            Self::rebuild_api_models_popover(inner, &models);
        } else if was_empty {
            inner.api_model_status_row.set_visible(true);
            inner.api_loaded_models_btn.set_visible(false);
            inner.api_model_hint_label.set_visible(true);
            inner
                .api_model_hint_label
                .remove_css_class("hortus-settings-probe-err");
            inner.api_model_hint_label.add_css_class("dim-label");
            inner
                .api_model_hint_label
                .set_label(tr(Key::SettingsApiModelsEmpty));
        } else {
            inner.api_model_status_row.set_visible(false);
            inner.api_loaded_models_btn.set_visible(false);
            inner.api_model_hint_label.set_visible(false);
        }
    }

    pub(super) fn rebuild_api_models_popover(inner: &Rc<SettingsInner>, models: &[String]) {
        inner.state.borrow_mut().api_models_popover_items = models.to_vec();
        Self::filter_api_models_popover(inner, &inner.api_models_search.text());
    }

    pub(super) fn filter_api_models_popover(inner: &Rc<SettingsInner>, query: &str) {
        while let Some(child) = inner.api_models_list_box.first_child() {
            inner.api_models_list_box.remove(&child);
        }
        let needle = query.trim().to_ascii_lowercase();
        let items = inner.state.borrow().api_models_popover_items.clone();
        let mut shown = 0usize;
        for model in items {
            if !needle.is_empty() && !model.to_ascii_lowercase().contains(&needle) {
                continue;
            }
            let lbl = gtk4::Label::new(Some(&model));
            lbl.set_xalign(0.0);
            lbl.set_hexpand(true);
            lbl.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
            let btn = gtk4::Button::builder().child(&lbl).build();
            btn.add_css_class("flat");
            let weak = Rc::downgrade(inner);
            let chosen = model.clone();
            btn.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.api_models_popover.popdown();
                    this.api_model_entry.set_text(&chosen);
                }
            });
            inner.api_models_list_box.append(&btn);
            shown += 1;
        }
        if shown == 0 {
            let empty = gtk4::Label::new(Some(tr(Key::AgentControlNoMatchingModels)));
            empty.add_css_class("caption");
            empty.add_css_class("dim-label");
            empty.set_margin_top(6);
            empty.set_margin_bottom(6);
            inner.api_models_list_box.append(&empty);
        }
    }

    fn prepare_api_connection_request(
        inner: &Rc<SettingsInner>,
        api: &hortus_config::ApiAgentProfile,
    ) -> Result<ApiConnectionPrep, String> {
        let base_url = validate_api_base_url(&api.base_url)
            .map_err(|()| tr(Key::SettingsApiValidationBaseUrl).to_string())?;
        let format = if api.format == "anthropic" {
            ApiProviderFormat::Anthropic
        } else {
            ApiProviderFormat::OpenAi
        };
        let process_env = current_process_proxy_env();
        let login_proxy_env = inner.state.borrow().login_proxy_env.clone();
        let (proxy_mode, proxy_url) = resolve_api_proxy_for_request(
            api.proxy.as_ref(),
            &base_url,
            &process_env,
            &login_proxy_env,
        )
        .map_err(|key| tr(key).to_string())?;

        let (store, draft, removed) = {
            let st = inner.state.borrow();
            (
                Arc::clone(&st.services.api_secrets),
                st.api_key_drafts.get(&api.id).cloned(),
                st.api_key_removals.contains(&api.id),
            )
        };
        let key_source = if let Some(d) = draft
            && !d.trim().is_empty()
        {
            ApiKeySource::Inline(d.trim().to_string())
        } else if removed {
            ApiKeySource::Inline(String::new())
        } else {
            ApiKeySource::Store {
                store,
                profile_id: api.id.clone(),
            }
        };
        Ok(ApiConnectionPrep {
            format,
            base_url,
            proxy_mode,
            proxy_url,
            key_source,
        })
    }

    pub(super) fn sync_api_conn_test_ui(inner: &Rc<SettingsInner>) {
        let Some((_, _api)) = Self::selected_api_profile(inner) else {
            return;
        };
        let (testing, result) = {
            let st = inner.state.borrow();
            (st.api_probe_testing, st.api_probe_result.clone())
        };
        let can_test = !inner.api_base_url_entry.text().trim().is_empty()
            && !inner.api_model_entry.text().trim().is_empty();
        inner.conn_test_btn.set_sensitive(can_test && !testing);
        inner.conn_spinner.set_visible(testing);
        inner.conn_spinner.set_spinning(testing);
        inner.conn_testing_label.set_visible(testing);
        inner.conn_cancel_btn.set_visible(testing);

        while let Some(child) = inner.conn_caps_box.first_child() {
            inner.conn_caps_box.remove(&child);
        }
        inner.conn_caps_box.set_visible(false);

        for cls in [
            "hortus-settings-probe-ok",
            "hortus-settings-conn-warn",
            "hortus-settings-probe-err",
        ] {
            inner.conn_result_icon.remove_css_class(cls);
            inner.conn_result_label.remove_css_class(cls);
        }

        let Some(feedback) = result else {
            inner.conn_result_box.set_visible(false);
            inner.conn_result_label.set_label("");
            return;
        };

        inner.conn_result_box.set_visible(true);
        match feedback {
            ApiProbeFeedback::Success(info) => {
                inner
                    .conn_result_icon
                    .set_icon_name(Some("object-select-symbolic"));
                inner
                    .conn_result_icon
                    .add_css_class("hortus-settings-probe-ok");
                inner
                    .conn_result_label
                    .add_css_class("hortus-settings-probe-ok");
                let elapsed = format_api_probe_elapsed(info.elapsed_ms);
                inner
                    .conn_result_label
                    .set_label(&format!("{} · {elapsed}", info.model));

                let mut chips = vec![tr(Key::SettingsCapabilityStreaming)];
                if info.capabilities.load_session || info.capabilities.resume_session {
                    chips.push(tr(Key::SettingsCapabilityResume));
                }
                if info.capabilities.interactive_approval {
                    chips.push(tr(Key::SettingsCapabilityApproval));
                }
                if info.capabilities.read_only {
                    chips.push(tr(Key::SettingsCapabilityReadOnly));
                }
                for text in chips {
                    let chip = gtk4::Label::new(Some(text));
                    chip.add_css_class("hortus-settings-cap-chip");
                    inner.conn_caps_box.append(&chip);
                }
                inner.conn_caps_box.set_visible(true);
            }
            ApiProbeFeedback::Error(msg) => {
                inner
                    .conn_result_icon
                    .set_icon_name(Some("dialog-warning-symbolic"));
                inner
                    .conn_result_icon
                    .add_css_class("hortus-settings-conn-warn");
                inner
                    .conn_result_label
                    .add_css_class("hortus-settings-conn-warn");
                inner.conn_result_label.set_label(&msg);
            }
        }
    }

    pub(super) fn start_api_connection_test_impl(inner: &Rc<SettingsInner>) {
        Self::cancel_api_probe(inner);
        Self::sync_selected_profile_from_fields(inner, false);
        let Some((_, api)) = Self::selected_api_profile(inner) else {
            return;
        };
        let model = api.model.trim().to_string();
        if model.is_empty() {
            inner.state.borrow_mut().api_probe_result = Some(ApiProbeFeedback::Error(
                tr(Key::SettingsApiValidationModelMissing).to_string(),
            ));
            Self::sync_conn_test_ui(inner);
            return;
        }
        // Check advanced values locally before probing if invalid.
        if parse_optional_temperature(&inner.api_temp_entry.text()).is_err() {
            inner.state.borrow_mut().api_probe_result = Some(ApiProbeFeedback::Error(
                tr(Key::SettingsApiValidationTemperature).to_string(),
            ));
            Self::sync_conn_test_ui(inner);
            return;
        }
        if parse_optional_max_tokens(&inner.api_max_tokens_entry.text()).is_err() {
            inner.state.borrow_mut().api_probe_result = Some(ApiProbeFeedback::Error(
                tr(Key::SettingsApiValidationMaxTokens).to_string(),
            ));
            Self::sync_conn_test_ui(inner);
            return;
        }
        if parse_optional_max_steps(&inner.api_max_steps_entry.text()).is_err() {
            inner.state.borrow_mut().api_probe_result = Some(ApiProbeFeedback::Error(
                tr(Key::SettingsApiValidationMaxSteps).to_string(),
            ));
            Self::sync_conn_test_ui(inner);
            return;
        }
        let prep = match Self::prepare_api_connection_request(inner, &api) {
            Ok(prep) => prep,
            Err(err_msg) => {
                inner.state.borrow_mut().api_probe_result = Some(ApiProbeFeedback::Error(err_msg));
                Self::sync_conn_test_ui(inner);
                return;
            }
        };

        let cancel = ApiRequestCancellation::new();
        let (factory, test_gen) = {
            let mut st = inner.state.borrow_mut();
            st.api_probe_gen = st.api_probe_gen.wrapping_add(1);
            st.api_probe_testing = true;
            st.api_probe_cancel = Some(Arc::clone(&cancel));
            st.api_probe_result = None;
            #[cfg(test)]
            {
                st.api_probe_cancel_triggered = false;
            }
            (Arc::clone(&st.api_runtime_factory), st.api_probe_gen)
        };
        Self::sync_conn_test_ui(inner);

        let weak = Rc::downgrade(inner);
        glib::MainContext::default().spawn_local(async move {
            let cancel_bg = Arc::clone(&cancel);
            let outcome = gio::spawn_blocking(move || {
                let config = match resolve_api_connection_config(prep) {
                    Ok(cfg) => cfg,
                    Err(msg) => return ApiProbeFeedback::Error(msg),
                };
                let runtime = match factory.build() {
                    Ok(rt) => rt,
                    Err(err) => {
                        return ApiProbeFeedback::Error(
                            tr(localize_api_error_key(&err.to_string())).to_string(),
                        );
                    }
                };
                match runtime.probe_api(config, model, cancel_bg) {
                    Ok(info) => ApiProbeFeedback::Success(info),
                    Err(err) => ApiProbeFeedback::Error(
                        tr(localize_api_error_key(&err.to_string())).to_string(),
                    ),
                }
            })
            .await
            .unwrap_or_else(|_| {
                ApiProbeFeedback::Error(tr(Key::AgentApiErrNetworkError).to_string())
            });

            let Some(this) = weak.upgrade() else { return };
            let is_current = {
                let st = this.state.borrow();
                st.api_probe_gen == test_gen
            };
            if !is_current {
                return;
            }
            {
                let mut st = this.state.borrow_mut();
                st.api_probe_testing = false;
                st.api_probe_cancel = None;
                st.api_probe_result = Some(outcome);
            }
            Self::sync_conn_test_ui(&this);
        });
    }

    pub(super) fn start_api_models_fetch_impl(inner: &Rc<SettingsInner>) {
        Self::cancel_api_models_popup(inner);
        Self::sync_selected_profile_from_fields(inner, false);
        let Some((_, api)) = Self::selected_api_profile(inner) else {
            return;
        };
        {
            let mut st = inner.state.borrow_mut();
            if let Some(prev) = st.api_models_cancel.take() {
                prev.cancel();
            }
            st.api_models_gen = st.api_models_gen.wrapping_add(1);
            st.api_models_loading = false;
            st.api_models_error.remove(&api.id);
            st.api_models_empty.remove(&api.id);
        }

        let prep = match Self::prepare_api_connection_request(inner, &api) {
            Ok(prep) => prep,
            Err(err_msg) => {
                inner
                    .state
                    .borrow_mut()
                    .api_models_error
                    .insert(api.id.clone(), err_msg);
                Self::sync_api_models_ui(inner);
                return;
            }
        };

        let cancel = ApiRequestCancellation::new();
        let (factory, fetch_gen, profile_id) = {
            let mut st = inner.state.borrow_mut();
            st.api_models_gen = st.api_models_gen.wrapping_add(1);
            st.api_models_loading = true;
            st.api_models_cancel = Some(Arc::clone(&cancel));
            (
                Arc::clone(&st.api_runtime_factory),
                st.api_models_gen,
                api.id.clone(),
            )
        };
        Self::sync_api_models_ui(inner);

        let weak = Rc::downgrade(inner);
        glib::MainContext::default().spawn_local(async move {
            let cancel_bg = Arc::clone(&cancel);
            let outcome: Result<Vec<String>, String> = gio::spawn_blocking(move || {
                let config = resolve_api_connection_config(prep)?;
                let runtime = factory
                    .build()
                    .map_err(|err| tr(localize_api_error_key(&err.to_string())).to_string())?;
                let res = runtime
                    .list_api_models(config, cancel_bg)
                    .map_err(|err| tr(localize_api_error_key(&err.to_string())).to_string())?;
                Ok(res.models)
            })
            .await
            .unwrap_or_else(|_| Err(tr(Key::AgentApiErrNetworkError).to_string()));

            let Some(this) = weak.upgrade() else { return };
            let is_current = {
                let st = this.state.borrow();
                st.api_models_gen == fetch_gen
            };
            if !is_current {
                return;
            }
            let should_popup = {
                let mut st = this.state.borrow_mut();
                st.api_models_loading = false;
                st.api_models_cancel = None;
                match outcome {
                    Ok(models) if models.is_empty() => {
                        st.api_models_list.remove(&profile_id);
                        st.api_models_error.remove(&profile_id);
                        st.api_models_empty.insert(profile_id.clone(), true);
                        st.services.api_models_cache.remove_profile(&profile_id);
                        false
                    }
                    Ok(models) => {
                        st.api_models_error.remove(&profile_id);
                        st.api_models_empty.remove(&profile_id);
                        st.api_models_list
                            .insert(profile_id.clone(), models.clone());
                        st.services.api_models_cache.set_models(&profile_id, models);
                        true
                    }
                    Err(msg) => {
                        st.api_models_error.insert(profile_id.clone(), msg);
                        false
                    }
                }
            };
            Self::sync_api_models_ui(&this);
            if should_popup {
                let pop_weak = Rc::downgrade(&this);
                let src = glib::idle_add_local_once(move || {
                    if let Some(now) = pop_weak.upgrade() {
                        now.state.borrow_mut().api_popup_source = None;
                        if Self::selected_api_profile(&now).is_some()
                            && now.api_model_suffix.is_mapped()
                        {
                            now.api_models_search.set_text("");
                            now.api_models_popover.popup();
                        }
                    }
                });
                this.state.borrow_mut().api_popup_source = Some(src);
            }
        });
    }
}
