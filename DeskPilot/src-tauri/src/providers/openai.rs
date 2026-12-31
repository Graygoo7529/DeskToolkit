use super::types::{
    BrowserTrack, CanonicalAction, EngineId, ExecutionMode, FormFieldEntry, MouseButton,
    ObservationFrame, PlannedActionBatch, SafetyPrompt, StepUsage, StreamProgressFn, ThinkingSpeed,
    TurnOutcome, VendorCallBinding, VendorCursor, ViewportPoint,
};
use crate::config::AppConfig;
use serde_json::{json, Value};
use std::time::Instant;

pub struct OpenAiDriver {
    config: AppConfig,
    client: reqwest::Client,
}

fn openai_reasoning_cfg(speed: ThinkingSpeed) -> Value {
    let effort = match speed {
        ThinkingSpeed::Fast => "low",
        ThinkingSpeed::Balanced => "medium",
    };
    json!({
        "effort": effort,
        "summary": "auto"
    })
}

impl OpenAiDriver {
    pub fn new(config: AppConfig, client: reqwest::Client) -> Self {
        Self { config, client }
    }

    fn api_key(&self) -> Result<String, String> {
        self.config.openai_api_key().ok_or_else(|| {
            "未配置 OPENAI_API_KEY（请在右上角设置中填写或配置环境变量）".to_string()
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

        // CRITICAL OPENAI `computer` TOOL INVARIANT:
        // When `tools: [{"type": "computer"}]` is enabled with `previous_response_id`, OpenAI strictly
        // forbids `input_image` inside `role: "user"` messages (`HTTP 400: Computer tool only allows
        // input image without previous response.`). Screenshots MUST only enter via `computer_call_output`!
        let text_line = if prev_turn_id.is_some() {
            format!(
                "{goal}\n{}\n[System Note: New user turn. Screen pixels may have changed since your previous turn; issue a `screenshot` action first if you need to inspect the latest screen or click.]",
                initial_frame.telemetry_line()
            )
        } else {
            format!("{goal}\n{}", initial_frame.telemetry_line())
        };
        let sys_instructions = compose_instructions(pixel_instructions(mode), playbook_hint);

        let mut body = json!({
            "model": model,
            "prompt_cache_key": cache_key,
            "reasoning": openai_reasoning_cfg(speed),
            "tools": openai_pixel_tools(mode, model),
            "instructions": sys_instructions,
            "input": text_line,
        });
        if let Some(pid) = prev_turn_id {
            body["previous_response_id"] = json!(pid);
        }

        let (first_json, first_usage) = self
            .post_responses_streaming(&body, on_progress.clone())
            .await?;
        let first_outcome = self.parse_pixel_response(
            &first_json,
            model,
            mode,
            track,
            cache_key,
            initial_frame,
            first_usage.clone(),
        )?;

        if let TurnOutcome::Execute(ref batch) = first_outcome {
            let is_pure_screenshot = batch.actions.len() == 1
                && matches!(batch.actions[0], CanonicalAction::Screenshot)
                && batch.safety_prompt.is_none();
            if is_pure_screenshot && initial_frame.screenshot_b64.is_some() {
                if let Some(ref cb) = on_progress {
                    cb("已向模型注入高清初始屏幕帧与窗口态势，正在规划首步操作...".to_string());
                }
                let mut next = self
                    .submit_pixel_turn_items(
                        &batch.next_cursor,
                        &batch.call_bindings,
                        &["captured_initial_frame".to_string()],
                        &[],
                        None,
                        speed,
                        None,
                        initial_frame,
                        on_progress,
                    )
                    .await?;
                match &mut next {
                    TurnOutcome::Execute(b) => {
                        b.usage.input_tokens += first_usage.input_tokens;
                        b.usage.output_tokens += first_usage.output_tokens;
                        b.usage.elapsed_ms += first_usage.elapsed_ms;
                    }
                    TurnOutcome::Completed { usage, .. } => {
                        usage.input_tokens += first_usage.input_tokens;
                        usage.output_tokens += first_usage.output_tokens;
                        usage.elapsed_ms += first_usage.elapsed_ms;
                    }
                }
                return Ok(next);
            }
        }
        Ok(first_outcome)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn submit_observation(
        &self,
        last_batch: &PlannedActionBatch,
        action_notes: &[String],
        deferred_async_outputs: &[(String, String)],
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
                    deferred_async_outputs,
                    speed,
                    steering_note,
                    next_frame,
                    on_progress,
                )
                .await;
        }

        let ack = if safety_acknowledged {
            last_batch
                .safety_prompt
                .as_ref()
                .map(|s| s.raw_checks.clone())
        } else {
            None
        };
        self.submit_pixel_turn_items(
            &last_batch.next_cursor,
            &last_batch.call_bindings,
            action_notes,
            deferred_async_outputs,
            ack,
            speed,
            steering_note,
            next_frame,
            on_progress,
        )
        .await
    }

    /// Protocol-safe pixel/Desktop observation submission (`WP78`):
    /// - Strictly obeys OpenAI's `{"type": "computer"}` + `previous_response_id` invariant: NEVER injects
    ///   `input_image` inside `role: "user"`!
    /// - Delivers completed `async: true` `background_web_research` outputs first, followed by any
    ///   synchronous `function_call_output` (`inspect_region` lossless crop transcription / `wait_for_background_tasks`)
    ///   and/or `computer_call_output` (`detail: "original"` screenshot).
    #[allow(clippy::too_many_arguments)]
    async fn submit_pixel_turn_items(
        &self,
        cursor: &VendorCursor,
        bindings: &[VendorCallBinding],
        action_notes: &[String],
        deferred_async_outputs: &[(String, String)],
        ack_checks: Option<Value>,
        speed: ThinkingSpeed,
        steering_note: Option<&str>,
        frame: &ObservationFrame,
        on_progress: Option<StreamProgressFn>,
    ) -> Result<TurnOutcome, String> {
        let mut input_items = Vec::new();

        for (orig_cid, out_json) in deferred_async_outputs {
            input_items.push(json!({
                "type": "function_call_output",
                "call_id": orig_cid,
                "output": out_json,
            }));
        }

        let mut crop_reading_cache: Option<String> = None;
        for (idx, binding) in bindings.iter().enumerate() {
            if binding.is_async {
                continue;
            }
            if binding.fn_name == "computer" {
                let b64 = frame.screenshot_b64.as_deref().ok_or_else(|| {
                    "Missing screenshot_b64 for OpenAI computer_call_output".to_string()
                })?;
                let ack_array = ack_checks.clone().unwrap_or_else(|| json!([]));
                input_items.push(json!({
                    "type": "computer_call_output",
                    "call_id": binding.call_id,
                    "acknowledged_safety_checks": ack_array,
                    "output": {
                        "type": "computer_screenshot",
                        "image_url": format!("data:image/png;base64,{b64}"),
                        "detail": "original"
                    }
                }));
            } else {
                let note = action_notes
                    .get(idx)
                    .cloned()
                    .unwrap_or_else(|| "ok".to_string());
                let mut payload = json!({
                    "effect": note,
                    "telemetry": frame.telemetry_line(),
                });
                if binding.fn_name == "inspect_region" {
                    if let Some(ref crop_b64) = frame.region_crop_b64 {
                        if crop_reading_cache.is_none() {
                            crop_reading_cache = Some(
                                self.transcribe_native_region_crop(crop_b64)
                                    .await
                                    .unwrap_or_else(|e| format!("(crop helper unavailable: {e})")),
                            );
                        }
                        payload["native_1to1_crop_reading"] =
                            json!(crop_reading_cache.clone().unwrap_or_default());
                    }
                }
                input_items.push(json!({
                    "type": "function_call_output",
                    "call_id": binding.call_id,
                    "output": payload.to_string(),
                }));
            }
        }

        let mut status_text = frame.telemetry_line();
        if let Some(note) = steering_note.map(str::trim).filter(|s| !s.is_empty()) {
            status_text.push_str(&format!(
                "\n[HIGH-PRIORITY NEW USER INSTRUCTION — adapt your plan immediately]: {note}"
            ));
        }

        // Text-only `role: "user"` telemetry line (NEVER `input_image` when `computer` tool is active!)
        input_items.push(json!({
            "role": "user",
            "content": [{
                "type": "input_text",
                "text": status_text
            }]
        }));

        let body = json!({
            "model": cursor.model,
            "previous_response_id": cursor.turn_id,
            "prompt_cache_key": cursor.cache_key,
            "reasoning": openai_reasoning_cfg(speed),
            "tools": openai_pixel_tools(cursor.mode, &cursor.model),
            "input": input_items,
        });
        let (data, usage) = self.post_responses_streaming(&body, on_progress).await?;
        self.parse_pixel_response(
            &data,
            &cursor.model,
            cursor.mode,
            cursor.track,
            &cursor.cache_key,
            frame,
            usage,
        )
    }

    async fn transcribe_native_region_crop(&self, crop_png_b64: &str) -> Result<String, String> {
        let key = self.api_key()?;
        let url = format!(
            "{}/responses",
            self.config.openai_base_url.trim_end_matches('/')
        );
        let resp = self
            .client
            .post(&url)
            .bearer_auth(&key)
            .timeout(std::time::Duration::from_secs(14))
            .json(&json!({
                "model": "gpt-6-luna",
                "store": false,
                "input": [{
                    "role": "user",
                    "content": [
                        {
                            "type": "input_text",
                            "text": "Read this 1:1 native-DPI desktop region crop accurately. Transcribe all visible button/menu labels, small text, numbers, input values, and relative positions concisely."
                        },
                        {
                            "type": "input_image",
                            "image_url": format!("data:image/png;base64,{crop_png_b64}"),
                            "detail": "original"
                        }
                    ]
                }]
            }))
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if !resp.status().is_success() {
            return Err(format!("HTTP {}", resp.status()));
        }
        let body: Value = resp.json().await.map_err(|e| e.to_string())?;
        let outputs = body["output"].as_array().cloned().unwrap_or_default();
        Ok(extract_openai_message_text(&outputs))
    }

    #[allow(clippy::too_many_arguments)]
    fn parse_pixel_response(
        &self,
        data: &Value,
        model: &str,
        mode: ExecutionMode,
        track: BrowserTrack,
        cache_key: &str,
        frame: &ObservationFrame,
        usage: StepUsage,
    ) -> Result<TurnOutcome, String> {
        let turn_id = data["id"]
            .as_str()
            .ok_or_else(|| "OpenAI response missing id".to_string())?
            .to_string();
        let next_cursor = VendorCursor {
            engine: EngineId::OpenAi,
            model: model.to_string(),
            mode,
            track,
            turn_id,
            cache_key: cache_key.to_string(),
        };

        let outputs = data["output"].as_array().cloned().unwrap_or_default();
        let comp_call = outputs
            .iter()
            .find(|item| item["type"].as_str() == Some("computer_call"));
        let fn_calls: Vec<&Value> = outputs
            .iter()
            .filter(|item| item["type"].as_str() == Some("function_call"))
            .collect();

        if comp_call.is_some() || !fn_calls.is_empty() {
            let mut actions = Vec::new();
            let mut call_bindings = Vec::new();
            let mut intents = Vec::new();
            let mut safety_prompt: Option<SafetyPrompt> = None;

            for fc in &fn_calls {
                let cid = fc["call_id"].as_str().unwrap_or("call_fn").to_string();
                let name = fc["name"].as_str().unwrap_or("inspect_region").to_string();
                let is_async = fc["async"].as_bool().unwrap_or(false);
                let args: Value = fc["arguments"]
                    .as_str()
                    .and_then(|s| serde_json::from_str(s).ok())
                    .unwrap_or_else(|| json!({}));
                let act = map_rich_browser_tool_call(&name, &args);
                if let Some(intent) = args["intent"].as_str().filter(|s| !s.trim().is_empty()) {
                    intents.push(intent.trim().to_string());
                } else {
                    intents.push(act.human_badge());
                }
                actions.push(act);
                call_bindings.push(VendorCallBinding {
                    call_id: cid,
                    fn_name: name,
                    is_async,
                    requires_confirmation: false,
                });
            }

            if let Some(call) = comp_call {
                let call_id = call["call_id"]
                    .as_str()
                    .unwrap_or("call_unknown")
                    .to_string();
                let raw_actions = call["actions"].as_array().cloned().unwrap_or_default();
                let w = f64::from(frame.image_width.max(1));
                let h = f64::from(frame.image_height.max(1));

                let mut comp_acts = Vec::with_capacity(raw_actions.len());
                for act in &raw_actions {
                    let mapped = map_openai_pixel_action(act, w, h);
                    intents.push(mapped.human_badge());
                    comp_acts.push(mapped);
                }

                let pending = call
                    .get("pending_safety_checks")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                if !pending.is_empty() {
                    let reason = pending
                        .iter()
                        .filter_map(|p| p["message"].as_str().or_else(|| p["code"].as_str()))
                        .collect::<Vec<_>>()
                        .join("; ");
                    safety_prompt = Some(SafetyPrompt {
                        reason: if reason.is_empty() {
                            "OpenAI Computer-Use 请求高风险操作确认".to_string()
                        } else {
                            reason
                        },
                        raw_checks: Value::Array(pending),
                    });
                }

                // Keep `call_bindings` 1-to-1 aligned when only `computer` runs, or pack cleanly
                actions.extend(comp_acts);
                call_bindings.push(VendorCallBinding {
                    call_id,
                    fn_name: "computer".to_string(),
                    is_async: false,
                    requires_confirmation: safety_prompt.is_some(),
                });
            }

            let reasoning = extract_openai_reasoning(&outputs, true);
            return Ok(TurnOutcome::Execute(PlannedActionBatch {
                next_cursor,
                reasoning,
                intent_summary: intents.join(" → "),
                actions,
                call_bindings,
                safety_prompt,
                usage,
            }));
        }

        let final_text = extract_openai_message_text(&outputs);
        Ok(TurnOutcome::Completed {
            next_cursor,
            final_text,
            usage,
        })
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
        let snap_json = initial_frame
            .a11y_snapshot
            .as_ref()
            .and_then(|s| serde_json::to_string(s).ok())
            .unwrap_or_else(|| "{}".to_string());
        let mut user_content = vec![json!({
            "type": "input_text",
            "text": format!(
                "Goal: {goal}\n{}\n\nCurrent BrowserReadV1 snapshot:\n{snap_json}",
                initial_frame.telemetry_line()
            )
        })];
        if track == BrowserTrack::HybridSom {
            if let Some(ref b64) = initial_frame.screenshot_b64 {
                user_content.push(json!({
                    "type": "input_image",
                    "image_url": format!("data:image/png;base64,{b64}")
                }));
            }
        }

        let sys_instructions =
            compose_instructions(rich_browser_instructions(track), playbook_hint);
        let mut body = json!({
            "model": model,
            "prompt_cache_key": cache_key,
            "reasoning": openai_reasoning_cfg(speed),
            "instructions": sys_instructions,
            "tools": openai_rich_browser_tools(track == BrowserTrack::HybridSom, model),
            "input": [{ "role": "user", "content": user_content }],
        });
        if let Some(pid) = prev_turn_id {
            body["previous_response_id"] = json!(pid);
        }
        let (data, usage) = self.post_responses_streaming(&body, on_progress).await?;
        self.parse_rich_browser_response(&data, model, track, cache_key, usage)
    }

    #[allow(clippy::too_many_arguments)]
    async fn submit_rich_browser_observation(
        &self,
        last_batch: &PlannedActionBatch,
        action_notes: &[String],
        deferred_async_outputs: &[(String, String)],
        speed: ThinkingSpeed,
        steering_note: Option<&str>,
        next_frame: &ObservationFrame,
        on_progress: Option<StreamProgressFn>,
    ) -> Result<TurnOutcome, String> {
        let track = last_batch.next_cursor.track;
        let mut input_items = Vec::new();

        // 1. Official OpenAI `async: true` delivery order: deliver completed async task outputs on their
        //    original `call_id` FIRST, BEFORE `wait_for_background_tasks` or subsequent synchronous outputs!
        for (orig_cid, out_json) in deferred_async_outputs {
            input_items.push(json!({
                "type": "function_call_output",
                "call_id": orig_cid,
                "output": out_json,
            }));
        }

        // 2. Deliver outputs for synchronous `function_call`s from `last_batch` (skipping `is_async == true`
        //    calls whose `call_id` remains pending until the background sidecar finishes!).
        let sync_indices: Vec<usize> = last_batch
            .call_bindings
            .iter()
            .enumerate()
            .filter_map(|(i, b)| (!b.is_async).then_some(i))
            .collect();
        let last_sync_idx = sync_indices.last().copied();

        for idx in sync_indices {
            let binding = &last_batch.call_bindings[idx];
            let note = action_notes
                .get(idx)
                .cloned()
                .unwrap_or_else(|| "skipped: batch interrupted".to_string());
            let payload = if Some(idx) == last_sync_idx {
                json!({
                    "effect": note,
                    "user_guidance": steering_note,
                    "telemetry": next_frame.telemetry_line(),
                    "extracted_content": next_frame.extracted_content,
                    "snapshot": next_frame.a11y_snapshot,
                })
            } else {
                json!({ "effect": note })
            };
            input_items.push(json!({
                "type": "function_call_output",
                "call_id": binding.call_id,
                "output": payload.to_string(),
            }));
        }

        // If `last_batch` ONLY launched `async: true` background calls and had zero synchronous calls,
        // ensure we still provide current page snapshot/context so the model can proceed immediately!
        if last_sync_idx.is_none() && track != BrowserTrack::HybridSom {
            input_items.push(json!({
                "role": "user",
                "content": [{
                    "type": "input_text",
                    "text": format!(
                        "[Async Sidecar] Background task(s) launched and running in parallel. Continue independent foreground browsing/reading steps, or call wait_for_background_tasks when you need their results.\n{}",
                        next_frame.telemetry_line()
                    )
                }]
            }));
        }

        if track == BrowserTrack::HybridSom {
            let mut visual_blocks = Vec::new();
            if let Some(ref b64) = next_frame.screenshot_b64 {
                let mut label = format!(
                    "Updated viewport screenshot ({})",
                    next_frame.telemetry_line()
                );
                if let Some(g) = steering_note.map(str::trim).filter(|s| !s.is_empty()) {
                    label.push_str(&format!(
                        "\n[HIGH-PRIORITY NEW USER INSTRUCTION — adapt your plan immediately]: {g}"
                    ));
                }
                visual_blocks.push(json!({
                    "type": "input_text",
                    "text": label
                }));
                visual_blocks.push(json!({
                    "type": "input_image",
                    "image_url": format!("data:image/png;base64,{b64}")
                }));
            }
            if let Some(ref crop) = next_frame.region_crop_b64 {
                visual_blocks.push(json!({
                    "type": "input_image",
                    "image_url": format!("data:image/png;base64,{crop}")
                }));
            }
            if !visual_blocks.is_empty() {
                input_items.push(json!({
                    "role": "user",
                    "content": visual_blocks
                }));
            }
        } else if let Some(g) = steering_note.map(str::trim).filter(|s| !s.is_empty()) {
            input_items.push(json!({
                "role": "user",
                "content": [{
                    "type": "input_text",
                    "text": format!(
                        "[HIGH-PRIORITY NEW USER INSTRUCTION — adapt your plan immediately]: {g}"
                    )
                }]
            }));
        }

        let body = json!({
            "model": last_batch.next_cursor.model,
            "previous_response_id": last_batch.next_cursor.turn_id,
            "prompt_cache_key": last_batch.next_cursor.cache_key,
            "reasoning": openai_reasoning_cfg(speed),
            "tools": openai_rich_browser_tools(
                track == BrowserTrack::HybridSom,
                &last_batch.next_cursor.model,
            ),
            "input": input_items,
        });
        let (data, usage) = self.post_responses_streaming(&body, on_progress).await?;
        self.parse_rich_browser_response(
            &data,
            &last_batch.next_cursor.model,
            track,
            &last_batch.next_cursor.cache_key,
            usage,
        )
    }

    fn parse_rich_browser_response(
        &self,
        data: &Value,
        model: &str,
        track: BrowserTrack,
        cache_key: &str,
        usage: StepUsage,
    ) -> Result<TurnOutcome, String> {
        let turn_id = data["id"]
            .as_str()
            .ok_or_else(|| "OpenAI browser response missing id".to_string())?
            .to_string();
        let next_cursor = VendorCursor {
            engine: EngineId::OpenAi,
            model: model.to_string(),
            mode: ExecutionMode::Browser,
            track,
            turn_id,
            cache_key: cache_key.to_string(),
        };
        let outputs = data["output"].as_array().cloned().unwrap_or_default();
        let fn_calls: Vec<&Value> = outputs
            .iter()
            .filter(|o| o["type"].as_str() == Some("function_call"))
            .collect();
        if fn_calls.is_empty() {
            return Ok(TurnOutcome::Completed {
                next_cursor,
                final_text: extract_openai_message_text(&outputs),
                usage,
            });
        }

        let mut actions = Vec::new();
        let mut bindings = Vec::new();
        let mut intents = Vec::new();
        let mut tool_thoughts = Vec::new();
        for fc in fn_calls {
            let call_id = fc["call_id"].as_str().unwrap_or("call_a11y").to_string();
            let name = fc["name"].as_str().unwrap_or("read_page").to_string();
            let is_async = fc["async"].as_bool().unwrap_or(false);
            let args: Value = fc["arguments"]
                .as_str()
                .and_then(|s| serde_json::from_str(s).ok())
                .unwrap_or_else(|| json!({}));
            let act = map_rich_browser_tool_call(&name, &args);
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
                is_async,
                requires_confirmation: false,
            });
        }

