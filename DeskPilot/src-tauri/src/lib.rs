pub mod acp_subagent;
pub mod api_bridge;
pub mod async_sidecar;
pub mod auto_gear;
pub mod browser_host;
pub mod config;
pub mod desktop_host;
pub mod live_duplex;
pub mod loop_runner;
pub mod media_inspector;
pub mod playbook_store;
pub mod providers;
pub mod safety_judge;
pub mod window_choreographer;

use acp_subagent::{
    pick_local_folder_dialog, AcpAgentConfig, AcpDispatchRequest, AcpNativeSessionEntry,
    AcpOptionCatalog, AcpProbeResult, AcpProjectConfig, AcpSessionRecord, AcpStateSnapshot,
    AcpSubagentManager,
};
use api_bridge::spawn_local_api_bridge;
use browser_host::{BrowserStateSnapshot, BrowserTabManager, CHROME_COLLAPSED_HEIGHT};
use config::{
    AppConfig, BrowserPreferences, CaptureVisibilityMode, CredentialStatus, SafetyGuardLevel,
};
use live_duplex::{LiveCoworkFrame, LiveDuplexManager, LiveDuplexSnapshot, WebRtcSessionHandshake};
use loop_runner::{
    CuaLoopRunner, GateDecisionPayload, LiveProposalDecision, RunTaskRequest, RuntimeSnapshot,
    TaskReceipt,
};
use media_inspector::ReplayDiagnosisReport;
use playbook_store::PlaybookEntry;
use providers::registry::{model_catalog, ModelCatalogEntry};
use providers::types::ExecutionMode;
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{
    webview::WebviewBuilder, window::WindowBuilder, Emitter, LogicalPosition, LogicalSize, Manager,
    PhysicalPosition, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent,
};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};
use window_choreographer::{
    bind_copilot_owner, compute_default_copilot_rect, configure_desktop_fx_overlay,
    set_desktop_fx_visible_no_activate, sync_capture_visibility, BROWSER_CHROME_WEBVIEW,
    BROWSER_MAIN_WINDOW, COPILOT_WINDOW, DEFAULT_POD_HEIGHT, DEFAULT_POD_WIDTH, DESKTOP_FX_WINDOW,
};

struct ManagedApp {
    config: AppConfig,
    tabs: Arc<BrowserTabManager>,
    runner: Arc<CuaLoopRunner>,
    acp: Arc<AcpSubagentManager>,
    live_duplex: Arc<LiveDuplexManager>,
}

#[derive(Serialize)]
struct BootstrapInfo {
    credentials: CredentialStatus,
    models: Vec<ModelCatalogEntry>,
    emergency_hotkey: &'static str,
    ptt_hotkey: &'static str,
    mic_hotkey: &'static str,
    browser_prefs: BrowserPreferences,
}

#[tauri::command]
fn get_bootstrap_info(state: State<'_, ManagedApp>) -> BootstrapInfo {
    let snap = state.tabs.snapshot();
    BootstrapInfo {
        credentials: state.config.status(),
        models: model_catalog(),
        emergency_hotkey: "Ctrl+Shift+Space",
        ptt_hotkey: "Alt+Space",
        mic_hotkey: "Alt+M",
        browser_prefs: snap.prefs,
    }
}

#[tauri::command]
fn save_api_credentials(
    state: State<'_, ManagedApp>,
    openai_api_key: Option<String>,
    gemini_api_key: Option<String>,
) -> Result<CredentialStatus, String> {
    state.config.save_api_keys(openai_api_key, gemini_api_key)
}

#[tauri::command]
async fn pick_and_set_data_dir(
    state: State<'_, ManagedApp>,
) -> Result<Option<CredentialStatus>, String> {
    let picked = pick_local_folder_dialog().await?;
    let Some(folder_str) = picked else {
        return Ok(None);
    };
    let next_status = state
        .config
        .set_next_data_root_dir(std::path::Path::new(&folder_str))?;
    Ok(Some(next_status))
}

#[tauri::command]
fn open_data_dir(state: State<'_, ManagedApp>) -> Result<(), String> {
    let st = state.config.status();
    let target = st
        .pending_data_root_dir
        .unwrap_or_else(|| st.data_root_dir.clone());
    let _ = std::fs::create_dir_all(&target);
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer.exe")
            .arg(&target)
            .spawn()
            .map_err(|e| format!("打开数据目录失败: {e}"))?;
    }
    Ok(())
}

#[tauri::command]
async fn get_runtime_snapshot(state: State<'_, ManagedApp>) -> Result<RuntimeSnapshot, String> {
    Ok(state.runner.snapshot().await)
}

#[tauri::command]
async fn start_cua_task(
    state: State<'_, ManagedApp>,
    mut request: RunTaskRequest,
) -> Result<TaskReceipt, String> {
    request.non_interactive = false;
    state.runner.run_task(request).await
}

#[tauri::command]
async fn append_cua_instruction(
    state: State<'_, ManagedApp>,
    run_id: u64,
    instruction: String,
    from_voice: Option<bool>,
) -> Result<RuntimeSnapshot, String> {
    state
        .runner
        .append_instruction_with_source(run_id, instruction, false, from_voice.unwrap_or(false))
        .await
}

