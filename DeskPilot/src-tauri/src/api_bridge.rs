use crate::config::AppConfig;
use crate::live_duplex::LiveDuplexManager;
use crate::loop_runner::{CuaLoopRunner, RunOwner, RunPhase, RunTaskRequest, TaskReceipt};
use crate::providers::registry::{model_catalog, ModelCatalogEntry};
use crate::providers::types::ExecutionMode;
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{
        sse::{Event, KeepAlive, Sse},
        IntoResponse, Response,
    },
    routing::{get, post},
    Json, Router,
};
use futures_util::stream;
use serde::Serialize;
use serde_json::{json, Value};
use std::convert::Infallible;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone)]
struct BridgeState {
    runner: Arc<CuaLoopRunner>,
    live_duplex: Arc<LiveDuplexManager>,
    token: Option<String>,
}

#[derive(Serialize)]
struct HealthResponse {
    ok: bool,
    service: &'static str,
    control_enabled: bool,
    mcp_enabled: bool,
    busy: bool,
}

#[derive(Serialize)]
struct CatalogResponse {
    models: Vec<ModelCatalogEntry>,
}

#[derive(Serialize)]
struct ErrorBody {
    error: String,
}

type BridgeError = (StatusCode, Json<ErrorBody>);

fn verify_bearer(headers: &HeaderMap, token: Option<&str>) -> Result<(), BridgeError> {
    let bearer = headers
        .get("authorization")
        .and_then(|s| s.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "));
    if token.is_none() || bearer != token {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(ErrorBody {
                error: "Local bridge control requires CUA_BRIDGE_TOKEN".into(),
            }),
        ));
    }
    Ok(())
}

fn caller(headers: &HeaderMap, token: Option<&str>) -> Result<RunOwner, BridgeError> {
    verify_bearer(headers, token)?;
    let id = headers
        .get("x-cua-request-id")
        .and_then(|v| v.to_str().ok())
        .filter(|s| {
            (8..=128).contains(&s.len())
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
        })
        .ok_or_else(|| {
            (
                StatusCode::BAD_REQUEST,
                Json(ErrorBody {
                    error: "Missing or invalid X-CUA-Request-Id".into(),
                }),
            )
        })?;
    Ok(RunOwner::Bridge(id.into()))
}

async fn active_run(st: &BridgeState, headers: &HeaderMap) -> Result<u64, BridgeError> {
    let owner = caller(headers, st.token.as_deref())?;
    st.runner.owned_run(&owner).await.ok_or_else(|| {
        (
            StatusCode::CONFLICT,
            Json(ErrorBody {
                error: "No matching active request".into(),
            }),
        )
    })
}

struct StopOnDisconnect(Arc<CuaLoopRunner>, Option<u64>);
impl Drop for StopOnDisconnect {
    fn drop(&mut self) {
        if let Some(id) = self.1 {
            let runner = self.0.clone();
            tauri::async_runtime::spawn(async move {
                runner.stop_matching(Some(id), "外部调用已断开").await;
            });
        }
    }
}

struct SseDisconnectGuard {
    runner: Arc<CuaLoopRunner>,
    run_id: u64,
    finished: Arc<AtomicBool>,
}
impl Drop for SseDisconnectGuard {
    fn drop(&mut self) {
        if !self.finished.load(Ordering::SeqCst) {
            let runner = self.runner.clone();
            let id = self.run_id;
            tauri::async_runtime::spawn(async move {
                runner
                    .stop_matching(Some(id), "外部 SSE 流客户端已断开")
                    .await;
            });
        }
    }
}

#[derive(serde::Deserialize)]
struct SteerBody {
    instruction: String,
}

fn prepare_bridge_run_request(mut req: RunTaskRequest) -> RunTaskRequest {
    let caller_forced_headless = req.non_interactive && req.interactive_wakeup == Some(false);
    req.non_interactive = true;
    if !caller_forced_headless && req.interactive_wakeup.is_none() {
        req.interactive_wakeup = Some(true);
    }
    if req.interactive_wakeup.unwrap_or(false) && req.gate_timeout_secs.is_none() {
        req.gate_timeout_secs = Some(180);
    }
    req.reset_session = true;
    req
}

