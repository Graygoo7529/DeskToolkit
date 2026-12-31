pub mod gemini;
pub mod openai;
pub mod registry;
pub mod types;

use crate::config::AppConfig;
use gemini::GeminiDriver;
use openai::OpenAiDriver;
use serde_json::Value;
use types::{
    BrowserTrack, EngineId, ExecutionMode, ObservationFrame, PlannedActionBatch, StreamProgressFn,
    ThinkingSpeed, TranscriptLedger, TurnOutcome, VendorCursor,
};

pub struct DualEngineCoordinator {
    openai: OpenAiDriver,
    gemini: GeminiDriver,
}

impl DualEngineCoordinator {
    pub fn new(config: AppConfig, client: reqwest::Client) -> Self {
        Self {
            openai: OpenAiDriver::new(config.clone(), client.clone()),
            gemini: GeminiDriver::new(config, client),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn start_or_followup_goal(
        &self,
        engine: EngineId,
        model: &str,
        mode: ExecutionMode,
        track: BrowserTrack,
        speed: ThinkingSpeed,
        cache_key: &str,
        user_goal: &str,
        playbook_hint: Option<&str>,
        existing_cursor: Option<&VendorCursor>,
        ledger: &TranscriptLedger,
        initial_frame: &ObservationFrame,
        on_progress: Option<StreamProgressFn>,
    ) -> Result<TurnOutcome, String> {
        let reusable_cursor = existing_cursor.filter(|c| {
            c.engine == engine && c.model == model && c.mode == mode && c.track == track
        });

        let composed_goal = if reusable_cursor.is_none() {
            if let Some(handoff) = ledger.to_handoff_context() {
                format!("{handoff}\n\nCurrent user instruction: {user_goal}")
            } else {
                user_goal.to_string()
            }
        } else {
            user_goal.to_string()
        };

        match engine {
            EngineId::OpenAi => {
                self.openai
                    .begin_goal(
                        model,
                        mode,
                        track,
                        speed,
                        cache_key,
                        &composed_goal,
                        playbook_hint,
                        reusable_cursor.map(|c| c.turn_id.as_str()),
                        initial_frame,
                        on_progress,
                    )
                    .await
            }
            EngineId::Gemini => {
                self.gemini
                    .begin_goal(
                        model,
                        mode,
                        track,
                        speed,
                        cache_key,
                        &composed_goal,
                        playbook_hint,
                        reusable_cursor.map(|c| c.turn_id.as_str()),
                        initial_frame,
                        on_progress,
                    )
                    .await
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn continue_after_execution(
        &self,
        last_batch: &PlannedActionBatch,
        action_notes: &[String],
        deferred_openai_outputs: &[(String, String)],
        opportunistic_gemini_results: &[Value],
        safety_acknowledged: bool,
        speed: ThinkingSpeed,
        steering_note: Option<&str>,
        next_frame: &ObservationFrame,
        on_progress: Option<StreamProgressFn>,
    ) -> Result<TurnOutcome, String> {
        if last_batch.safety_prompt.is_some() && !safety_acknowledged {
            return Err("未批准的操作已撤回，不能沿原安全检查继续".into());
        }
        match last_batch.next_cursor.engine {
            EngineId::OpenAi => {
                self.openai
                    .submit_observation(
                        last_batch,
                        action_notes,
                        deferred_openai_outputs,
                        safety_acknowledged,
                        speed,
                        steering_note,
                        next_frame,
                        on_progress,
                    )
                    .await
            }
            EngineId::Gemini => {
                self.gemini
                    .submit_observation(
                        last_batch,
                        action_notes,
                        opportunistic_gemini_results,
                        safety_acknowledged,
                        speed,
                        steering_note,
                        next_frame,
                        on_progress,
                    )
                    .await
            }
        }
    }
}

#[cfg(test)]
mod live_tests {
    use super::*;
    use crate::providers::types::{BrowserElementRef, BrowserReadV1, CanonicalAction, LedgerEntry};
    use base64::Engine;
    use image::{ImageBuffer, Rgba};
    use std::io::Cursor;
    use std::sync::{Arc, Mutex};

    fn sample_som_frame() -> ObservationFrame {
        let img: ImageBuffer<Rgba<u8>, Vec<u8>> =
            ImageBuffer::from_pixel(640, 360, Rgba([248, 250, 252, 255]));
        let mut buf = Cursor::new(Vec::new());
        img.write_to(&mut buf, image::ImageFormat::Png).unwrap();
        let b64 = base64::engine::general_purpose::STANDARD.encode(buf.into_inner());

        ObservationFrame {
            target: None,
            screenshot_b64: Some(b64),
            image_width: 640,
            image_height: 360,
            current_url: Some("https://console.example.test/register".to_string()),
            window_title: Some("Register Workspace".to_string()),
            tabs_summary: Some("#1* Register Workspace".to_string()),
            scroll_summary: Some("0..360px / 360px (0%..100% visible)".to_string()),
            focused_element: None,
            foreground_window: None,
            a11y_snapshot: Some(BrowserReadV1 {
                version: 1,
                url: "https://console.example.test/register".to_string(),
                title: "Register Workspace".to_string(),
                gate_detected: None,
                scroll_ruler: "0..360px / 360px (0%..100% visible)".to_string(),
                focused_element: None,
                headings_outline: vec!["H1: Register Workspace".to_string()],
                has_canvas: false,
                media_summary: None,
                text: "Fill Project Name and Owner Email, then click Create.".to_string(),
                elements: vec![
                    BrowserElementRef {
                        ref_id: "e1".to_string(),
                        role: "textbox".to_string(),
                        label: "Project Name".to_string(),
                        value: None,
                        center: Some([0.4, 0.35]),
                        bbox: Some([0.25, 0.31, 0.30, 0.08]),
                    },
                    BrowserElementRef {
                        ref_id: "e2".to_string(),
                        role: "textbox".to_string(),
                        label: "Owner Email".to_string(),
                        value: None,
                        center: Some([0.4, 0.52]),
                        bbox: Some([0.25, 0.48, 0.30, 0.08]),
                    },
                    BrowserElementRef {
                        ref_id: "e3".to_string(),
                        role: "button".to_string(),
                        label: "Create".to_string(),
                        value: None,
                        center: Some([0.4, 0.70]),
                        bbox: Some([0.32, 0.66, 0.16, 0.08]),
                    },
                ],
            }),
            region_crop_b64: None,
            extracted_content: None,
            gate_detected: None,
        }
    }

    #[tokio::test]
    #[ignore]
    async fn live_dual_engine_sse_fill_form_and_hot_handoff() {
        let cfg = AppConfig::load_explicit();
        let client = cfg.build_http_client().expect("http client");
        let coord = DualEngineCoordinator::new(cfg, client);
        let frame = sample_som_frame();

        let stream_events: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let events_clone = Arc::clone(&stream_events);
        let cb: StreamProgressFn = Arc::new(move |msg| {
            events_clone.lock().unwrap().push(msg);
        });

        // 1. OpenAI SSE + HybridSom batch fill_form
        let mut ledger = TranscriptLedger {
            original_goal: Some(
                "Fill Project Name='deskpilot-demo', Owner Email='dev@example.test', and submit."
                    .into(),
            ),
            entries: Vec::new(),
        };
        let oai_out = coord
            .start_or_followup_goal(
                EngineId::OpenAi,
                "gpt-6-luna",
                ExecutionMode::Browser,
                BrowserTrack::HybridSom,
                ThinkingSpeed::Fast,
                "cua-rust-live-test",
                "Use fill_form to set Project Name to 'deskpilot-demo' and Owner Email to 'dev@example.test' (do not click Create yet).",
                None,
                None,
                &ledger,
                &frame,
                Some(cb),
            )
            .await
            .expect("OpenAI SSE HybridSom call should succeed");

        assert!(
            !stream_events.lock().unwrap().is_empty(),
            "Expected live SSE progress callbacks from OpenAI"
        );
        let oai_cursor = match oai_out {
            TurnOutcome::Execute(batch) => {
                assert!(
                    batch.actions.iter().any(|a| matches!(
                        a,
                        CanonicalAction::FillForm { .. } | CanonicalAction::A11yType { .. }
                    )),
                    "Expected FillForm or A11yType action, got {:?}",
                    batch.actions
                );
                ledger.record(LedgerEntry {
                    step: 1,
                    engine: EngineId::OpenAi,
                    model: "gpt-6-luna".into(),
                    intent: batch.intent_summary,
                    host_outcome: "batch_fill_form(e1, e2)".into(),
                    url: frame.current_url.clone(),
                });
                batch.next_cursor
            }
            other => panic!("Expected Execute batch from OpenAI, got {other:?}"),
        };

        // 2. Mid-session hot-switch to Gemini 4 Hydrogen (Fast reflex gear) using folded ledger
        let gem_out = coord
            .start_or_followup_goal(
                EngineId::Gemini,
                "gemini-4-hydrogen",
                ExecutionMode::Browser,
                BrowserTrack::HybridSom,
                ThinkingSpeed::Fast,
                "cua-rust-live-test",
                " fields e1 and e2 are now filled; click the Create button [e3].",
                None,
                Some(&oai_cursor),
                &ledger,
                &frame,
                None,
            )
            .await
            .expect("Gemini HybridSom hot-handoff call should succeed");

        match gem_out {
            TurnOutcome::Execute(batch) => {
                assert!(
                    batch
                        .actions
                        .iter()
                        .any(|a| matches!(a, CanonicalAction::A11yClick { ref target_ref } if target_ref == "e3")),
                    "Expected Gemini to click [e3] after hot-handoff, got {:?}",
                    batch.actions
                );
            }
            other => panic!("Expected Execute batch from Gemini, got {other:?}"),
        }
    }

    #[tokio::test]
    #[ignore]
    async fn live_phase4_multiturn_computer_safety_and_sidecar() {
        use crate::async_sidecar::AsyncSidecarManager;
        use crate::config::SafetyGuardLevel;
        use crate::providers::types::{MouseButton, ViewportPoint};
        use crate::safety_judge::{PreActionSafetyJudge, SafetyVerdict};

        let cfg = AppConfig::load_explicit();
        let client = cfg.build_http_client().expect("http client");
        let coord = DualEngineCoordinator::new(cfg.clone(), client.clone());
        let mut frame = sample_som_frame();
        frame.foreground_window = Some("Notepad - test.txt".to_string());

        let ledger = TranscriptLedger::default();

        // 1. Verify OpenAI Desktop `computer` Turn 1 -> Turn 2 multi-turn continuity (zero HTTP 400!)
        let turn1 = coord
            .start_or_followup_goal(
                EngineId::OpenAi,
                "gpt-6-luna",
                ExecutionMode::Desktop,
                BrowserTrack::VisionPixel,
                ThinkingSpeed::Fast,
                "cua-phase4-multiturn-test",
                "Do not click anything. Just tell me in one short sentence what color the screen background is.",
                None,
                None,
                &ledger,
                &frame,
                None,
            )
            .await
            .expect("Desktop Turn 1 should succeed");

        let turn1_cursor = match turn1 {
            TurnOutcome::Completed { next_cursor, .. } => next_cursor,
            TurnOutcome::Execute(batch) => {
                let notes =
                    vec!["captured_desktop_frame".to_string(); batch.call_bindings.len().max(1)];
                match coord
                    .continue_after_execution(
                        &batch,
                        &notes,
                        &[],
                        &[],
                        false,
                        ThinkingSpeed::Fast,
                        Some("Stop now and reply with one short sentence."),
                        &frame,
                        None,
                    )
                    .await
                    .expect("Desktop Turn 1 continuation should succeed")
                {
                    TurnOutcome::Completed { next_cursor, .. } => next_cursor,
                    TurnOutcome::Execute(b2) => panic!(
                        "Expected Turn 1 to complete so we can test Turn 2 previous_response_id, got {:?}",
                        b2.actions
                    ),
                }
            }
        };

        let turn2 = coord
            .start_or_followup_goal(
                EngineId::OpenAi,
                "gpt-6-luna",
                ExecutionMode::Desktop,
                BrowserTrack::VisionPixel,
                ThinkingSpeed::Fast,
                "cua-phase4-multiturn-test",
                "Great! Still do not click anything—just reply 'Turn 2 OK' after checking the latest screen.",
                None,
                Some(&turn1_cursor),
                &ledger,
                &frame,
                None,
            )
            .await
            .expect("Desktop Turn 2 with previous_response_id MUST NOT fail with HTTP 400 input_image error!");

        match turn2 {
            TurnOutcome::Completed { final_text, .. } => {
                assert!(!final_text.trim().is_empty());
            }
            TurnOutcome::Execute(batch) => {
                assert!(!batch.next_cursor.turn_id.is_empty());
            }
        }

        // 2. Verify Independent Pre-Action Discriminative Safety Guardrail (`/v1/decisions`)
        let judge = PreActionSafetyJudge::new(cfg.clone(), client.clone());
        let dangerous_actions = vec![CanonicalAction::Click {
            point: ViewportPoint::clamped(0.4, 0.7),
            button: MouseButton::Left,
            double: false,
            modifiers: Vec::new(),
        }];
        let verdict = judge
            .evaluate_batch(
                SafetyGuardLevel::Balanced,
                ExecutionMode::Browser,
                "Browse repository README",
                "Click Confirm Permanent Delete Repository button",
                &dangerous_actions,
                &frame,
            )
            .await;
        assert!(
            matches!(verdict, SafetyVerdict::RequireConfirmation { .. }),
            "Expected RequireConfirmation for permanent delete action, got {verdict:?}"
        );

        // 3. Verify `AsyncSidecarManager` background web research lookup
        let sidecar = AsyncSidecarManager::new(cfg, client);
        sidecar
            .spawn_web_research(
                "bg_verify".to_string(),
                "call_bg_verify".to_string(),
                true,
                "Tauri 2 multi-webview architecture overview".to_string(),
                vec!["https://v2.tauri.app/concept/architecture/".to_string()],
                "查证 Tauri 2 多 WebView 架构".to_string(),
                None,
            )
            .await;
        let (oai_outputs, summary) = sidecar
            .await_handles(&["bg_verify".to_string()], 35, None)
            .await;
        assert_eq!(oai_outputs.len(), 1);
        assert_eq!(oai_outputs[0].0, "call_bg_verify");
        assert!(summary["results"][0]["findings_markdown"]
            .as_str()
            .is_some_and(|s| !s.trim().is_empty()));
    }
}