#[tauri::command]
async fn pause_cua_for_voice_hold(state: State<'_, ManagedApp>) -> Result<bool, String> {
    Ok(state.runner.request_voice_hold_takeover().await)
}

#[tauri::command]
async fn stop_cua_task(state: State<'_, ManagedApp>) -> Result<(), String> {
    state
        .runner
        .request_emergency_stop("用户在界面点击了紧急停止")
        .await;
    Ok(())
}

#[tauri::command]
async fn pause_for_takeover(state: State<'_, ManagedApp>) -> Result<(), String> {
    state.runner.request_manual_takeover_pause().await;
    Ok(())
}

#[tauri::command]
async fn resolve_user_gate(
    webview: tauri::Webview,
    state: State<'_, ManagedApp>,
    payload: GateDecisionPayload,
) -> Result<(), String> {
    if webview.label() != COPILOT_WINDOW {
        return Err("请在领航舱确认".into());
    }
    state.runner.resolve_gate(payload).await
}

#[tauri::command]
async fn resolve_live_proposal(
    webview: tauri::Webview,
    state: State<'_, ManagedApp>,
    proposal_id: u64,
    decision: LiveProposalDecision,
) -> Result<RuntimeSnapshot, String> {
    if webview.label() != COPILOT_WINDOW {
        return Err("请在领航舱确认".into());
    }
    state
        .runner
        .resolve_live_proposal(proposal_id, decision)
        .await
}

#[tauri::command]
async fn reset_cua_session(state: State<'_, ManagedApp>) -> Result<RuntimeSnapshot, String> {
    Ok(state.runner.reset_session().await)
}

#[tauri::command]
async fn set_layout_mode(
    state: State<'_, ManagedApp>,
    mode: ExecutionMode,
) -> Result<RuntimeSnapshot, String> {
    state.runner.switch_mode_layout(mode).await
}

#[tauri::command]
async fn toggle_hud_compact(
    state: State<'_, ManagedApp>,
    compact: bool,
) -> Result<RuntimeSnapshot, String> {
    state.runner.set_hud_compact_mode(compact).await
}

#[tauri::command]
async fn set_copilot_pod_height(
    state: State<'_, ManagedApp>,
    height: f64,
) -> Result<RuntimeSnapshot, String> {
    state.runner.set_pod_height(height).await
}

#[tauri::command]
async fn summon_copilot(state: State<'_, ManagedApp>) -> Result<RuntimeSnapshot, String> {
    state.runner.summon_copilot().await
}

// ---- Runtime Preferences, Astra Replay Diagnosis, Playbooks & Live Duplex Commands ----

#[tauri::command]
async fn update_runtime_preferences(
    state: State<'_, ManagedApp>,
    capture_visibility: CaptureVisibilityMode,
    safety_level: SafetyGuardLevel,
    playbooks_auto_learn: bool,
) -> Result<RuntimeSnapshot, String> {
    state
        .runner
        .update_runtime_preferences(capture_visibility, safety_level, playbooks_auto_learn)
        .await
}

#[tauri::command]
async fn update_max_steps_budget(
    state: State<'_, ManagedApp>,
    max_steps: usize,
) -> Result<RuntimeSnapshot, String> {
    state.runner.update_max_steps_budget(max_steps).await
}

#[tauri::command]
async fn diagnose_cua_replay(
    state: State<'_, ManagedApp>,
    focus: Option<String>,
) -> Result<ReplayDiagnosisReport, String> {
    state.runner.diagnose_replay(focus).await
}

#[tauri::command]
async fn playbook_list(state: State<'_, ManagedApp>) -> Result<Vec<PlaybookEntry>, String> {
    Ok(state.runner.playbooks().list_all())
}

#[tauri::command]
async fn playbook_upsert(
    state: State<'_, ManagedApp>,
    entry: PlaybookEntry,
) -> Result<PlaybookEntry, String> {
    state.runner.playbooks().upsert(entry)
}

#[tauri::command]
async fn playbook_delete(
    state: State<'_, ManagedApp>,
    key: String,
) -> Result<Vec<PlaybookEntry>, String> {
    state.runner.playbooks().delete(&key)?;
    Ok(state.runner.playbooks().list_all())
}

#[tauri::command]
async fn transcribe_voice_command(
    state: State<'_, ManagedApp>,
    wav_b64: String,
) -> Result<String, String> {
    state.live_duplex.transcribe_voice_wav(&wav_b64).await
}

#[tauri::command]
async fn live_duplex_get_state(state: State<'_, ManagedApp>) -> Result<LiveDuplexSnapshot, String> {
    Ok(state.live_duplex.snapshot().await)
}

#[tauri::command]
async fn live_duplex_start(
    state: State<'_, ManagedApp>,
    muted: bool,
    engine: Option<String>,
    voice: Option<String>,
    screen_enabled: Option<bool>,
    resume_context: Option<bool>,
) -> Result<LiveDuplexSnapshot, String> {
    state
        .live_duplex
        .start_session(engine, voice, screen_enabled, resume_context, muted)
        .await
}

#[tauri::command]
async fn live_webrtc_create_session(
    state: State<'_, ManagedApp>,
    muted: bool,
    sdp_offer: String,
    voice: Option<String>,
    screen_enabled: Option<bool>,
    resume_context: Option<bool>,
) -> Result<WebRtcSessionHandshake, String> {
    state
        .live_duplex
        .create_openai_webrtc_session(
            &sdp_offer,
            voice,
            screen_enabled.unwrap_or(true),
            resume_context.unwrap_or(false),
            muted,
        )
        .await
}