/// Start a loopback-only (`127.0.0.1:17635`) HTTP JSON + SSE + Stateless MCP Streamable HTTP bridge:
/// - `POST /api/v1/cua/run` (synchronous `TaskReceipt` for local desktop agents)
/// - `POST /api/v1/cua/run/stream` (`text/event-stream` real-time step/gate/completion SSE stream)
/// - `POST /api/v1/mcp` (Stateless MCP Streamable HTTP `2025-03-26` JSON-RPC 2.0 server exposing 6 tools)
pub fn spawn_local_api_bridge(
    config: &AppConfig,
    runner: Arc<CuaLoopRunner>,
    live_duplex: Arc<LiveDuplexManager>,
) {
    let Ok(bind_addr) = config.bridge_bind_addr.parse::<std::net::SocketAddr>() else {
        return;
    };
    if !bind_addr.ip().is_loopback() {
        return;
    }
    let state = BridgeState {
        runner,
        live_duplex,
        token: std::env::var("CUA_BRIDGE_TOKEN")
            .ok()
            .filter(|s| !s.trim().is_empty()),
    };

    tauri::async_runtime::spawn(async move {
        let router = build_bridge_router(state);

        match tokio::net::TcpListener::bind(&bind_addr).await {
            Ok(listener) => {
                let _ = axum::serve(listener, router).await;
            }
            Err(e) => {
                eprintln!("[deskpilot] Local Agent/MCP bridge bind '{bind_addr}' skipped: {e}");
            }
        }
    });
}

fn build_bridge_router(state: BridgeState) -> Router {
    Router::new()
        .route("/api/v1/health", get(handle_health))
        .route("/api/v1/catalog", get(handle_catalog))
        .route("/api/v1/cua/run", post(handle_run))
        .route("/api/v1/cua/run/stream", post(handle_run_stream))
        .route("/api/v1/cua/steer", post(handle_steer))
        .route("/api/v1/cua/stop", post(handle_stop))
        .route("/api/v1/mcp", post(handle_mcp_post))
        .with_state(state)
}

async fn handle_health(State(st): State<BridgeState>) -> Json<HealthResponse> {
    let snap = st.runner.snapshot().await;
    Json(HealthResponse {
        ok: true,
        service: "deskpilot-bridge",
        control_enabled: st.token.is_some(),
        mcp_enabled: st.token.is_some(),
        busy: snap.phase.is_busy(),
    })
}

async fn handle_catalog() -> Json<CatalogResponse> {
    Json(CatalogResponse {
        models: model_catalog(),
    })
}

async fn handle_run(
    State(st): State<BridgeState>,
    headers: HeaderMap,
    Json(req): Json<RunTaskRequest>,
) -> Result<Json<TaskReceipt>, BridgeError> {
    let owner = caller(&headers, st.token.as_deref())?;
    let req = prepare_bridge_run_request(req);
    let (id, job) = st
        .runner
        .launch_task(req, owner, false)
        .await
        .map_err(|error| (StatusCode::CONFLICT, Json(ErrorBody { error })))?;
    let mut guard = StopOnDisconnect(st.runner, Some(id));
    let result = job.await.map_err(|e| e.to_string()).and_then(|r| r);
    guard.1 = None;
    result
        .map(Json)
        .map_err(|error| (StatusCode::BAD_REQUEST, Json(ErrorBody { error })))
}