        let reasoning = extract_openai_reasoning(&outputs, true).or_else(|| {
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
            safety_prompt: None,
            usage,
        }))
    }

    async fn post_responses_streaming(
        &self,
        base_body: &Value,
        on_progress: Option<StreamProgressFn>,
    ) -> Result<(Value, StepUsage), String> {
        let key = self.api_key()?;
        let t0 = Instant::now();
        let url = format!(
            "{}/responses",
            self.config.openai_base_url.trim_end_matches('/')
        );
        let mut body = base_body.clone();
        body["stream"] = json!(true);

        if let Some(ref cb) = on_progress {
            cb("已发起 OpenAI Responses 流式请求...".to_string());
        }

        let mut resp = self
            .client
            .post(&url)
            .bearer_auth(&key)
            .json(&body)
            .send()
            .await
            .map_err(|e| format!("OpenAI request failed: {e}"))?;

        if resp.status() == reqwest::StatusCode::BAD_REQUEST && body.get("reasoning").is_some() {
            let err_txt = resp.text().await.unwrap_or_default();
            if err_txt.contains("reasoning") || err_txt.contains("summary") {
                if let Some(obj) = body.as_object_mut() {
                    obj.remove("reasoning");
                }
                resp = self
                    .client
                    .post(&url)
                    .bearer_auth(&key)
                    .json(&body)
                    .send()
                    .await
                    .map_err(|e| format!("OpenAI fallback request failed: {e}"))?;
            } else {
                return Err(format!("OpenAI HTTP 400: {}", truncate(&err_txt, 480)));
            }
        }

        let status = resp.status();
        if !status.is_success() {
            let err_txt = resp.text().await.unwrap_or_default();
            return Err(format!("OpenAI HTTP {status}: {}", truncate(&err_txt, 480)));
        }

        // Network chunks may split a UTF-8 scalar or an SSE data line.
        let mut buf = Vec::<u8>::new();
        let mut completed_val: Option<Value> = None;
        let mut streamed_text = String::new();

        let json_response = resp
            .headers()
            .get("content-type")
            .and_then(|h| h.to_str().ok())
            .is_some_and(|s| s.starts_with("application/json"));
        if json_response {
            completed_val = Some(resp.json().await.map_err(|e| format!("OpenAI JSON: {e}"))?);
        } else {
            loop {
                let chunk = resp
                    .chunk()
                    .await
                    .map_err(|e| format!("OpenAI stream chunk error: {e}"))?;
                if let Some(bytes) = &chunk {
                    buf.extend_from_slice(bytes);
                } else {
                    buf.push(b'\n');
                }
                while let Some(newline_idx) = buf.iter().position(|c| *c == b'\n') {
                    let bytes = buf.drain(..=newline_idx).collect::<Vec<_>>();
                    let line = std::str::from_utf8(&bytes)
                        .map_err(|e| e.to_string())?
                        .trim();
                    if !line.starts_with("data:") {
                        continue;
                    }
                    let data_str = line.trim_start_matches("data:").trim();
                    if data_str.is_empty() || data_str == "[DONE]" {
                        continue;
                    }
                    let ev = serde_json::from_str::<Value>(data_str)
                        .map_err(|e| format!("无效的 OpenAI 事件：{e}"))?;
                    match ev["type"].as_str().unwrap_or("") {
                        "response.in_progress" => {
                            if let Some(ref cb) = on_progress {
                                cb("模型正在审视画面与环境态势...".to_string());
                            }
                        }
                        "response.output_item.added" => {
                            if let Some(ref cb) = on_progress {
                                let item_type = ev["item"]["type"].as_str().unwrap_or("");
                                let msg = match item_type {
                                    "reasoning" => "正在进行视觉布局与操作路径推理...",
                                    "computer_call" => "正在编排连贯像素键鼠动作序列...",
                                    "function_call" => {
                                        let fn_name = ev["item"]["name"].as_str().unwrap_or("tool");
                                        match fn_name {
                                            "fill_form" => "正在生成多字段一次性连贯填表指令...",
                                            "open_tab" | "switch_tab" => {
                                                "正在规划跨标签页浏览切换..."
                                            }
                                            _ => "正在生成精准网页语义操作指令...",
                                        }
                                    }
                                    "message" => "正在汇总撰写结构化结论...",
                                    _ => "正在规划下一步动作...",
                                };
                                cb(msg.to_string());
                            }
                        }
                        "response.reasoning_summary_text.delta" => {
                            if let Some(delta) = ev["delta"].as_str() {
                                streamed_text.push_str(delta);
                                if let Some(ref cb) = on_progress {
                                    let preview: String = streamed_text
                                        .chars()
                                        .rev()
                                        .take(54)
                                        .collect::<Vec<_>>()
                                        .into_iter()
                                        .rev()
                                        .collect();
                                    cb(format!("思考：{preview}"));
                                }
                            }
                        }
                        "response.output_text.delta" => {
                            if let Some(delta) = ev["delta"].as_str() {
                                streamed_text.push_str(delta);
                                if let Some(ref cb) = on_progress {
                                    let preview: String = streamed_text
                                        .chars()
                                        .rev()
                                        .take(54)
                                        .collect::<Vec<_>>()
                                        .into_iter()
                                        .rev()
                                        .collect();
                                    cb(format!("输出：{preview}"));
                                }
                            }
                        }
                        "response.completed" => {
                            completed_val = Some(ev["response"].clone());
                        }
                        "error"
                        | "response.failed"
                        | "response.incomplete"
                        | "response.cancelled" => {
                            let reason = ev["response"]["error"]["code"]
                                .as_str()
                                .or_else(|| ev["response"]["incomplete_details"]["reason"].as_str())
                                .or_else(|| ev["error"]["code"].as_str())
                                .or_else(|| ev["error"]["type"].as_str())
                                .or_else(|| ev["code"].as_str())
                                .unwrap_or("unknown");
                            let detail = ev["error"]["message"]
                                .as_str()
                                .or_else(|| ev["response"]["error"]["message"].as_str())
                                .or_else(|| ev["message"].as_str())
                                .unwrap_or("");
                            return Err(format!(
                                "OpenAI {}: {reason} {}",
                                ev["type"],
                                truncate(detail, 240)
                            ));
                        }
                        _ => {}
                    }
                }
                if chunk.is_none() || completed_val.is_some() {
                    break;
                }
            }
        }

        let val = completed_val
            .filter(|v| {
                v["status"].as_str().is_none_or(|s| s == "completed") && v["output"].is_array()
            })
            .ok_or("OpenAI 流缺少完整的 response.completed，未执行部分操作")?;
        let u = &val["usage"];
        let usage = StepUsage {
            input_tokens: u["input_tokens"].as_u64().unwrap_or(0),
            cached_tokens: u["input_tokens_details"]["cached_tokens"]
                .as_u64()
                .unwrap_or(0),
            output_tokens: u["output_tokens"].as_u64().unwrap_or(0),
            elapsed_ms: t0.elapsed().as_millis() as u64,
        };
        Ok((val, usage))
    }
}