#[tauri::command]
async fn live_webrtc_sync_state(
    state: State<'_, ManagedApp>,
    update: live_duplex::WebRtcUpdate,
) -> Result<LiveDuplexSnapshot, String> {
    Ok(state.live_duplex.sync_webrtc_client_event(update).await)
}

#[tauri::command]
async fn live_sleep_ready(state: State<'_, ManagedApp>, live_id: u64) -> Result<bool, String> {
    Ok(state.live_duplex.sleep_ready(live_id).await)
}

#[tauri::command]
async fn live_enter_zero_cost_sleep(
    state: State<'_, ManagedApp>,
    live_id: u64,
) -> Result<LiveDuplexSnapshot, String> {
    Ok(state.live_duplex.enter_zero_cost_sleep(live_id).await)
}

#[tauri::command]
async fn live_set_mic_muted(
    state: State<'_, ManagedApp>,
    live_id: u64,
    muted: bool,
) -> Result<LiveDuplexSnapshot, String> {
    Ok(state.live_duplex.set_mic_muted(live_id, muted).await)
}

#[tauri::command]
async fn live_capture_cowork_frame(
    state: State<'_, ManagedApp>,
) -> Result<LiveCoworkFrame, String> {
    state.live_duplex.capture_live_cowork_frame().await
}

#[tauri::command]
async fn live_set_screen_watch(
    state: State<'_, ManagedApp>,
    live_id: u64,
    enabled: bool,
    auto_standby: Option<bool>,
) -> Result<LiveDuplexSnapshot, String> {
    Ok(state
        .live_duplex
        .set_screen_watch(live_id, enabled, auto_standby.unwrap_or(false))
        .await)
}

#[tauri::command]
async fn live_execute_delegated_tool(
    state: State<'_, ManagedApp>,
    live_id: u64,
    name: String,
    args: serde_json::Value,
) -> Result<serde_json::Value, String> {
    Ok(state
        .live_duplex
        .execute_live_tool_public(live_id, &name, args)
        .await)
}

#[tauri::command]
async fn spotlight_on_screen(
    state: State<'_, ManagedApp>,
    target: String,
    label: Option<String>,
) -> Result<serde_json::Value, String> {
    state
        .live_duplex
        .locate_and_spotlight_target(&target, label.as_deref().unwrap_or(""))
        .await
}

#[tauri::command]
async fn live_duplex_push_audio(
    state: State<'_, ManagedApp>,
    live_id: u64,
    pcm_b64: String,
) -> Result<(), String> {
    state.live_duplex.push_mic_pcm(live_id, pcm_b64).await
}

#[tauri::command]
async fn live_duplex_stop(
    state: State<'_, ManagedApp>,
    live_id: u64,
) -> Result<LiveDuplexSnapshot, String> {
    Ok(state.live_duplex.stop_session(Some(live_id)).await)
}

#[tauri::command]
async fn live_send_text_turn(
    state: State<'_, ManagedApp>,
    text: String,
    include_screen: Option<bool>,
    attachments: Option<Vec<loop_runner::ComposerAttachment>>,
) -> Result<LiveDuplexSnapshot, String> {
    state
        .live_duplex
        .send_text_turn(
            text,
            include_screen.unwrap_or(true),
            attachments.unwrap_or_default(),
        )
        .await
}

#[tauri::command]
async fn live_set_speech_eagerness(
    state: State<'_, ManagedApp>,
    eagerness: String,
) -> Result<LiveDuplexSnapshot, String> {
    Ok(state.live_duplex.set_speech_eagerness(&eagerness).await)
}