async fn handle_run_stream(
    State(st): State<BridgeState>,
    headers: HeaderMap,
    Json(req): Json<RunTaskRequest>,
) -> Result<Sse<impl futures_util::Stream<Item = Result<Event, Infallible>>>, BridgeError> {
    let owner = caller(&headers, st.token.as_deref())?;
    let req = prepare_bridge_run_request(req);
    let mut progress_rx = st.runner.subscribe_progress();
    let (run_id, mut job) = st
        .runner
        .launch_task(req, owner, false)
        .await
        .map_err(|error| (StatusCode::CONFLICT, Json(ErrorBody { error })))?;

    let finished = Arc::new(AtomicBool::new(false));
    let guard = SseDisconnectGuard {
        runner: st.runner.clone(),
        run_id,
        finished: Arc::clone(&finished),
    };
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<Event, Infallible>>(64);

    tokio::spawn(async move {
        let _ = tx
            .send(Ok(Event::default().event("started").data(
                json!({ "run_id": run_id, "status": "started" }).to_string(),
            )))
            .await;

        let mut last_seq = 0u64;
        loop {
            tokio::select! {
                done = &mut job => {
                    finished.store(true, Ordering::SeqCst);
                    match done.map_err(|e| e.to_string()).and_then(|r| r) {
                        Ok(receipt) => {
                            let _ = tx
                                .send(Ok(Event::default().event("completed").data(
                                    serde_json::to_string(&receipt).unwrap_or_else(|_| "{}".into()),
                                )))
                                .await;
                        }
                        Err(err) => {
                            let _ = tx
                                .send(Ok(Event::default()
                                    .event("error")
                                    .data(json!({ "run_id": run_id, "error": err }).to_string())))
                                .await;
                        }
                    }
                    break;
                }
                prog = progress_rx.recv() => {
                    if let Ok(snap) = prog {
                        if snap.run_id == run_id && snap.sequence > last_seq {
                            last_seq = snap.sequence;
                            let payload = summarize_sse_progress(&snap.phase, snap.run_id, snap.sequence);
                            if tx
                                .send(Ok(Event::default().event("progress").data(payload.to_string())))
                                .await
                                .is_err()
                            {
                                break;
                            }
                        }
                    }
                }
            }
        }
    });

    let event_stream = stream::unfold((rx, guard), |(mut rx, guard)| async move {
        rx.recv().await.map(|item| (item, (rx, guard)))
    });

    Ok(Sse::new(event_stream).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(12))
            .text("keepalive"),
    ))
}

fn summarize_sse_progress(phase: &RunPhase, run_id: u64, sequence: u64) -> Value {
    match phase {
        RunPhase::Running {
            step,
            max_steps,
            active_intent,
            pause_requested,
        } => json!({
            "run_id": run_id,
            "sequence": sequence,
            "state": "running",
            "step": step,
            "max_steps": max_steps,
            "active_intent": active_intent,
            "pause_requested": pause_requested,
        }),
        RunPhase::AwaitingConfirmation {
            step,
            reason,
            proposed_intent,
        } => json!({
            "run_id": run_id,
            "sequence": sequence,
            "state": "awaiting_confirmation",
            "step": step,
            "reason": reason,
            "proposed_intent": proposed_intent,
        }),
        RunPhase::AwaitingUserTakeover { step, reason, url } => json!({
            "run_id": run_id,
            "sequence": sequence,
            "state": "awaiting_user_takeover",
            "step": step,
            "reason": reason,
            "url": url,
        }),
        RunPhase::AwaitingBudgetExtension {
            step,
            max_steps,
            last_intent,
        } => json!({
            "run_id": run_id,
            "sequence": sequence,
            "state": "awaiting_budget_extension",
            "step": step,
            "max_steps": max_steps,
            "last_intent": last_intent,
        }),
        RunPhase::Completed { summary } => json!({
            "run_id": run_id,
            "sequence": sequence,
            "state": "completed",
            "summary": summary,
        }),
        RunPhase::Stopped { reason } => json!({
            "run_id": run_id,
            "sequence": sequence,
            "state": "stopped",
            "reason": reason,
        }),
        RunPhase::Failed { error } => json!({
            "run_id": run_id,
            "sequence": sequence,
            "state": "failed",
            "error": error,
        }),
        RunPhase::Idle => json!({
            "run_id": run_id,
            "sequence": sequence,
            "state": "idle",
        }),
    }
}

async fn handle_steer(
    State(st): State<BridgeState>,
    headers: HeaderMap,
    Json(body): Json<SteerBody>,
) -> Result<Json<Value>, BridgeError> {
    let id = active_run(&st, &headers).await?;
    st.runner
        .append_instruction(id, body.instruction, false)
        .await
        .map(|snap| {
            Json(json!({
                "ok": true,
                "queued_steerings": snap.queued_steerings,
            }))
        })
        .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorBody { error: e })))
}

async fn handle_stop(
    State(st): State<BridgeState>,
    headers: HeaderMap,
) -> Result<Json<Value>, BridgeError> {
    let id = active_run(&st, &headers).await?;
    st.runner
        .stop_matching(Some(id), "Stopped via /api/v1/cua/stop")
        .await;
    Ok(Json(json!({ "ok": true })))
}

