use super::openai::map_rich_browser_tool_call;
use super::types::{
    BrowserTrack, CanonicalAction, EngineId, ExecutionMode, MouseButton, ObservationFrame,
    PlannedActionBatch, SafetyPrompt, StepUsage, StreamProgressFn, ThinkingSpeed, TurnOutcome,
    VendorCallBinding, VendorCursor, ViewportPoint,
};
use crate::config::AppConfig;
use serde_json::{json, Value};
use std::time::Instant;

const GEMINI_API_REVISION: &str = "2026-05-20";

pub struct GeminiDriver {
    config: AppConfig,
    client: reqwest::Client,
}

impl GeminiDriver {
    pub fn new(config: AppConfig, client: reqwest::Client) -> Self {
        Self { config, client }
    }

    fn api_key(&self) -> Result<String, String> {
        self.config.gemini_api_key().ok_or_else(|| {
            "未配置 GEMINI_API_KEY（请在右上角设置中填写或配置环境变量）".to_string()
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn begin_goal(
        &self,
        model: &str,
        mode: ExecutionMode,
        track: BrowserTrack,
        speed: ThinkingSpeed,
        cache_key: &str,
        goal: &str,
        playbook_hint: Option<&str>,
        prev_turn_id: Option<&str>,
        initial_frame: &ObservationFrame,
        on_progress: Option<StreamProgressFn>,
    ) -> Result<TurnOutcome, String> {
        if mode == ExecutionMode::Browser
            && matches!(track, BrowserTrack::HybridSom | BrowserTrack::A11yRef)
        {
            return self
                .begin_rich_browser_goal(
                    model,
                    track,
                    speed,
                    cache_key,
                    goal,
                    playbook_hint,
                    prev_turn_id,
                    initial_frame,
                    on_progress,
                )
                .await;
        }

        let b64 = initial_frame
            .screenshot_b64
            .as_deref()
            .ok_or_else(|| "Missing initial screenshot_b64 for Gemini computer_use".to_string())?;
        if let Some(ref cb) = on_progress {
            cb(format!(
                "Gemini 4 正在首轮直审画面与环境态势（{}档）...",
                thinking_label(speed)
            ));
        }

        let sys_instr = match playbook_hint.map(str::trim).filter(|s| !s.is_empty()) {
            Some(pb) => format!(
                "{}\n\n[Site/App Playbook Memory]:\n{pb}",
                gemini_system_instruction(mode)
            ),
            None => gemini_system_instruction(mode).to_string(),
        };

        let mut body = json!({
            "model": model,
            "generation_config": gemini_gen_config(speed),
            "system_instruction": sys_instr,
            "tools": gemini_pixel_tools(mode),
            "input": [
                {
                    "type": "text",
                    "text": format!("{goal}\n{}", initial_frame.telemetry_line())
                },
                { "type": "image", "data": b64, "mime_type": "image/png" }
            ]
        });
        if let Some(pid) = prev_turn_id {
            body["previous_interaction_id"] = json!(pid);
        }

        let (data, usage) = self.post_interactions(&body).await?;
        self.parse_response(&data, model, mode, track, cache_key, usage)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn submit_observation(
        &self,
        last_batch: &PlannedActionBatch,
        action_notes: &[String],
        opportunistic_sidecar: &[Value],
        safety_acknowledged: bool,
        speed: ThinkingSpeed,
        steering_note: Option<&str>,
        next_frame: &ObservationFrame,
        on_progress: Option<StreamProgressFn>,
    ) -> Result<TurnOutcome, String> {
        if last_batch.next_cursor.mode == ExecutionMode::Browser
            && matches!(
                last_batch.next_cursor.track,
                BrowserTrack::HybridSom | BrowserTrack::A11yRef
            )
        {
            return self
                .submit_rich_browser_observation(
                    last_batch,
                    action_notes,
                    opportunistic_sidecar,
                    safety_acknowledged,
                    speed,
                    steering_note,
                    next_frame,
                    on_progress,
                )
                .await;
        }

        if let Some(ref cb) = on_progress {
            cb(format!(
                "已回传新帧与窗口焦点标尺，Gemini 正在规划下一步（{}档）...",
                thinking_label(speed)
            ));
        }

        let b64 = next_frame
            .screenshot_b64
            .as_deref()
            .ok_or_else(|| "Missing screenshot_b64 for Gemini function_result".to_string())?;
        let url_str = next_frame
            .current_url
            .as_deref()
            .unwrap_or("desktop://windows");

        let total = last_batch.call_bindings.len().max(1);
        let mut fn_results = Vec::with_capacity(total);
        for (idx, binding) in last_batch.call_bindings.iter().enumerate() {
            let note = action_notes
                .get(idx)
                .cloned()
                .unwrap_or_else(|| "skipped: batch interrupted".to_string());
            let mut status_obj = json!({
                "status": if note.starts_with("skipped") || note.contains("interrupted") { "skipped" } else {"ok"},
                "effect": note,
                "url": url_str,
                "telemetry": next_frame.telemetry_line(),
            });
            if idx + 1 == total {
                if !opportunistic_sidecar.is_empty() {
                    status_obj["completed_background_tasks"] = json!(opportunistic_sidecar);
                }
                if let Some(g) = steering_note.map(str::trim).filter(|s| !s.is_empty()) {
                    status_obj["IMPORTANT_NEW_USER_INSTRUCTION"] = json!(format!(
                        "User appended a new instruction mid-task — adapt your plan immediately: {g}"
                    ));
                }
            }
            if binding.requires_confirmation && safety_acknowledged && status_obj["status"] == "ok"
            {
                status_obj["safety_acknowledgement"] = json!("true");
            }
            let mut content = vec![json!({
                "type": "text",
                "text": status_obj.to_string()
            })];
            if idx + 1 == total {
                content.push(json!({
                    "type": "image",
                    "data": b64,
                    "mime_type": "image/png"
                }));
                if let Some(ref crop) = next_frame.region_crop_b64 {
                    content.push(json!({
                        "type": "image",
                        "data": crop,
                        "mime_type": "image/png"
                    }));
                }
            }
            fn_results.push(json!({
                "type": "function_result",
                "call_id": binding.call_id,
                "name": binding.fn_name,
                "result": content
            }));
        }

        let body = json!({
            "model": last_batch.next_cursor.model,
            "previous_interaction_id": last_batch.next_cursor.turn_id,
            "generation_config": gemini_gen_config(speed),
            "tools": gemini_pixel_tools(last_batch.next_cursor.mode),
            "input": fn_results
        });
        let (data, usage) = self.post_interactions(&body).await?;
        self.parse_response(
            &data,
            &last_batch.next_cursor.model,
            last_batch.next_cursor.mode,
            last_batch.next_cursor.track,
            &last_batch.next_cursor.cache_key,
            usage,
        )
    }

    #[allow(clippy::too_many_arguments)]
    async fn begin_rich_browser_goal(
        &self,
        model: &str,
        track: BrowserTrack,
        speed: ThinkingSpeed,
        cache_key: &str,
        goal: &str,
        playbook_hint: Option<&str>,
        prev_turn_id: Option<&str>,
        initial_frame: &ObservationFrame,
        on_progress: Option<StreamProgressFn>,
    ) -> Result<TurnOutcome, String> {
        if let Some(ref cb) = on_progress {
            cb(format!(
                "Gemini 融合感知引擎正在解析页面视图与 [ref] 锚点（{}档）...",
                thinking_label(speed)
            ));
        }
        let snap_json = initial_frame
            .a11y_snapshot
            .as_ref()
            .and_then(|s| serde_json::to_string(s).ok())
            .unwrap_or_else(|| "{}".to_string());
        let mut input_blocks = vec![json!({
            "type": "text",
            "text": format!(
                "Goal: {goal}\n{}\n\nCurrent BrowserReadV1 snapshot:\n{snap_json}",
                initial_frame.telemetry_line()
            )
        })];
        if track == BrowserTrack::HybridSom {
            if let Some(ref b64) = initial_frame.screenshot_b64 {
                input_blocks.push(json!({
                    "type": "image",
                    "data": b64,
                    "mime_type": "image/png"
                }));
            }
        }

        let base_sys = "You control a multi-tab embedded browser via Fused Set-of-Marks + BrowserReadV1 [ref] tools. \
            Prefer `fill_form` for multi-field entry, `extract_page_markdown` for reading long text/tables, \
            `background_web_research` + `wait_for_background_tasks` for parallel external verification, \
            `inspect_media_clip` for webpage <video>/<audio>, `open_tab`/`switch_tab` for multi-page tasks, \
            and `click_element`/`type_element` for `[eN]` targets. \
            Format your final response in clean Markdown. Never attempt to bypass login/CAPTCHA challenges.";
        let sys_instr = match playbook_hint.map(str::trim).filter(|s| !s.is_empty()) {
            Some(pb) => format!("{base_sys}\n\n[Site/App Playbook Memory]:\n{pb}"),
            None => base_sys.to_string(),
        };

        let mut body = json!({
            "model": model,
            "generation_config": gemini_gen_config(speed),
            "system_instruction": sys_instr,
            "tools": gemini_rich_browser_tools(track == BrowserTrack::HybridSom),
            "input": input_blocks
        });
        if let Some(pid) = prev_turn_id {
            body["previous_interaction_id"] = json!(pid);
        }
        let (data, usage) = self.post_interactions(&body).await?;
        self.parse_response(
            &data,
            model,
            ExecutionMode::Browser,
            track,
            cache_key,
            usage,
        )
    }

    #[allow(clippy::too_many_arguments)]
    async fn submit_rich_browser_observation(
        &self,
        last_batch: &PlannedActionBatch,
        action_notes: &[String],
        opportunistic_sidecar: &[Value],
        safety_acknowledged: bool,
        speed: ThinkingSpeed,
        steering_note: Option<&str>,
        next_frame: &ObservationFrame,
        on_progress: Option<StreamProgressFn>,
    ) -> Result<TurnOutcome, String> {
        let track = last_batch.next_cursor.track;
        if let Some(ref cb) = on_progress {
            cb("Gemini 正在结合最新融合感知快照继续规划...".to_string());
        }
        let total = last_batch.call_bindings.len().max(1);
        let mut fn_results = Vec::with_capacity(total);
        for (idx, binding) in last_batch.call_bindings.iter().enumerate() {
            let note = action_notes
                .get(idx)
                .cloned()
                .unwrap_or_else(|| "skipped: batch interrupted".to_string());
            let mut result_blocks = Vec::new();
            let mut res_json = json!({"effect":note});
            if binding.requires_confirmation
                && safety_acknowledged
                && !note.starts_with("skipped")
                && !note.contains("interrupted")
            {
                res_json["safety_acknowledgement"] = json!("true");
            }
            if idx + 1 == total {
                res_json["telemetry"] = json!(next_frame.telemetry_line());
                res_json["extracted_content"] = json!(next_frame.extracted_content);
                res_json["snapshot"] = json!(next_frame.a11y_snapshot);
                if !opportunistic_sidecar.is_empty() {
                    res_json["completed_background_tasks"] = json!(opportunistic_sidecar);
                }
                if let Some(g) = steering_note.map(str::trim).filter(|s| !s.is_empty()) {
                    res_json["IMPORTANT_NEW_USER_INSTRUCTION"] = json!(format!(
                        "User appended a new instruction mid-task — adapt your plan immediately: {g}"
                    ));
                }
                result_blocks.push(json!({ "type": "text", "text": res_json.to_string() }));
                if track == BrowserTrack::HybridSom {
                    if let Some(ref b64) = next_frame.screenshot_b64 {
                        result_blocks.push(json!({
                            "type": "image",
                            "data": b64,
                            "mime_type": "image/png"
                        }));
                    }
                    if let Some(ref crop) = next_frame.region_crop_b64 {
                        result_blocks.push(json!({
                            "type": "image",
                            "data": crop,
                            "mime_type": "image/png"
                        }));
                    }
                }
            } else {
                result_blocks.push(json!({
                    "type": "text",
                    "text": res_json.to_string()
                }));
            }
            fn_results.push(json!({
                "type": "function_result",
                "call_id": binding.call_id,
                "name": binding.fn_name,
                "result": result_blocks
            }));
        }
        let body = json!({
            "model": last_batch.next_cursor.model,
            "previous_interaction_id": last_batch.next_cursor.turn_id,
            "generation_config": gemini_gen_config(speed),
            "tools": gemini_rich_browser_tools(track == BrowserTrack::HybridSom),
            "input": fn_results
        });
        let (data, usage) = self.post_interactions(&body).await?;
        self.parse_response(
            &data,
            &last_batch.next_cursor.model,
            ExecutionMode::Browser,
            track,
            &last_batch.next_cursor.cache_key,
            usage,
        )
    }

    fn parse_response(
        &self,
        data: &Value,
        model: &str,
        mode: ExecutionMode,
        track: BrowserTrack,
        cache_key: &str,
        usage: StepUsage,
    ) -> Result<TurnOutcome, String> {
        let turn_id = data["id"]
            .as_str()
            .ok_or_else(|| "Gemini interaction response missing id".to_string())?
            .to_string();
        let next_cursor = VendorCursor {
            engine: EngineId::Gemini,
            model: model.to_string(),
            mode,
            track,
            turn_id,
            cache_key: cache_key.to_string(),
        };

        let steps = data["steps"]
            .as_array()
            .or_else(|| data["outputs"].as_array())
            .cloned()
            .unwrap_or_default();
        let calls: Vec<&Value> = steps
            .iter()
            .filter(|item| item["type"].as_str() == Some("function_call"))
            .collect();

        if calls.is_empty() {
            let final_text = extract_gemini_text(data, &steps);
            return Ok(TurnOutcome::Completed {
                next_cursor,
                final_text,
                usage,
            });
        }

        let mut actions = Vec::with_capacity(calls.len());
        let mut bindings = Vec::with_capacity(calls.len());
        let mut intents = Vec::new();
        let mut tool_thoughts = Vec::new();
        let mut safety_prompt: Option<SafetyPrompt> = None;

        for fc in calls {
            let call_id = fc["id"]
                .as_str()
                .or_else(|| fc["call_id"].as_str())
                .unwrap_or("call_gemini")
                .to_string();
            let name = fc["name"].as_str().unwrap_or("click").to_string();
            let args = &fc["arguments"];

            if let Some(sd) = args.get("safety_decision") {
                if sd["decision"].as_str() == Some("require_confirmation") {
                    let explanation = sd["explanation"]
                        .as_str()
                        .unwrap_or("Gemini 安全护栏要求人工确认此高风险操作");
                    safety_prompt = Some(SafetyPrompt {
                        reason: explanation.to_string(),
                        raw_checks: sd.clone(),
                    });
                }
            }

            let act = if mode == ExecutionMode::Browser
                && matches!(track, BrowserTrack::HybridSom | BrowserTrack::A11yRef)
            {
                map_rich_browser_tool_call(&name, args)
            } else {
                map_gemini_computer_use_call(&name, args)
            };

            if let Some(intent) = args["intent"].as_str().filter(|s| !s.trim().is_empty()) {
                intents.push(intent.trim().to_string());
            } else {
                intents.push(act.human_badge());
            }
            if let Some(th) = args["thought"].as_str().filter(|s| !s.trim().is_empty()) {
                tool_thoughts.push(th.trim().to_string());
            }

            actions.push(act);
            bindings.push(VendorCallBinding {
                call_id,
                fn_name: name,
                is_async: false,
                requires_confirmation: args
                    .get("safety_decision")
                    .is_some_and(|sd| sd["decision"] == "require_confirmation"),
            });
        }

        let reasoning = extract_gemini_thought(data, &steps).or_else(|| {
            if tool_thoughts.is_empty() {
                None
            } else {
                Some(tool_thoughts.join(" "))
            }
        });

        Ok(TurnOutcome::Execute(PlannedActionBatch {
            next_cursor,
            reasoning,
            intent_summary: intents.join(" → "),
            actions,
            call_bindings: bindings,
            safety_prompt,
            usage,
        }))
    }

    async fn post_interactions(&self, body: &Value) -> Result<(Value, StepUsage), String> {
        let key = self.api_key()?;
        let t0 = Instant::now();
        let url = format!(
            "{}/interactions",
            self.config.gemini_base_url.trim_end_matches('/')
        );
        let resp = self
            .client
            .post(&url)
            .header("x-goog-api-key", key)
            .header("Api-Revision", GEMINI_API_REVISION)
            .json(body)
            .send()
            .await
            .map_err(|e| format!("Gemini request failed: {e}"))?;
        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|e| format!("Gemini read body failed: {e}"))?;
        if !status.is_success() {
            return Err(format!("Gemini HTTP {status}: {}", truncate(&text, 480)));
        }
        let val: Value =
            serde_json::from_str(&text).map_err(|e| format!("Gemini invalid JSON: {e}"))?;
        let u = &val["usage"];
        let usage = StepUsage {
            input_tokens: u["total_input_tokens"].as_u64().unwrap_or(0),
            cached_tokens: u["total_cached_tokens"].as_u64().unwrap_or(0),
            output_tokens: u["total_output_tokens"].as_u64().unwrap_or(0),
            elapsed_ms: t0.elapsed().as_millis() as u64,
        };
        Ok((val, usage))
    }
}

fn gemini_gen_config(speed: ThinkingSpeed) -> Value {
    let level = match speed {
        ThinkingSpeed::Fast => "low",
        ThinkingSpeed::Balanced => "medium",
    };
    json!({ "thinking_level": level })
}

fn thinking_label(speed: ThinkingSpeed) -> &'static str {
    match speed {
        ThinkingSpeed::Fast => "敏捷反射",
        ThinkingSpeed::Balanced => "深度审视",
    }
}

fn gemini_pixel_tools(mode: ExecutionMode) -> Value {
    let mut tools = vec![gemini_computer_use_tool(mode)];
    if mode == ExecutionMode::Desktop {
        let thought_desc =
            "Concise 1-sentence observation & reasoning explaining why you chose this step.";
        tools.push(json!({
            "type": "function",
            "name": "inspect_region",
            "description": "Crop a 1:1 native high-DPI zoom slice of a dense desktop UI area or small text (0..1000 coordinates).",
            "parameters": {
                "type": "object",
                "properties": {
                    "x1_permille": { "type": "number" },
                    "y1_permille": { "type": "number" },
                    "x2_permille": { "type": "number" },
                    "y2_permille": { "type": "number" },
                    "thought": { "type": "string", "description": thought_desc },
                    "intent": { "type": "string" }
                },
                "required": ["x1_permille", "y1_permille", "x2_permille", "y2_permille", "intent"]
            }
        }));
        tools.push(json!({
            "type": "function",
            "name": "background_web_research",
            "description": "Launch a non-blocking background web research query while continuing desktop actions.",
            "parameters": {
                "type": "object",
                "properties": {
                    "query": { "type": "string" },
                    "task_handle": { "type": "string" },
                    "allowed_domains": { "type": "array", "items": { "type": "string" } },
                    "thought": { "type": "string", "description": thought_desc },
                    "intent": { "type": "string" }
                },
                "required": ["query", "task_handle", "intent"]
            }
        }));
        tools.push(json!({
            "type": "function",
            "name": "wait_for_background_tasks",
            "description": "Wait for selected background task_handles from earlier background_web_research calls.",
            "parameters": {
                "type": "object",
                "properties": {
                    "task_handles": { "type": "array", "items": { "type": "string" } },
                    "thought": { "type": "string", "description": thought_desc },
                    "intent": { "type": "string" }
                },
                "required": ["task_handles", "intent"]
            }
        }));
    }
    Value::Array(tools)
}

fn gemini_computer_use_tool(mode: ExecutionMode) -> Value {
    match mode {
        ExecutionMode::Browser => json!({
            "type": "computer_use",
            "environment": "browser",
            "enable_prompt_injection_detection": true,
            "excluded_predefined_functions": ["open_web_browser"]
        }),
        ExecutionMode::Desktop => json!({
            "type": "computer_use",
            "environment": "desktop",
            "enable_prompt_injection_detection": true
        }),
    }
}

fn map_gemini_computer_use_call(name: &str, args: &Value) -> CanonicalAction {
    let norm_pt = |xk: &str, yk: &str| {
        let nx = args[xk].as_f64().unwrap_or(500.0);
        let ny = args[yk].as_f64().unwrap_or(500.0);
        ViewportPoint::clamped(nx / 1000.0, ny / 1000.0)
    };
    let lower = name.to_ascii_lowercase();
    match lower.as_str() {
        "click" | "click_at" => CanonicalAction::Click {
            point: norm_pt("x", "y"),
            button: MouseButton::Left,
            double: false,
            modifiers: Vec::new(),
        },
        "double_click" | "double_click_at" => CanonicalAction::Click {
            point: norm_pt("x", "y"),
            button: MouseButton::Left,
            double: true,
            modifiers: Vec::new(),
        },
        "right_click" | "right_click_at" => CanonicalAction::Click {
            point: norm_pt("x", "y"),
            button: MouseButton::Right,
            double: false,
            modifiers: Vec::new(),
        },
        "move" | "hover_at" | "mouse_move" => CanonicalAction::Move {
            point: norm_pt("x", "y"),
        },
        "drag" | "drag_and_drop" => CanonicalAction::Drag {
            from: norm_pt("x", "y"),
            to: if args.get("destination_x").is_some() {
                norm_pt("destination_x", "destination_y")
            } else {
                norm_pt("end_x", "end_y")
            },
        },
        "type" | "type_text" | "type_text_at" => {
            let opt_pt = if args.get("x").is_some() && !args["x"].is_null() {
                Some(norm_pt("x", "y"))
            } else {
                None
            };
            CanonicalAction::TypeText {
                text: args["text"].as_str().unwrap_or("").to_string(),
                point: opt_pt,
                clear_first: args["clear_before_typing"].as_bool().unwrap_or(false),
                press_enter: args["press_enter"].as_bool().unwrap_or(false),
            }
        }
        "press_keys" | "key_combination" | "keypress" => {
            let keys = if let Some(arr) = args["keys"].as_array() {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(ToOwned::to_owned)
                    .collect()
            } else if let Some(s) = args["keys"].as_str().or_else(|| args["key"].as_str()) {
                s.split('+')
                    .map(|k| k.trim().to_string())
                    .filter(|k| !k.is_empty())
                    .collect()
            } else {
                vec!["ENTER".to_string()]
            };
            CanonicalAction::PressKeys { keys }
        }
        "scroll" | "scroll_at" | "scroll_document" => {
            let pt = if args.get("x").is_some() {
                norm_pt("x", "y")
            } else {
                ViewportPoint::clamped(0.5, 0.5)
            };
            let mag = args["magnitude"].as_i64().unwrap_or(480) as i32;
            let dir = args["direction"].as_str().unwrap_or("down");
            let (dx, dy) = match dir {
                "up" => (0, -mag.abs()),
                "left" => (-mag.abs(), 0),
                "right" => (mag.abs(), 0),
                _ => (0, mag.abs()),
            };
            CanonicalAction::Scroll {
                point: pt,
                delta_x: dx,
                delta_y: dy,
            }
        }
        "navigate" | "open_url" => CanonicalAction::Navigate {
            url: args["url"]
                .as_str()
                .unwrap_or("https://www.bing.com")
                .to_string(),
        },
        "search" => CanonicalAction::Navigate {
            url: "https://www.bing.com".to_string(),
        },
        "go_back" => CanonicalAction::GoBack,
        "go_forward" => CanonicalAction::GoForward,
        "inspect_region" | "background_web_research" | "wait_for_background_tasks" => {
            map_rich_browser_tool_call(&lower, args)
        }
        "wait" | "wait_5_seconds" => CanonicalAction::Wait {
            ms: args["seconds"]
                .as_u64()
                .map(|s| s.min(10) * 1000)
                .unwrap_or(1500),
        },
        _ => CanonicalAction::Screenshot,
    }
}

fn gemini_rich_browser_tools(include_visual_tools: bool) -> Value {
    let thought_desc =
        "Concise 1-sentence observation & reasoning explaining why you chose this step.";
    let mut tools = vec![
        json!({
            "type": "function",
            "name": "click_element",
            "description": "Click an interactive element by its BrowserReadV1 ref (e.g. 'e3').",
            "parameters": {
                "type": "object",
                "properties": {
                    "ref": { "type": "string" },
                    "thought": { "type": "string", "description": thought_desc },
                    "intent": { "type": "string" }
                },
                "required": ["ref", "intent"]
            }
        }),
        json!({
            "type": "function",
            "name": "type_element",
            "description": "Focus, clear, and fill text into an input/textarea/editor by its BrowserReadV1 ref.",
            "parameters": {
                "type": "object",
                "properties": {
                    "ref": { "type": "string" },
                    "text": { "type": "string" },
                    "press_enter": { "type": "boolean" },
                    "thought": { "type": "string", "description": thought_desc },
                    "intent": { "type": "string" }
                },
                "required": ["ref", "text", "intent"]
            }
        }),
        json!({
            "type": "function",
            "name": "fill_form",
            "description": "Coherently fill multiple form fields in one turn and optionally click a submit button ref.",
            "parameters": {
                "type": "object",
                "properties": {
                    "fields": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "ref": { "type": "string" },
                                "text": { "type": "string" }
                            },
                            "required": ["ref", "text"]
                        }
                    },
                    "submit_ref": { "type": "string" },
                    "thought": { "type": "string", "description": thought_desc },
                    "intent": { "type": "string" }
                },
                "required": ["fields", "intent"]
            }
        }),
        json!({
            "type": "function",
            "name": "press_hotkey",
            "description": "Send keyboard shortcut such as 'Ctrl+A', 'Ctrl+Enter', 'Escape', 'Tab', 'Shift+Tab'.",
            "parameters": {
                "type": "object",
                "properties": {
                    "combo": { "type": "string" },
                    "thought": { "type": "string", "description": thought_desc },
                    "intent": { "type": "string" }
                },
                "required": ["combo", "intent"]
            }
        }),
        json!({
            "type": "function",
            "name": "scroll_page",
            "description": "Scroll the current webpage viewport up or down.",
            "parameters": {
                "type": "object",
                "properties": {
                    "direction": { "type": "string", "enum": ["down", "up"] },
                    "pixels": { "type": "integer" },
                    "thought": { "type": "string", "description": thought_desc },
                    "intent": { "type": "string" }
                },
                "required": ["direction", "intent"]
            }
        }),
        json!({
            "type": "function",
            "name": "navigate_url",
            "description": "Navigate the active browser tab to an HTTP/HTTPS URL or search query.",
            "parameters": {
                "type": "object",
                "properties": {
                    "url": { "type": "string" },
                    "thought": { "type": "string", "description": thought_desc },
                    "intent": { "type": "string" }
                },
                "required": ["url", "intent"]
            }
        }),
        json!({
            "type": "function",
            "name": "open_tab",
            "description": "Open a URL or search query in a new browser tab and switch to it.",
            "parameters": {
                "type": "object",
                "properties": {
                    "url": { "type": "string" },
                    "thought": { "type": "string", "description": thought_desc },
                    "intent": { "type": "string" }
                },
                "required": ["url", "intent"]
            }
        }),
        json!({
            "type": "function",
            "name": "switch_tab",
            "description": "Switch to an existing open browser tab by its numeric ID from [Telemetry] tabs=[#1* ... | #2 ...].",
            "parameters": {
                "type": "object",
                "properties": {
                    "tab_id": { "type": "integer" },
                    "thought": { "type": "string", "description": thought_desc },
                    "intent": { "type": "string" }
                },
                "required": ["tab_id", "intent"]
            }
        }),
        json!({
            "type": "function",
            "name": "close_tab",
            "description": "Close a browser tab by numeric ID (pass 0 to close active tab).",
            "parameters": {
                "type": "object",
                "properties": {
                    "tab_id": { "type": "integer" },
                    "thought": { "type": "string", "description": thought_desc },
                    "intent": { "type": "string" }
                },
                "required": ["tab_id", "intent"]
            }
        }),
        json!({
            "type": "function",
            "name": "extract_page_markdown",
            "description": "Extract full readable page text and tables in one shot (optional CSS selector).",
            "parameters": {
                "type": "object",
                "properties": {
                    "selector": { "type": "string" },
                    "thought": { "type": "string", "description": thought_desc },
                    "intent": { "type": "string" }
                },
                "required": ["intent"]
            }
        }),
        json!({
            "type": "function",
            "name": "read_tab_content",
            "description": "Silently extract readable Markdown & tables from another open browser tab by numeric tab_id WITHOUT switching away from the active tab.",
            "parameters": {
                "type": "object",
                "properties": {
                    "tab_id": { "type": "integer" },
                    "selector": { "type": "string" },
                    "thought": { "type": "string", "description": thought_desc },
                    "intent": { "type": "string" }
                },
                "required": ["tab_id", "intent"]
            }
        }),
    ];

    if include_visual_tools {
        tools.push(json!({
            "type": "function",
            "name": "click_coordinates",
            "description": "Visual fallback click using 0..1000 normalized viewport coordinates for canvas or unlabeled icon widgets.",
            "parameters": {
                "type": "object",
                "properties": {
                    "x_permille": { "type": "number" },
                    "y_permille": { "type": "number" },
                    "double_click": { "type": "boolean" },
                    "modifier": { "type": "string", "enum": ["none", "CTRL", "SHIFT", "ALT"] },
                    "thought": { "type": "string", "description": thought_desc },
                    "intent": { "type": "string" }
                },
                "required": ["x_permille", "y_permille", "intent"]
            }
        }));
        tools.push(json!({
            "type": "function",
            "name": "inspect_region",
            "description": "Crop a 1:1 high-resolution zoom slice of a dense UI area (0..1000 coordinates).",
            "parameters": {
                "type": "object",
                "properties": {
                    "x1_permille": { "type": "number" },
                    "y1_permille": { "type": "number" },
                    "x2_permille": { "type": "number" },
                    "y2_permille": { "type": "number" },
                    "thought": { "type": "string", "description": thought_desc },
                    "intent": { "type": "string" }
                },
                "required": ["x1_permille", "y1_permille", "x2_permille", "y2_permille", "intent"]
            }
        }));
    }
    tools.push(json!({
        "type": "function",
        "name": "background_web_research",
        "description": "Launch a non-blocking background web research lookup while continuing foreground browsing/form filling.",
        "parameters": {
            "type": "object",
            "properties": {
                "query": { "type": "string" },
                "task_handle": { "type": "string" },
                "allowed_domains": { "type": "array", "items": { "type": "string" } },
                "thought": { "type": "string", "description": thought_desc },
                "intent": { "type": "string" }
            },
            "required": ["query", "task_handle", "intent"]
        }
    }));
    tools.push(json!({
        "type": "function",
        "name": "wait_for_background_tasks",
        "description": "Wait for selected background task_handles when your next step depends on their findings.",
        "parameters": {
            "type": "object",
            "properties": {
                "task_handles": { "type": "array", "items": { "type": "string" } },
                "thought": { "type": "string", "description": thought_desc },
                "intent": { "type": "string" }
            },
            "required": ["task_handles", "intent"]
        }
    }));
    tools.push(json!({
        "type": "function",
        "name": "inspect_media_clip",
        "description": "Inspect a webpage <video>/<audio> element (e.g. 'video#0', 'audio#0') or local media file.",
        "parameters": {
            "type": "object",
            "properties": {
                "source": { "type": "string" },
                "question": { "type": "string" },
                "thought": { "type": "string", "description": thought_desc },
                "intent": { "type": "string" }
            },
            "required": ["source", "question", "intent"]
        }
    }));

    Value::Array(tools)
}