#[tauri::command]
async fn live_push_recent_voice_clip(
    state: State<'_, ManagedApp>,
    live_id: u64,
    wav_b64: String,
) -> Result<(), String> {
    state
        .live_duplex
        .push_recent_voice_clip(live_id, wav_b64)
        .await;
    Ok(())
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn live_update_chalkboard(
    state: State<'_, ManagedApp>,
    action: String,
    title: Option<String>,
    heading: Option<String>,
    markdown: Option<String>,
    copy_payload: Option<String>,
    pin_to_screen: Option<bool>,
    screen_anchor: Option<String>,
) -> Result<LiveDuplexSnapshot, String> {
    Ok(state
        .live_duplex
        .update_chalkboard(
            &action,
            title,
            heading,
            markdown,
            copy_payload,
            pin_to_screen,
            screen_anchor,
        )
        .await)
}

#[tauri::command]
async fn collab_stage_set_pause(
    state: State<'_, ManagedApp>,
    pause_after: bool,
) -> Result<RuntimeSnapshot, String> {
    Ok(state.runner.set_collab_stage_pause_after(pause_after).await)
}

#[tauri::command]
async fn collab_stage_continue(state: State<'_, ManagedApp>) -> Result<RuntimeSnapshot, String> {
    Ok(state.runner.continue_paused_collab_stage().await)
}

#[tauri::command]
async fn collab_stage_clear(state: State<'_, ManagedApp>) -> Result<RuntimeSnapshot, String> {
    Ok(state.runner.clear_collab_stage_flow().await)
}

// ---- ACP v1 Subagent, Pre-Configured Projects & Warm Sessions Commands ----

#[tauri::command]
async fn acp_read_turns(
    state: State<'_, ManagedApp>,
    session_id: String,
    before: usize,
) -> Result<Vec<acp_subagent::AcpTurnRecord>, String> {
    Ok(state.acp.turns(&session_id, before).await)
}

#[tauri::command]
async fn acp_get_state(state: State<'_, ManagedApp>) -> Result<AcpStateSnapshot, String> {
    Ok(state.acp.snapshot().await)
}

#[tauri::command]
async fn acp_upsert_agent(
    state: State<'_, ManagedApp>,
    agent: AcpAgentConfig,
) -> Result<AcpStateSnapshot, String> {
    state.acp.upsert_agent(agent).await
}

#[tauri::command]
async fn acp_delete_agent(
    state: State<'_, ManagedApp>,
    agent_id: String,
) -> Result<AcpStateSnapshot, String> {
    state.acp.delete_agent(&agent_id).await
}

#[tauri::command]
async fn acp_probe_agent(
    state: State<'_, ManagedApp>,
    agent_id: String,
) -> Result<AcpProbeResult, String> {
    state.acp.probe_agent(&agent_id).await
}

#[tauri::command]
async fn acp_probe_agent_catalog(
    state: State<'_, ManagedApp>,
    agent_id: String,
    preview_model: Option<String>,
) -> Result<AcpOptionCatalog, String> {
    state
        .acp
        .probe_agent_catalog(&agent_id, preview_model)
        .await
}

#[tauri::command]
async fn acp_list_native_sessions(
    state: State<'_, ManagedApp>,
    project_id: String,
) -> Result<Vec<AcpNativeSessionEntry>, String> {
    state.acp.list_native_sessions(&project_id).await
}

#[tauri::command]
async fn acp_import_native_session(
    state: State<'_, ManagedApp>,
    project_id: String,
    native_session_id: String,
    title: Option<String>,
) -> Result<AcpSessionRecord, String> {
    state
        .acp
        .import_native_session(&project_id, &native_session_id, title)
        .await
}

#[tauri::command]
async fn acp_capture_screen_context(
    state: State<'_, ManagedApp>,
) -> Result<Option<String>, String> {
    Ok(state.live_duplex.capture_text_focus_context_for_acp().await)
}

#[tauri::command]
async fn acp_upsert_project(
    state: State<'_, ManagedApp>,
    project: AcpProjectConfig,
) -> Result<AcpStateSnapshot, String> {
    state.acp.upsert_project(project).await
}

#[tauri::command]
async fn acp_delete_project(
    state: State<'_, ManagedApp>,
    project_id: String,
) -> Result<AcpStateSnapshot, String> {
    state.acp.delete_project(&project_id).await
}

#[tauri::command]
async fn acp_pick_directory() -> Result<Option<String>, String> {
    pick_local_folder_dialog().await
}

#[tauri::command]
async fn acp_dispatch_prompt(
    state: State<'_, ManagedApp>,
    request: AcpDispatchRequest,
) -> Result<AcpSessionRecord, String> {
    let (rec, _done_rx) = state.acp.dispatch_prompt_async(request).await?;
    Ok(rec)
}

#[tauri::command]
async fn acp_cancel_session(
    state: State<'_, ManagedApp>,
    session_id: String,
) -> Result<AcpStateSnapshot, String> {
    state.acp.cancel_session(&session_id).await
}

#[tauri::command]
async fn acp_close_session(
    state: State<'_, ManagedApp>,
    session_id: String,
) -> Result<AcpStateSnapshot, String> {
    state.acp.close_session(&session_id).await
}

#[tauri::command]
async fn acp_create_session(
    state: State<'_, ManagedApp>,
    project_id: String,
    title: Option<String>,
) -> Result<AcpSessionRecord, String> {
    state.acp.create_standby_session(&project_id, title).await
}

#[tauri::command]
async fn acp_rename_session(
    state: State<'_, ManagedApp>,
    session_id: String,
    title: String,
) -> Result<AcpStateSnapshot, String> {
    state.acp.rename_session(&session_id, &title).await
}

#[tauri::command]
async fn acp_delete_session(
    state: State<'_, ManagedApp>,
    session_id: String,
) -> Result<AcpStateSnapshot, String> {
    state.acp.delete_session(&session_id).await
}

#[tauri::command]
async fn acp_resolve_approval(
    webview: tauri::Webview,
    state: State<'_, ManagedApp>,
    approval_id: String,
    option_id: Option<String>,
) -> Result<AcpStateSnapshot, String> {
    if webview.label() != COPILOT_WINDOW {
        return Err("请在领航舱确认".into());
    }
    state.acp.resolve_approval(&approval_id, option_id).await
}

static SHUTTING_DOWN: AtomicBool = AtomicBool::new(false);

/// Cleanly detach Win32 `GWLP_HWNDPARENT` owner links, send `session.close` to any active Live Duplex
/// WebSocket so server duration billing stops immediately, and close all child & auxiliary WebView2
/// controllers on the event loop before exiting.
fn trigger_graceful_shutdown(app: tauri::AppHandle) {
    if SHUTTING_DOWN.swap(true, Ordering::SeqCst) {
        return;
    }
    tauri::async_runtime::spawn(async move {
        // Broadcast shutdown to `copilot-pod` first so an active frontend WebRTC `oai-events`
        // DataChannel immediately sends `{"type":"session.close"}` before window teardown!
        let _ = app.emit("cua://app-shutting-down", &serde_json::json!({}));
        tokio::time::sleep(std::time::Duration::from_millis(120)).await;

        if let Some(fx) = app.get_webview_window(DESKTOP_FX_WINDOW) {
            set_desktop_fx_visible_no_activate(&fx, false);
        }
        if let Some(pod) = app.get_webview_window(COPILOT_WINDOW) {
            let _ = pod.hide();
            bind_copilot_owner(&pod, None);
        }
        if let Some(br) = app.get_window(BROWSER_MAIN_WINDOW) {
            let _ = br.hide();
        }

        if let Some(st) = app.try_state::<ManagedApp>() {
            st.runner
                .request_emergency_stop("应用程序正在安全退出")
                .await;
            let _ = st.live_duplex.stop_session(None).await;
            st.acp.shutdown_all().await;
            st.tabs.close_all_webviews(&app);
        }

        if let Some(fx) = app.get_webview_window(DESKTOP_FX_WINDOW) {
            let _ = fx.destroy();
        }
        if let Some(pod) = app.get_webview_window(COPILOT_WINDOW) {
            let _ = pod.destroy();
        }
        tokio::time::sleep(std::time::Duration::from_millis(55)).await;
        if let Some(br) = app.get_window(BROWSER_MAIN_WINDOW) {
            let _ = br.destroy();
        }
        tokio::time::sleep(std::time::Duration::from_millis(45)).await;
        app.exit(0);
    });
}

#[tauri::command]
async fn exit_application(app: tauri::AppHandle) -> Result<(), String> {
    trigger_graceful_shutdown(app);
    Ok(())
}

// ---- Multi-Tab Browser Commands ----

#[tauri::command]
async fn browser_get_state(state: State<'_, ManagedApp>) -> Result<BrowserStateSnapshot, String> {
    Ok(state.tabs.snapshot())
}

#[tauri::command]
async fn browser_open_tab(
    app: tauri::AppHandle,
    state: State<'_, ManagedApp>,
    url: Option<String>,
    activate: Option<bool>,
) -> Result<BrowserStateSnapshot, String> {
    state
        .tabs
        .open_tab_async(&app, url, activate.unwrap_or(true))
        .await
}

#[tauri::command]
async fn browser_switch_tab(
    app: tauri::AppHandle,
    state: State<'_, ManagedApp>,
    tab_id: u32,
) -> Result<BrowserStateSnapshot, String> {
    state.tabs.switch_tab(&app, tab_id)
}

#[tauri::command]
async fn browser_close_tab(
    app: tauri::AppHandle,
    state: State<'_, ManagedApp>,
    tab_id: Option<u32>,
) -> Result<BrowserStateSnapshot, String> {
    state.tabs.close_tab_async(&app, tab_id).await
}

#[tauri::command]
async fn browser_navigate(
    app: tauri::AppHandle,
    state: State<'_, ManagedApp>,
    url: String,
) -> Result<BrowserStateSnapshot, String> {
    state.tabs.navigate_active(&app, &url)
}

#[tauri::command]
async fn browser_reload(
    app: tauri::AppHandle,
    state: State<'_, ManagedApp>,
) -> Result<BrowserStateSnapshot, String> {
    state.tabs.reload_active(&app)
}

#[tauri::command]
async fn browser_go_back(
    app: tauri::AppHandle,
    state: State<'_, ManagedApp>,
) -> Result<BrowserStateSnapshot, String> {
    state.tabs.go_back_active(&app)
}

#[tauri::command]
async fn browser_go_forward(
    app: tauri::AppHandle,
    state: State<'_, ManagedApp>,
) -> Result<BrowserStateSnapshot, String> {
    state.tabs.go_forward_active(&app)
}

#[tauri::command]
async fn browser_go_home(
    app: tauri::AppHandle,
    state: State<'_, ManagedApp>,
) -> Result<BrowserStateSnapshot, String> {
    state.tabs.go_home_active(&app)
}

#[tauri::command]
async fn browser_set_drawer(
    app: tauri::AppHandle,
    state: State<'_, ManagedApp>,
    open: bool,
) -> Result<BrowserStateSnapshot, String> {
    state.tabs.set_chrome_drawer(&app, open)
}

#[tauri::command]
async fn browser_update_prefs(
    app: tauri::AppHandle,
    state: State<'_, ManagedApp>,
    homepage_url: String,
    search_engine_template: String,
) -> Result<BrowserStateSnapshot, String> {
    state
        .tabs
        .update_preferences(&app, homepage_url, search_engine_template)
}

/// Silently grant `navigator.mediaDevices.getUserMedia({ audio: true })` (with Chromium WebRTC AEC
/// hardware echo cancellation) ONLY to the trusted `copilot-pod` UI WebView2 window!
#[cfg(target_os = "windows")]
fn attach_copilot_microphone_permission(pod: &WebviewWindow) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_PERMISSION_KIND_MICROPHONE, COREWEBVIEW2_PERMISSION_STATE_ALLOW,
    };
    use webview2_com::PermissionRequestedEventHandler;

    let _ = pod.with_webview(|platform_wv| unsafe {
        if let Ok(core) = platform_wv.controller().CoreWebView2() {
            let handler = PermissionRequestedEventHandler::create(Box::new(|_sender, args| {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    if let Some(args) = args {
                        let mut kind = Default::default();
                        if args.PermissionKind(&mut kind).is_ok()
                            && kind == COREWEBVIEW2_PERMISSION_KIND_MICROPHONE
                        {
                            let _ = args.SetState(COREWEBVIEW2_PERMISSION_STATE_ALLOW);
                        }
                    }
                }));
                Ok(())
            }));
            let mut token = 0i64;
            let _ = core.add_PermissionRequested(&handler, &mut token);
        }
    });
}