// =========================================================================
// Stateless MCP Streamable HTTP (`2025-03-26` / `2024-11-05`) JSON-RPC 2.0
// =========================================================================

pub fn mcp_tools_schema() -> Vec<Value> {
    vec![
        json!({
            "name": "cua_run_task",
            "description": "Execute a natural-language Browser-Use or Windows Desktop Computer-Use task in Tauri CUA Copilot and return a folded TaskReceipt (no raw intermediate screenshot bloat).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "goal": { "type": "string", "description": "Self-contained natural-language GUI goal." },
                    "mode": { "type": "string", "enum": ["browser", "desktop"], "description": "Target workspace mode (default 'browser')." },
                    "start_url": { "type": "string", "description": "Optional initial URL for browser tasks." },
                    "max_steps": { "type": "integer", "minimum": 5, "maximum": 80, "description": "Optional step budget (default 25)." },
                    "no_submit": { "type": "boolean", "description": "Set true to draft/fill without clicking final submit/send." }
                },
                "required": ["goal"]
            }
        }),
        json!({
            "name": "cua_inspect_screen",
            "description": "Read active browser/desktop screen telemetry, Windows UIA / DOM selected text, open tabs, or perform a lossless 1:1 cursor / HD screen reading.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "scope": {
                        "type": "string",
                        "enum": ["summary", "cursor", "full_screen_hd"],
                        "description": "'summary' for 0ms state/selection/tabs/playbook telemetry; 'cursor' or 'full_screen_hd' for lossless vision reading."
                    },
                    "question": { "type": "string", "description": "Specific question for 'cursor' or 'full_screen_hd' inspection." },
                    "auto_highlight": { "type": "boolean", "description": "Automatically highlight inspected focal items with aurora underlines/rings (default true)." }
                }
            }
        }),
        json!({
            "name": "cua_highlight_screen",
            "description": "Draw non-clicking fine-grained Aurora visual annotations (`underline`, `ring`, compact `box`, or numbered `steps[]` ①..⑧) on the active webpage or desktop.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": { "type": "string", "description": "Text line, error clause, or UI control to annotate." },
                    "label": { "type": "string", "description": "Short callout badge (<=12 chars)." },
                    "style": { "type": "string", "enum": ["auto", "underline", "ring", "box"] },
                    "tone": { "type": "string", "enum": ["info", "warn", "error", "ok"] },
                    "mode": { "type": "string", "enum": ["replace", "append"] },
                    "steps": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "target": { "type": "string" },
                                "label": { "type": "string" },
                                "style": { "type": "string", "enum": ["auto", "underline", "ring", "box"] },
                                "tone": { "type": "string", "enum": ["info", "warn", "error", "ok"] }
                            },
                            "required": ["target"]
                        }
                    }
                }
            }
        }),
        json!({
            "name": "cua_chalkboard",
            "description": "Write, append step-by-step derivations to, or erase the Copilot Chalkboard (offline KaTeX LaTeX formulas, sanitized `<svg>` diagrams, tables, and copyable code; optionally projected onto screen).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["write", "append", "erase"] },
                    "title": { "type": "string" },
                    "heading": { "type": "string" },
                    "markdown": { "type": "string" },
                    "copy_payload": { "type": "string" },
                    "pin_to_screen": { "type": "boolean" },
                    "screen_anchor": { "type": "string", "enum": ["top_left", "top_right", "bottom_left"] }
                },
                "required": ["action"]
            }
        }),
        json!({
            "name": "cua_browser_tabs",
            "description": "Silently list, read as Markdown, compare across tabs, or switch open tabs in the CUA Multi-Tab Browser via background CDP.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["list", "read_tab", "compare_tabs", "activate_tab"] },
                    "tab_id": { "type": "integer" },
                    "tab_ids": { "type": "array", "items": { "type": "integer" } },
                    "selector": { "type": "string" },
                    "max_chars": { "type": "integer", "minimum": 400, "maximum": 12000 }
                },
                "required": ["action"]
            }
        }),
        json!({
            "name": "cua_playbooks",
            "description": "Read or persist reusable site/app navigation rules in the shared white-box Playbook memory.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["read", "remember_rule", "pin"] },
                    "target_key": { "type": "string" },
                    "rule_markdown": { "type": "string" },
                    "pinned": { "type": "boolean" }
                },
                "required": ["action"]
            }
        }),
    ]
}