fn gemini_system_instruction(mode: ExecutionMode) -> &'static str {
    match mode {
        ExecutionMode::Browser => {
            "You control an already-open multi-tab built-in browser viewport. Use the telemetry tabs, scroll ruler, and focus info alongside the screenshot. \
             When [已核实参考事实] are provided in the prompt, trust and apply them directly without redundant visual re-verification. \
             Complete the requested stage cleanly, format your final response in clean Markdown, and never attempt to solve or click through CAPTCHA / anti-bot / login gates (stop and request human takeover if one appears)."
        }
        ExecutionMode::Desktop => {
            "You control the user's Windows desktop. Verify activeWindow in telemetry before typing, treat any [已核实参考事实] in the prompt as authoritative ground truth without switching windows to re-verify them, \
             complete the requested stage cleanly, format your final response in clean Markdown, and never attempt to bypass authentication or human verification challenges."
        }
    }
}

fn extract_gemini_thought(data: &Value, steps: &[Value]) -> Option<String> {
    let mut parts = Vec::new();
    for item in steps {
        match item["type"].as_str().unwrap_or("") {
            "thought" => {
                if let Some(t) = item["summary"]
                    .as_str()
                    .or_else(|| item["text"].as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    parts.push(t.to_string());
                }
            }
            "text" => {
                if let Some(t) = item["text"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    parts.push(t.to_string());
                }
            }
            _ => {}
        }
    }
    if parts.is_empty() {
        let fallback = extract_gemini_text(data, steps);
        if !fallback.trim().is_empty() {
            parts.push(fallback);
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("\n"))
    }
}

fn extract_gemini_text(data: &Value, steps: &[Value]) -> String {
    let mut parts = Vec::new();
    for item in steps {
        if item["type"].as_str() == Some("model_output") {
            if let Some(arr) = item["content"].as_array() {
                for b in arr {
                    if b["type"].as_str() == Some("text") {
                        if let Some(t) = b["text"].as_str() {
                            if !t.trim().is_empty() {
                                parts.push(t.trim().to_string());
                            }
                        }
                    }
                }
            }
        } else if item["type"].as_str() == Some("text") {
            if let Some(t) = item["text"].as_str() {
                if !t.trim().is_empty() {
                    parts.push(t.trim().to_string());
                }
            }
        }
    }
    if parts.is_empty() {
        if let Some(arr) = data["model_output"]["content"].as_array() {
            for b in arr {
                if let Some(t) = b["text"].as_str() {
                    if !t.trim().is_empty() {
                        parts.push(t.trim().to_string());
                    }
                }
            }
        }
    }
    parts.join("\n")
}

fn truncate(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}