#[cfg(not(target_os = "windows"))]
fn attach_copilot_microphone_permission(_pod: &WebviewWindow) {}

pub const SHARED_UI_PROXY_BYPASS: &str =
    "<-loopback>;localhost;127.0.0.1;tauri.localhost;*.localhost";

pub fn format_shared_ui_proxy_args(raw_proxy: &str) -> String {
    format!(
        "--proxy-server={} --proxy-bypass-list={SHARED_UI_PROXY_BYPASS}",
        raw_proxy.trim()
    )
}

/// Resolve a single, 100% consistent `AdditionalBrowserArguments` string shared across ALL internal
/// UI WebViews (`browser-chrome`, `copilot-pod`, `desktop-fx`) bound to `ui_webview_dir`.
///
/// - Prevents WebView2 `HRESULT(0x8007139F)` (`ERROR_INVALID_STATE`) caused by creating multiple
///   WebViews on the same `userDataFolder` with mismatched `AdditionalBrowserArguments`.
/// - Probes the local proxy port (`35ms` TCP connect check) so launching while Clash/v2ray is closed
///   never injects an unreachable proxy port, and always bypasses loopback (`127.0.0.1:1426` Vite dev).
pub fn resolve_shared_ui_webview_args(config: &AppConfig) -> Option<String> {
    let raw_proxy = config.proxy_url.as_deref()?.trim();
    if raw_proxy.is_empty() {
        return None;
    }
    if let Ok((host, port)) = crate::live_duplex::parse_proxy_host_port(raw_proxy) {
        if let Ok(mut addrs) = std::net::ToSocketAddrs::to_socket_addrs(&(host.as_str(), port)) {
            if let Some(addr) = addrs.next() {
                if std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(35))
                    .is_err()
                {
                    return None;
                }
            }
        }
    }
    Some(format_shared_ui_proxy_args(raw_proxy))
}