fn map_openai_pixel_action(act: &Value, w: f64, h: f64) -> CanonicalAction {
    let kind = act["type"].as_str().unwrap_or("screenshot");
    let pt = |x_key: &str, y_key: &str| {
        let x = act[x_key].as_f64().unwrap_or(0.0);
        let y = act[y_key].as_f64().unwrap_or(0.0);
        ViewportPoint::clamped(x / w, y / h)
    };
    let extract_mods = || -> Vec<String> {
        act["keys"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(|s| s.to_ascii_uppercase())
                    .collect()
            })
            .unwrap_or_default()
    };
    match kind {
        "click" => {
            let btn = match act["button"].as_str().unwrap_or("left") {
                "right" => MouseButton::Right,
                "wheel" | "middle" => MouseButton::Middle,
                "back" => MouseButton::Back,
                "forward" => MouseButton::Forward,
                _ => MouseButton::Left,
            };
            CanonicalAction::Click {
                point: pt("x", "y"),
                button: btn,
                double: false,
                modifiers: extract_mods(),
            }
        }
        "double_click" => CanonicalAction::Click {
            point: pt("x", "y"),
            button: MouseButton::Left,
            double: true,
            modifiers: extract_mods(),
        },
        "move" => CanonicalAction::Move {
            point: pt("x", "y"),
        },
        "drag" => {
            let path = act["path"].as_array();
            let (from, to) = if let Some(pts) = path {
                let first = pts
                    .first()
                    .cloned()
                    .unwrap_or_else(|| json!({"x": 0, "y": 0}));
                let last = pts.last().cloned().unwrap_or_else(|| first.clone());
                (
                    ViewportPoint::clamped(
                        first["x"].as_f64().unwrap_or(0.0) / w,
                        first["y"].as_f64().unwrap_or(0.0) / h,
                    ),
                    ViewportPoint::clamped(
                        last["x"].as_f64().unwrap_or(0.0) / w,
                        last["y"].as_f64().unwrap_or(0.0) / h,
                    ),
                )
            } else {
                (pt("x", "y"), pt("x", "y"))
            };
            CanonicalAction::Drag { from, to }
        }
        "scroll" => CanonicalAction::Scroll {
            point: pt("x", "y"),
            delta_x: act["scroll_x"].as_i64().unwrap_or(0) as i32,
            delta_y: act["scroll_y"].as_i64().unwrap_or(420) as i32,
        },
        "type" => CanonicalAction::TypeText {
            text: act["text"].as_str().unwrap_or("").to_string(),
            point: None,
            clear_first: false,
            press_enter: false,
        },
        "keypress" => {
            let keys = act["keys"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(ToOwned::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            CanonicalAction::PressKeys { keys }
        }
        "wait" => CanonicalAction::Wait { ms: 1000 },
        _ => CanonicalAction::Screenshot,
    }
}

pub fn map_rich_browser_tool_call(name: &str, args: &Value) -> CanonicalAction {
    match name {
        "click_element" => CanonicalAction::A11yClick {
            target_ref: args["ref"].as_str().unwrap_or("").to_string(),
        },
        "type_element" => CanonicalAction::A11yType {
            target_ref: args["ref"].as_str().unwrap_or("").to_string(),
            text: args["text"].as_str().unwrap_or("").to_string(),
            press_enter: args["press_enter"].as_bool().unwrap_or(false),
        },
        "fill_form" => {
            let fields = args["fields"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(|item| {
                            let r = item["ref"].as_str()?.trim();
                            let t = item["text"].as_str()?;
                            if r.is_empty() {
                                None
                            } else {
                                Some(FormFieldEntry {
                                    target_ref: r.to_string(),
                                    text: t.to_string(),
                                })
                            }
                        })
                        .collect()
                })
                .unwrap_or_default();
            let submit_ref = args["submit_ref"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            CanonicalAction::FillForm { fields, submit_ref }
        }
        "click_coordinates" => {
            let u = args["x_permille"].as_f64().unwrap_or(500.0) / 1000.0;
            let v = args["y_permille"].as_f64().unwrap_or(500.0) / 1000.0;
            let double = args["double_click"].as_bool().unwrap_or(false);
            let modifiers = args["modifier"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("none"))
                .map(|m| vec![m.to_ascii_uppercase()])
                .unwrap_or_default();
            CanonicalAction::Click {
                point: ViewportPoint::clamped(u, v),
                button: MouseButton::Left,
                double,
                modifiers,
            }
        }
        "press_hotkey" => {
            let keys = if let Some(s) = args["combo"].as_str() {
                s.split('+')
                    .map(|k| k.trim().to_string())
                    .filter(|k| !k.is_empty())
                    .collect()
            } else {
                vec!["ENTER".to_string()]
            };
            CanonicalAction::PressKeys { keys }
        }
        "navigate_url" => CanonicalAction::Navigate {
            url: args["url"]
                .as_str()
                .unwrap_or("https://www.bing.com")
                .to_string(),
        },
        "open_tab" => CanonicalAction::OpenTab {
            url: args["url"]
                .as_str()
                .unwrap_or("https://www.bing.com")
                .to_string(),
        },
        "switch_tab" => CanonicalAction::SwitchTab {
            tab_id: args["tab_id"].as_u64().unwrap_or(1) as u32,
        },
        "close_tab" => {
            let tid = args["tab_id"]
                .as_u64()
                .filter(|&id| id > 0)
                .map(|id| id as u32);
            CanonicalAction::CloseTab { tab_id: tid }
        }
        "scroll_page" => {
            let dir = args["direction"].as_str().unwrap_or("down");
            let mag = args["pixels"].as_i64().unwrap_or(520).abs() as i32;
            let dy = if dir.eq_ignore_ascii_case("up") {
                -mag
            } else {
                mag
            };
            CanonicalAction::Scroll {
                point: ViewportPoint::clamped(0.5, 0.5),
                delta_x: 0,
                delta_y: dy,
            }
        }
        "extract_page_markdown" => CanonicalAction::ExtractPageContent {
            selector: args["selector"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned),
        },
        "read_tab_content" => {
            let tid = args["tab_id"].as_u64().unwrap_or(0);
            let sel = args["selector"].as_str().unwrap_or("").trim();
            let spec = if sel.is_empty() {
                format!("@tab:{tid}")
            } else {
                format!("@tab:{tid}|{sel}")
            };
            CanonicalAction::ExtractPageContent {
                selector: Some(spec),
            }
        }
        "inspect_region" => CanonicalAction::InspectRegion {
            top_left: ViewportPoint::clamped(
                args["x1_permille"].as_f64().unwrap_or(0.0) / 1000.0,
                args["y1_permille"].as_f64().unwrap_or(0.0) / 1000.0,
            ),
            bottom_right: ViewportPoint::clamped(
                args["x2_permille"].as_f64().unwrap_or(1000.0) / 1000.0,
                args["y2_permille"].as_f64().unwrap_or(1000.0) / 1000.0,
            ),
        },
        "background_web_research" => {
            let query = args["query"].as_str().unwrap_or("").trim().to_string();
            let task_handle = args["task_handle"]
                .as_str()
                .unwrap_or("bg_web_1")
                .trim()
                .to_string();
            let allowed_domains = args["allowed_domains"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect()
                })
                .unwrap_or_default();
            let intent = args["intent"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("后台联网核查外部权威信息")
                .trim()
                .to_string();
            CanonicalAction::BackgroundWebResearch {
                query,
                task_handle,
                allowed_domains,
                intent,
            }
        }
        "wait_for_background_tasks" => {
            let task_handles = args["task_handles"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect()
                })
                .unwrap_or_default();
            let intent = args["intent"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("等待并汇入后台查证结论")
                .trim()
                .to_string();
            CanonicalAction::WaitForBackgroundTasks {
                task_handles,
                intent,
            }
        }
        "inspect_media_clip" => CanonicalAction::InspectMediaClip {
            source: args["source"]
                .as_str()
                .unwrap_or("video#0")
                .trim()
                .to_string(),
            question: args["question"]
                .as_str()
                .unwrap_or("Summarize the key spoken and visual events with timestamps.")
                .trim()
                .to_string(),
            intent: args["intent"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("使用 GPT-6.3 Astra 渐进检视音视频片段")
                .trim()
                .to_string(),
        },
        _ => CanonicalAction::A11yReadPage,
    }
}

fn openai_pixel_tools(mode: ExecutionMode, model: &str) -> Value {
    let mut tools = vec![json!({ "type": "computer" })];
    if mode == ExecutionMode::Desktop {
        let thought_desc =
            "Concise 1-sentence observation & reasoning explaining why you chose this step.";
        tools.push(json!({
            "type": "function",
            "name": "inspect_region",
            "description": "Crop and read a 1:1 native physical-DPI zoom slice of a dense desktop UI area, small IDE/table text, or toolbar icons (0..1000 normalized screen coordinates).",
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
                "required": ["x1_permille", "y1_permille", "x2_permille", "y2_permille", "thought", "intent"],
                "additionalProperties": false
            },
            "strict": true
        }));
        let supports_native_async = model.contains("astra")
            || model.contains("sol")
            || model.contains("terra")
            || model.contains("luna");
        let mut bg_tool = json!({
            "type": "function",
            "name": "background_web_research",
            "description": "Launch a non-blocking background web research query while continuing desktop actions in parallel.",
            "parameters": {
                "type": "object",
                "properties": {
                    "query": { "type": "string" },
                    "task_handle": { "type": "string" },
                    "allowed_domains": { "type": "array", "items": { "type": "string" } },
                    "thought": { "type": "string", "description": thought_desc },
                    "intent": { "type": "string" }
                },
                "required": ["query", "task_handle", "allowed_domains", "thought", "intent"],
                "additionalProperties": false
            },
            "strict": true
        });
        if supports_native_async {
            bg_tool["async"] = json!(true);
        }
        tools.push(bg_tool);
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
                "required": ["task_handles", "thought", "intent"],
                "additionalProperties": false
            },
            "strict": true
        }));
    }
    Value::Array(tools)
}