fn dispatch_mcp_readonly_rpc(req: &Value) -> Option<Value> {
    let id = req.get("id").cloned().unwrap_or(Value::Null);
    let method = req["method"].as_str().unwrap_or("");
    match method {
        "initialize" => {
            let client_ver = req["params"]["protocolVersion"]
                .as_str()
                .unwrap_or("2025-03-26");
            let negotiated = if client_ver == "2024-11-05" {
                "2024-11-05"
            } else {
                "2025-03-26"
            };
            Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": negotiated,
                    "capabilities": {
                        "tools": { "listChanged": false }
                    },
                    "serverInfo": {
                        "name": "deskpilot",
                        "version": "0.1.0"
                    },
                    "instructions": "Local DeskPilot MCP bridge: inspect active browser/desktop state & multi-tab content silently, draw non-clicking Aurora highlights or LaTeX/SVG chalkboard notes, manage site Playbooks, or delegate bounded Browser/Desktop GUI tasks."
                }
            }))
        }
        "ping" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {}
        })),
        "tools/list" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "tools": mcp_tools_schema()
            }
        })),
        _ => None,
    }
}

async fn handle_mcp_post(
    State(st): State<BridgeState>,
    headers: HeaderMap,
    Json(rpc): Json<Value>,
) -> Response {
    if let Err(err) = verify_bearer(&headers, st.token.as_deref()) {
        return err.into_response();
    }
    let method = rpc["method"].as_str().unwrap_or("");
    if method.starts_with("notifications/") || rpc.get("id").is_none() {
        return StatusCode::ACCEPTED.into_response();
    }
    if let Some(resp) = dispatch_mcp_readonly_rpc(&rpc) {
        return Json(resp).into_response();
    }

    let id = rpc.get("id").cloned().unwrap_or(Value::Null);
    if method != "tools/call" {
        return Json(json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {
                "code": -32601,
                "message": format!("Method '{method}' not found")
            }
        }))
        .into_response();
    }

    let tool_name = rpc["params"]["name"].as_str().unwrap_or("");
    let args = rpc["params"]
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));

    let (is_err, out_val) = match tool_name {
        "cua_run_task" => {
            static MCP_RUN_SEQ: AtomicU64 = AtomicU64::new(1);
            let goal = args["goal"].as_str().unwrap_or("").trim().to_string();
            if goal.is_empty() {
                (true, json!({ "ok": false, "error": "goal is required" }))
            } else {
                let snap = st.runner.snapshot().await;
                let mode = match args["mode"].as_str() {
                    Some("desktop") => ExecutionMode::Desktop,
                    Some("browser") => ExecutionMode::Browser,
                    _ => snap.mode,
                };
                let no_submit = args["no_submit"].as_bool().unwrap_or(false);
                let max_steps = args["max_steps"]
                    .as_u64()
                    .map(|n| (n as usize).clamp(5, 80))
                    .unwrap_or(snap.default_max_steps);
                let req = prepare_bridge_run_request(RunTaskRequest {
                    goal,
                    model: "auto".to_string(),
                    mode,
                    track: snap.track,
                    speed: snap.speed,
                    tempo: Some(snap.tempo),
                    start_url: args["start_url"].as_str().map(ToOwned::to_owned),
                    max_steps,
                    reset_session: true,
                    non_interactive: true,
                    interactive_wakeup: Some(true),
                    gate_timeout_secs: Some(180),
                    attachments: Vec::new(),
                });
                let owner = RunOwner::Bridge(format!(
                    "mcp_call_{}",
                    MCP_RUN_SEQ.fetch_add(1, Ordering::Relaxed)
                ));
                match st.runner.launch_task(req, owner, no_submit).await {
                    Ok((run_id, job)) => {
                        let mut guard = StopOnDisconnect(st.runner.clone(), Some(run_id));
                        let res = job.await.map_err(|e| e.to_string()).and_then(|r| r);
                        guard.1 = None;
                        match res {
                            Ok(receipt) => (
                                false,
                                serde_json::to_value(receipt)
                                    .unwrap_or_else(|_| json!({"ok": true})),
                            ),
                            Err(e) => (true, json!({ "ok": false, "error": e })),
                        }
                    }
                    Err(e) => (true, json!({ "ok": false, "error": e })),
                }
            }
        }
        "cua_inspect_screen" => {
            let scope = args["scope"].as_str().unwrap_or("summary");
            if scope == "summary" {
                let v = st
                    .live_duplex
                    .execute_mcp_bridge_tool("describe_screen_state", &json!({}))
                    .await;
                (v["ok"] == false, v)
            } else {
                let q = args["question"].as_str().unwrap_or(
                    "Read and summarize the focal text, selection, or UI state accurately.",
                );
                let auto_hl = args["auto_highlight"].as_bool().unwrap_or(true);
                let v = st
                    .live_duplex
                    .execute_mcp_bridge_tool(
                        "inspect_cursor_closeup",
                        &json!({
                            "question": q,
                            "scope": scope,
                            "auto_highlight": auto_hl,
                        }),
                    )
                    .await;
                (v["ok"] == false, v)
            }
        }
        "cua_highlight_screen" => {
            let v = st
                .live_duplex
                .execute_mcp_bridge_tool("highlight_on_screen", &args)
                .await;
            (v["ok"] == false, v)
        }
        "cua_chalkboard" => {
            let v = st
                .live_duplex
                .execute_mcp_bridge_tool("present_chalkboard", &args)
                .await;
            (v["ok"] == false, v)
        }
        "cua_browser_tabs" => {
            let v = st
                .live_duplex
                .execute_mcp_bridge_tool("inspect_browser_tabs", &args)
                .await;
            (v["ok"] == false, v)
        }
        "cua_playbooks" => {
            let v = st
                .live_duplex
                .execute_mcp_bridge_tool("manage_playbook_memory", &args)
                .await;
            (v["ok"] == false, v)
        }
        other => (
            true,
            json!({ "ok": false, "error": format!("Unknown MCP tool '{other}'") }),
        ),
    };

    let pretty = serde_json::to_string_pretty(&out_val).unwrap_or_else(|_| out_val.to_string());
    Json(json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": {
            "content": [{ "type": "text", "text": pretty }],
            "structuredContent": out_val,
            "isError": is_err
        }
    }))
    .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bridge_requires_enabled_control_and_request_identity() {
        let mut h = HeaderMap::new();
        assert!(verify_bearer(&h, None).is_err());
        assert!(caller(&h, None).is_err());
        h.insert("authorization", "Bearer mock".parse().unwrap());
        assert!(verify_bearer(&h, Some("other")).is_err());
        assert!(verify_bearer(&h, Some("mock")).is_ok());
        assert!(caller(&h, Some("mock")).is_err());
        h.insert("x-cua-request-id", "call-12345".parse().unwrap());
        assert!(caller(&h, Some("other")).is_err());
        assert!(matches!(caller(&h, Some("mock")), Ok(RunOwner::Bridge(_))));
    }

    #[test]
    fn mcp_initialize_and_tools_list_conform_to_streamable_http_spec() {
        let init_resp = dispatch_mcp_readonly_rpc(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2025-03-26" }
        }))
        .expect("initialize response");
        assert_eq!(init_resp["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(init_resp["result"]["serverInfo"]["name"], "deskpilot");

        let legacy_init = dispatch_mcp_readonly_rpc(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "initialize",
            "params": { "protocolVersion": "2024-11-05" }
        }))
        .expect("legacy initialize response");
        assert_eq!(legacy_init["result"]["protocolVersion"], "2024-11-05");

        let list_resp = dispatch_mcp_readonly_rpc(&json!({
            "jsonrpc": "2.0",
            "id": "list-1",
            "method": "tools/list"
        }))
        .expect("tools/list response");
        let tools = list_resp["result"]["tools"]
            .as_array()
            .expect("tools array");
        assert_eq!(tools.len(), 6);
        let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
        assert!(names.contains(&"cua_run_task"));
        assert!(names.contains(&"cua_inspect_screen"));
        assert!(names.contains(&"cua_highlight_screen"));
        assert!(names.contains(&"cua_chalkboard"));
        assert!(names.contains(&"cua_browser_tabs"));
        assert!(names.contains(&"cua_playbooks"));
    }
}