pub fn run() {
    let config = AppConfig::load_explicit();
    let emergency_shortcut =
        Shortcut::new(Some(Modifiers::CONTROL | Modifiers::SHIFT), Code::Space);
    let ptt_shortcut = Shortcut::new(Some(Modifiers::ALT), Code::Space);
    let mic_mute_shortcut = Shortcut::new(Some(Modifiers::ALT), Code::KeyM);

    tauri::Builder::default()
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(move |app, shortcut, event| {
                    if *shortcut == emergency_shortcut && event.state == ShortcutState::Pressed {
                        if let Some(st) = app.try_state::<ManagedApp>() {
                            let runner = Arc::clone(&st.runner);
                            tauri::async_runtime::spawn(async move {
                                runner
                                    .request_emergency_stop("触发全局急停快捷键 (Ctrl+Shift+Space)")
                                    .await;
                            });
                        }
                    } else if *shortcut == ptt_shortcut && event.state == ShortcutState::Pressed {
                        // Toggle Push-to-Talk recording without stealing focus from target desktop app!
                        let _ = app.emit(
                            "cua://ptt-toggle",
                            &serde_json::json!({ "source": "hotkey" }),
                        );
                    } else if *shortcut == mic_mute_shortcut {
                        // Adaptive Live Co-Work Mic Hotkey (`Alt+M`):
                        // Emits distinct `pressed` (deduplicating OS key-repeat) and `released` events
                        // so `<260ms` tap toggles open-mic/mute while `>=260ms` hold acts as Push-to-Talk!
                        static MIC_HOTKEY_HELD: AtomicBool = AtomicBool::new(false);
                        match event.state {
                            ShortcutState::Pressed => {
                                if !MIC_HOTKEY_HELD.swap(true, Ordering::SeqCst) {
                                    let _ = app.emit(
                                        "cua://mic-hotkey",
                                        &serde_json::json!({ "phase": "pressed", "source": "hotkey" }),
                                    );
                                }
                            }
                            ShortcutState::Released => {
                                if MIC_HOTKEY_HELD.swap(false, Ordering::SeqCst) {
                                    let _ = app.emit(
                                        "cua://mic-hotkey",
                                        &serde_json::json!({ "phase": "released", "source": "hotkey" }),
                                    );
                                }
                            }
                        }
                    }
                })
                .build(),
        )
        .setup(move |app| {
            let handle = app.handle().clone();
            let ui_wv_dir = config.ui_webview_dir();
            let browser_profile_dir = config.browser_profile_dir();
            let playbooks_dir = config.playbooks_dir();
            let acp_dir = config.acp_dir();
            let _ = std::fs::create_dir_all(&ui_wv_dir);
            let _ = std::fs::create_dir_all(&browser_profile_dir);
            let _ = std::fs::create_dir_all(&playbooks_dir);
            let _ = std::fs::create_dir_all(&acp_dir);

            // Evaluate shared UI WebView2 browser arguments ONCE so `browser-chrome`, `copilot-pod`,
            // and `desktop-fx` pass 100% identical `CoreWebView2EnvironmentOptions` on `ui_wv_dir`!
            let shared_ui_args = resolve_shared_ui_webview_args(&config);

            let tabs = BrowserTabManager::new(config.clone());
            let init_vis = tabs.snapshot().prefs.capture_visibility;
            let runner = CuaLoopRunner::new(handle.clone(), config.clone(), Arc::clone(&tabs))
                .map_err(std::io::Error::other)?;
            let acp = AcpSubagentManager::new(handle.clone(), config.clone(), runner.clone());
            let live_duplex = LiveDuplexManager::new(
                handle.clone(),
                config.clone(),
                Arc::clone(&runner),
                Arc::clone(&acp),
            )
            .map_err(std::io::Error::other)?;

            // 1. Main Multi-Tab Browser Window (`browser-main`)
            let init_w = 1380.0;
            let init_h = 860.0;
            let browser_win = WindowBuilder::new(app, BROWSER_MAIN_WINDOW)
                .title("DeskPilot Browser · Multi-Tab Intelligent Navigator")
                .inner_size(init_w, init_h)
                .min_inner_size(720.0, 480.0)
                .center()
                .build()?;

            let mut chrome_builder = WebviewBuilder::new(
                BROWSER_CHROME_WEBVIEW,
                WebviewUrl::App("index.html?view=browser-chrome".into()),
            )
            .data_directory(ui_wv_dir.clone());
            if let Some(ref args) = shared_ui_args {
                chrome_builder = chrome_builder.additional_browser_args(args);
            }
            let _chrome_wv = browser_win.add_child(
                chrome_builder,
                LogicalPosition::new(0.0, 0.0),
                LogicalSize::new(init_w, CHROME_COLLAPSED_HEIGHT),
            )?;

            // 2. Unified Frameless Luminous Floating Copilot Window (`copilot-pod`)
            //    Note: Starts in `Browser` mode with `WDA_NONE` so OBS / screen share / remote desktop
            //    always see the Floating Pod cleanly!
            let mut copilot_builder = WebviewWindowBuilder::new(
                app,
                COPILOT_WINDOW,
                WebviewUrl::App("index.html?view=copilot".into()),
            )
            .title("DeskPilot 领航舱")
            .decorations(false)
            .transparent(true)
            .shadow(false)
            .resizable(false)
            .skip_taskbar(true)
            .inner_size(DEFAULT_POD_WIDTH, DEFAULT_POD_HEIGHT)
            .min_inner_size(68.0, 64.0)
            .data_directory(ui_wv_dir.clone());
            if let Some(ref args) = shared_ui_args {
                copilot_builder = copilot_builder.additional_browser_args(args);
            }
            let copilot_win = copilot_builder.build()?;

            attach_copilot_microphone_permission(&copilot_win);
            bind_copilot_owner(&copilot_win, Some(&browser_win));
            let (px, py, pw, ph) = compute_default_copilot_rect(
                &handle,
                ExecutionMode::Browser,
                DEFAULT_POD_WIDTH,
                DEFAULT_POD_HEIGHT,
            );
            let _ = copilot_win.set_size(LogicalSize::new(pw, ph));
            let _ = copilot_win.set_position(LogicalPosition::new(px, py));

            // 3. Click-Through Desktop Trajectory Overlay (`desktop-fx`)
            let mut fx_builder = WebviewWindowBuilder::new(
                app,
                DESKTOP_FX_WINDOW,
                WebviewUrl::App("index.html?view=desktop-fx".into()),
            )
            .title("DeskPilot Desktop Aurora Overlay")
            .decorations(false)
            .transparent(true)
            .shadow(false)
            .resizable(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .focused(false)
            .visible(false)
            .data_directory(ui_wv_dir);
            if let Some(ref args) = shared_ui_args {
                fx_builder = fx_builder.additional_browser_args(args);
            }
            let fx_win = fx_builder.build()?;

            configure_desktop_fx_overlay(&fx_win, init_vis);
            set_desktop_fx_visible_no_activate(&fx_win, false);
            let _ = sync_capture_visibility(&handle, ExecutionMode::Browser, init_vis);

            // Spawn initial Homepage tab (default Bing)
            let _ = tabs.ensure_initial_tab(&handle);

            let last_browser_pos: Arc<Mutex<Option<PhysicalPosition<i32>>>> =
                Arc::new(Mutex::new(browser_win.outer_position().ok()));
            let event_handle = handle.clone();
            let tabs_for_event = Arc::clone(&tabs);

            browser_win.on_window_event(move |event| match event {
                WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                    let is_min = event_handle
                        .get_window(BROWSER_MAIN_WINDOW)
                        .and_then(|w| w.is_minimized().ok())
                        .unwrap_or(false);
                    if !is_min {
                        let _ = tabs_for_event.sync_layout(&event_handle);
                    }
                    if let Some(st) = event_handle.try_state::<ManagedApp>() {
                        let r = Arc::clone(&st.runner);
                        let h = event_handle.clone();
                        tauri::async_runtime::spawn(async move {
                            if r.snapshot().await.mode == ExecutionMode::Browser {
                                if let Some(pod) = h.get_webview_window(COPILOT_WINDOW) {
                                    if is_min {
                                        let _ = pod.hide();
                                    } else {
                                        let _ = pod.show();
                                    }
                                }
                            }
                        });
                    }
                }
                WindowEvent::Moved(new_pos) => {
                    let new_p = *new_pos;
                    if new_p.x <= -25000 || new_p.y <= -25000 {
                        return;
                    }
                    let delta = {
                        let mut guard = last_browser_pos.lock().unwrap_or_else(|e| e.into_inner());
                        let prev = *guard;
                        *guard = Some(new_p);
                        prev.map(|p| (new_p.x - p.x, new_p.y - p.y))
                    };
                    if let Some((dx, dy)) = delta {
                        if dx != 0 || dy != 0 {
                            if let Some(st) = event_handle.try_state::<ManagedApp>() {
                                let r = Arc::clone(&st.runner);
                                let h = event_handle.clone();
                                tauri::async_runtime::spawn(async move {
                                    if r.snapshot().await.mode == ExecutionMode::Browser {
                                        if let Some(pod) = h.get_webview_window(COPILOT_WINDOW) {
                                            if let Ok(pod_pos) = pod.outer_position() {
                                                let _ = pod.set_position(PhysicalPosition::new(
                                                    pod_pos.x + dx,
                                                    pod_pos.y + dy,
                                                ));
                                            }
                                        }
                                    }
                                });
                            }
                        }
                    }
                }
                WindowEvent::CloseRequested { api, .. }
                    if !SHUTTING_DOWN.load(Ordering::SeqCst) =>
                {
                    api.prevent_close();
                    trigger_graceful_shutdown(event_handle.clone());
                }
                _ => {}
            });

            let _ = app.global_shortcut().register(emergency_shortcut);
            let _ = app.global_shortcut().register(ptt_shortcut);
            let _ = app.global_shortcut().register(mic_mute_shortcut);

            spawn_local_api_bridge(
                &config,
                Arc::clone(&runner),
                Arc::clone(&live_duplex),
            );
            app.manage(ManagedApp {
                config,
                tabs,
                runner,
                acp,
                live_duplex,
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_bootstrap_info,
            save_api_credentials,
            pick_and_set_data_dir,
            open_data_dir,
            get_runtime_snapshot,
            start_cua_task,
            append_cua_instruction,
            pause_cua_for_voice_hold,
            stop_cua_task,
            pause_for_takeover,
            resolve_user_gate,
            resolve_live_proposal,
            reset_cua_session,
            set_layout_mode,
            toggle_hud_compact,
            set_copilot_pod_height,
            summon_copilot,
            update_runtime_preferences,
            update_max_steps_budget,
            diagnose_cua_replay,
            playbook_list,
            playbook_upsert,
            playbook_delete,
            transcribe_voice_command,
            live_duplex_get_state,
            live_duplex_start,
            live_webrtc_create_session,
            live_webrtc_sync_state,
            live_enter_zero_cost_sleep,
            live_sleep_ready,
            live_set_mic_muted,
            live_capture_cowork_frame,
            live_set_screen_watch,
            live_execute_delegated_tool,
            spotlight_on_screen,
            live_duplex_push_audio,
            live_duplex_stop,
            live_send_text_turn,
            live_set_speech_eagerness,
            live_push_recent_voice_clip,
            live_update_chalkboard,
            collab_stage_set_pause,
            collab_stage_continue,
            collab_stage_clear,
            acp_get_state,
            acp_read_turns,
            acp_upsert_agent,
            acp_delete_agent,
            acp_probe_agent,
            acp_probe_agent_catalog,
            acp_list_native_sessions,
            acp_import_native_session,
            acp_capture_screen_context,
            acp_upsert_project,
            acp_delete_project,
            acp_pick_directory,
            acp_dispatch_prompt,
            acp_cancel_session,
            acp_close_session,
            acp_create_session,
            acp_rename_session,
            acp_delete_session,
            acp_resolve_approval,
            exit_application,
            browser_get_state,
            browser_open_tab,
            browser_switch_tab,
            browser_close_tab,
            browser_navigate,
            browser_reload,
            browser_go_back,
            browser_go_forward,
            browser_go_home,
            browser_set_drawer,
            browser_update_prefs,
        ])
        .run(tauri::generate_context!())
        .expect("error while running DeskPilot");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_ui_webview_args_always_include_loopback_bypass_and_skip_dead_proxy() {
        let formatted = format_shared_ui_proxy_args("http://127.0.0.1:7890");
        assert!(formatted.contains("--proxy-server=http://127.0.0.1:7890"));
        assert!(formatted.contains("--proxy-bypass-list=<-loopback>;localhost;127.0.0.1"));

        let mut cfg = AppConfig::load_explicit();
        cfg.proxy_url = Some("http://127.0.0.1:59999".to_string());
        // Dead/closed local proxy port must gracefully return None rather than injecting a broken port
        assert_eq!(resolve_shared_ui_webview_args(&cfg), None);
    }
}