fn openai_rich_browser_tools(include_visual_tools: bool, model: &str) -> Value {
    let thought_desc =
        "Concise 1-sentence observation & reasoning explaining why you chose this step.";
    let mut tools = vec![
        json!({
            "type": "function",
            "name": "click_element",
            "description": "Click an interactive element by its exact BrowserReadV1 ref (e.g. 'e3').",
            "parameters": {
                "type": "object",
                "properties": {
                    "ref": { "type": "string" },
                    "thought": { "type": "string", "description": thought_desc },
                    "intent": { "type": "string" }
                },
                "required": ["ref", "thought", "intent"],
                "additionalProperties": false
            },
            "strict": true
        }),
        json!({
            "type": "function",
            "name": "type_element",
            "description": "Focus, clear, and type text into an input/textarea/editor by its BrowserReadV1 ref.",
            "parameters": {
                "type": "object",
                "properties": {
                    "ref": { "type": "string" },
                    "text": { "type": "string" },
                    "press_enter": { "type": "boolean" },
                    "thought": { "type": "string", "description": thought_desc },
                    "intent": { "type": "string" }
                },
                "required": ["ref", "text", "press_enter", "thought", "intent"],
                "additionalProperties": false
            },
            "strict": true
        }),
        json!({
            "type": "function",
            "name": "fill_form",
            "description": "Coherently fill multiple form fields in a single turn and optionally click a submit button ref (pass empty string if no submit yet).",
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
                            "required": ["ref", "text"],
                            "additionalProperties": false
                        }
                    },
                    "submit_ref": { "type": "string" },
                    "thought": { "type": "string", "description": thought_desc },
                    "intent": { "type": "string" }
                },
                "required": ["fields", "submit_ref", "thought", "intent"],
                "additionalProperties": false
            },
            "strict": true
        }),
        json!({
            "type": "function",
            "name": "press_hotkey",
            "description": "Send keyboard shortcut or key combo such as 'Ctrl+A', 'Ctrl+Enter', 'Escape', 'Tab', 'Shift+Tab', 'Enter'.",
            "parameters": {
                "type": "object",
                "properties": {
                    "combo": { "type": "string" },
                    "thought": { "type": "string", "description": thought_desc },
                    "intent": { "type": "string" }
                },
                "required": ["combo", "thought", "intent"],
                "additionalProperties": false
            },
            "strict": true
        }),
        json!({
            "type": "function",
            "name": "scroll_page",
            "description": "Scroll the current webpage up or down by pixel amount.",
            "parameters": {
                "type": "object",
                "properties": {
                    "direction": { "type": "string", "enum": ["down", "up"] },
                    "pixels": { "type": "integer" },
                    "thought": { "type": "string", "description": thought_desc },
                    "intent": { "type": "string" }
                },
                "required": ["direction", "pixels", "thought", "intent"],
                "additionalProperties": false
            },
            "strict": true
        }),
        json!({
            "type": "function",
            "name": "navigate_url",
            "description": "Navigate the active browser tab to a URL or search query.",
            "parameters": {
                "type": "object",
                "properties": {
                    "url": { "type": "string" },
                    "thought": { "type": "string", "description": thought_desc },
                    "intent": { "type": "string" }
                },
                "required": ["url", "thought", "intent"],
                "additionalProperties": false
            },
            "strict": true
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
                "required": ["url", "thought", "intent"],
                "additionalProperties": false
            },
            "strict": true
        }),
        json!({
            "type": "function",
            "name": "switch_tab",
            "description": "Switch to an existing open browser tab by its numeric ID shown in [Telemetry] tabs=[#1* ... | #2 ...].",
            "parameters": {
                "type": "object",
                "properties": {
                    "tab_id": { "type": "integer" },
                    "thought": { "type": "string", "description": thought_desc },
                    "intent": { "type": "string" }
                },
                "required": ["tab_id", "thought", "intent"],
                "additionalProperties": false
            },
            "strict": true
        }),
        json!({
            "type": "function",
            "name": "close_tab",
            "description": "Close a browser tab by numeric ID (pass 0 to close the active tab).",
            "parameters": {
                "type": "object",
                "properties": {
                    "tab_id": { "type": "integer" },
                    "thought": { "type": "string", "description": thought_desc },
                    "intent": { "type": "string" }
                },
                "required": ["tab_id", "thought", "intent"],
                "additionalProperties": false
            },
            "strict": true
        }),
        json!({
            "type": "function",
            "name": "extract_page_markdown",
            "description": "Extract full readable page text and tables in one shot (pass empty string for whole page, or CSS selector).",
            "parameters": {
                "type": "object",
                "properties": {
                    "selector": { "type": "string" },
                    "thought": { "type": "string", "description": thought_desc },
                    "intent": { "type": "string" }
                },
                "required": ["selector", "thought", "intent"],
                "additionalProperties": false
            },
            "strict": true
        }),
        json!({
            "type": "function",
            "name": "read_tab_content",
            "description": "Silently extract readable Markdown & tables from another open browser tab by numeric tab_id (shown in [Telemetry] tabs=[#1* ... | #2 ...]) WITHOUT switching away from the active tab (`0` flicker).",
            "parameters": {
                "type": "object",
                "properties": {
                    "tab_id": { "type": "integer" },
                    "selector": { "type": "string" },
                    "thought": { "type": "string", "description": thought_desc },
                    "intent": { "type": "string" }
                },
                "required": ["tab_id", "selector", "thought", "intent"],
                "additionalProperties": false
            },
            "strict": true
        }),
    ];

    if include_visual_tools {
        tools.push(json!({
            "type": "function",
            "name": "click_coordinates",
            "description": "Visual fallback click using 0..1000 normalized viewport coordinates for canvas, map, or unlabeled icon widgets.",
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
                "required": ["x_permille", "y_permille", "double_click", "modifier", "thought", "intent"],
                "additionalProperties": false
            },
            "strict": true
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
                "required": ["x1_permille", "y1_permille", "x2_permille", "y2_permille", "thought", "intent"],
                "additionalProperties": false
            },
            "strict": true
        }));
    }

    // Non-blocking background web research (`async: true` on GPT-6 Astra+ / supported Responses models)
    let supports_native_async = model.contains("astra")
        || model.contains("sol")
        || model.contains("terra")
        || model.contains("luna");
    let mut bg_tool = json!({
        "type": "function",
        "name": "background_web_research",
        "description": "Launch a non-blocking background web research query (runs concurrently while you keep browsing/filling forms). Assign a unique task_handle within this session and pass bare domains in allowed_domains (or empty array [] for open web).",
        "parameters": {
            "type": "object",
            "properties": {
                "query": { "type": "string" },
                "task_handle": { "type": "string" },
                "allowed_domains": { "type": "array", "items": { "type": "string" } },
                "thought": { "type": "string", "description": thought_desc },
                "intent": { "type": "string", "description": "Short Chinese badge explaining what is being verified in background." }
            },
            "required": ["query", "task_handle", "allowed_domains", "thought", "intent"],
            "additionalProperties": false
        },
        "strict": true
    });
    if supports_native_async {
        bg_tool["async"] = json!(true);
    }
    tools.push(bg_tool);

    tools.push(json!({
        "type": "function",
        "name": "wait_for_background_tasks",
        "description": "Wait for selected background task_handles from earlier background_web_research calls when your next step depends on their findings.",
        "parameters": {
            "type": "object",
            "properties": {
                "task_handles": { "type": "array", "items": { "type": "string" } },
                "thought": { "type": "string", "description": thought_desc },
                "intent": { "type": "string" }
            },
            "required": ["task_handles", "thought", "intent"],
            "additionalProperties": false
        },
        "strict": true
    }));

    tools.push(json!({
        "type": "function",
        "name": "inspect_media_clip",
        "description": "Inspect a webpage <video> / <audio> element (e.g. 'video#0', 'audio#0' shown in [Telemetry] media=[...]) or local media file path using GPT-6.3 Astra progressive video_read / native input_audio.",
        "parameters": {
            "type": "object",
            "properties": {
                "source": { "type": "string", "description": "'video#0', 'audio#0', direct media URL, or local file path." },
                "question": { "type": "string" },
                "thought": { "type": "string", "description": thought_desc },
                "intent": { "type": "string" }
            },
            "required": ["source", "question", "thought", "intent"],
            "additionalProperties": false
        },
        "strict": true
    }));

    Value::Array(tools)
}

fn compose_instructions(base: &str, playbook_hint: Option<&str>) -> String {
    match playbook_hint.map(str::trim).filter(|s| !s.is_empty()) {
        Some(pb) => {
            format!("{base}\n\n[Site/App Playbook Memory — proven shortcuts & pitfalls]:\n{pb}")
        }
        None => base.to_string(),
    }
}

fn pixel_instructions(mode: ExecutionMode) -> &'static str {
    match mode {
        ExecutionMode::Browser => {
            "You control a multi-tab built-in browser. Use the accompanying [Telemetry] line (open tabs, URL, scroll ruler, focused element) \
             together with the screenshot to execute coherent multi-action batches when safe. When the prompt supplies [已核实参考事实], treat those facts as authoritative ground truth and apply them directly without opening extra pages or scrolling around to visually re-verify them. \
             Complete the requested stage cleanly, format your final answer in clear Markdown, and never attempt to bypass or solve login/CAPTCHA/human-verification gates (stop and request human takeover if one appears)."
        }
        ExecutionMode::Desktop => {
            "You control the user's Windows desktop. Use the [Telemetry] activeWindow indicator to verify focus before typing. \
             When the prompt supplies [已核实参考事实], treat those facts as authoritative ground truth and apply them directly rather than switching windows to visually re-verify them. \
             Batch coherent click+type actions cleanly, complete the requested stage without overreaching into unrequested steps, format your final answer in clean Markdown, avoid destructive system changes without explicit instruction, \
             and never attempt to bypass login or verification challenges."
        }
    }
}

fn rich_browser_instructions(track: BrowserTrack) -> &'static str {
    match track {
        BrowserTrack::HybridSom => {
            "You control a multi-tab built-in browser with Fused Visual Set-of-Marks + BrowserReadV1 [ref] tools. \
             Prefer `fill_form` when filling 2+ inputs, `extract_page_markdown` when reading long articles/tables, \
             `open_tab`/`switch_tab` when comparing multiple pages, `click_element`/`type_element` for tagged `[eN]` elements, \
             and `click_coordinates` only for untagged canvas/icons. When [已核实参考事实] are provided in the goal, trust and apply them directly without redundant visual re-verification. \
             Complete the requested stage cleanly and format your final response in clean Markdown. Never attempt to solve CAPTCHA / anti-bot challenges."
        }
        _ => {
            "You control a multi-tab embedded browser via BrowserReadV1 [ref] tools. Prefer `fill_form` for multi-field forms, \
             `open_tab`/`switch_tab` for multi-page tasks, and `extract_page_markdown` for reading long text/tables. \
             When [已核实参考事实] are provided in the goal, trust and apply them directly without redundant visual re-verification. \
             Format your final response in clean Markdown. Never guess ref IDs and never bypass CAPTCHA challenges."
        }
    }
}

fn extract_openai_reasoning(outputs: &[Value], include_companion_msg: bool) -> Option<String> {
    let mut chunks = Vec::new();
    for item in outputs {
        if item["type"].as_str() == Some("reasoning") {
            if let Some(arr) = item["summary"].as_array() {
                for s in arr {
                    if let Some(t) = s["text"].as_str().map(str::trim).filter(|t| !t.is_empty()) {
                        chunks.push(t.to_string());
                    }
                }
            }
        }
    }
    if include_companion_msg && chunks.is_empty() {
        let msg = extract_openai_message_text(outputs);
        if !msg.trim().is_empty() {
            chunks.push(msg);
        }
    }
    if chunks.is_empty() {
        None
    } else {
        Some(chunks.join("\n"))
    }
}

fn extract_openai_message_text(outputs: &[Value]) -> String {
    let mut parts = Vec::new();
    for item in outputs {
        if item["type"].as_str() == Some("message") {
            if let Some(contents) = item["content"].as_array() {
                for c in contents {
                    if let Some(t) = c["text"].as_str() {
                        if !t.trim().is_empty() {
                            parts.push(t.trim().to_string());
                        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multi_tab_and_reasoning_extraction_contracts_work() {
        let open = map_rich_browser_tool_call(
            "open_tab",
            &json!({"url": "https://www.bing.com", "thought": "Open search in new tab", "intent": "新建标签页打开 Bing"}),
        );
        assert!(
            matches!(open, CanonicalAction::OpenTab { ref url } if url == "https://www.bing.com")
        );
        assert!(open.human_badge().contains("新标签打开"));

        let sw =
            map_rich_browser_tool_call("switch_tab", &json!({"tab_id": 2, "intent": "切到标签 2"}));
        assert!(matches!(sw, CanonicalAction::SwitchTab { tab_id: 2 }));

        let outputs = vec![json!({
            "type": "reasoning",
            "summary": [{"type": "summary_text", "text": "Observed search box at e1 and submit at e3."}]
        })];
        let r = extract_openai_reasoning(&outputs, false);
        assert_eq!(
            r.as_deref(),
            Some("Observed search box at e1 and submit at e3.")
        );
    }

    #[test]
    fn desktop_pixel_tools_and_cross_tab_reader_contracts_are_protocol_compliant() {
        let browser_px_val = openai_pixel_tools(ExecutionMode::Browser, "gpt-6.3-astra");
        let browser_px = browser_px_val.as_array().expect("browser pixel tools");
        assert_eq!(browser_px.len(), 1);
        assert_eq!(browser_px[0]["type"], "computer");

        let desktop_px_val = openai_pixel_tools(ExecutionMode::Desktop, "gpt-6.3-astra");
        let desktop_px = desktop_px_val.as_array().expect("desktop pixel tools");
        assert_eq!(desktop_px.len(), 4);
        assert_eq!(desktop_px[0]["type"], "computer");
        assert_eq!(desktop_px[1]["name"], "inspect_region");
        assert_eq!(desktop_px[2]["name"], "background_web_research");
        assert_eq!(desktop_px[2]["async"], Value::Bool(true));
        assert_eq!(desktop_px[3]["name"], "wait_for_background_tasks");

        let bg_tab_read = map_rich_browser_tool_call(
            "read_tab_content",
            &json!({"tab_id": 3, "selector": "main", "intent": "静默读取标签页 3 正文"}),
        );
        assert!(matches!(
            bg_tab_read,
            CanonicalAction::ExtractPageContent {
                selector: Some(ref sel)
            } if sel == "@tab:3|main"
        ));
    }
}
