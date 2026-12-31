use crate::providers::registry::resolve_engine_for_model;
use crate::providers::types::{
    BrowserTrack, CanonicalAction, EngineId, ExecutionMode, ObservationFrame, ThinkingSpeed,
};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct GearSelection {
    pub engine: EngineId,
    pub model: String,
    pub track: BrowserTrack,
    pub speed: ThinkingSpeed,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvFingerprint {
    pub url: Option<String>,
    pub window_title: Option<String>,
    pub scroll_summary: Option<String>,
    pub element_count: usize,
    pub text_head: String,
    tab: Option<u32>,
    focused: Option<String>,
    fields: Vec<(String, String)>,
    desktop_samples: Vec<u8>,
}

impl EnvFingerprint {
    pub fn from_frame(frame: &ObservationFrame) -> Self {
        let element_count = frame.a11y_snapshot.as_ref().map_or(0, |s| s.elements.len());
        let text_head = frame
            .a11y_snapshot
            .as_ref()
            .map(|s| s.text.chars().take(120).collect::<String>())
            .unwrap_or_default();
        Self {
            tab: match frame.target.as_ref() {
                Some(crate::providers::types::ObservationTarget::Browser { tab, .. }) => Some(*tab),
                _ => None,
            },
            focused: frame.focused_element.clone(),
            fields: frame
                .a11y_snapshot
                .iter()
                .flat_map(|s| s.elements.iter())
                .filter_map(|e| e.value.as_ref().map(|v| (e.ref_id.clone(), v.clone())))
                .collect(),
            desktop_samples: match frame.target.as_ref() {
                Some(crate::providers::types::ObservationTarget::Desktop { raw, .. }) => {
                    // Small luminance grid, sampled from the already masked frame.
                    let mut grid = Vec::new();
                    for y in (0..raw.height()).step_by(12) {
                        for x in (0..raw.width()).step_by(12) {
                            let p = raw.get_pixel(x, y);
                            grid.push(((p[0] as u16 + 2 * p[1] as u16 + p[2] as u16) / 4) as u8);
                        }
                    }
                    grid
                }
                _ => vec![],
            },
            url: frame.current_url.clone(),
            window_title: frame
                .foreground_window
                .clone()
                .or_else(|| frame.window_title.clone()),
            scroll_summary: frame.scroll_summary.clone(),
            element_count,
            text_head,
        }
    }

    pub fn meaningfully_changed(&self, next: &Self) -> bool {
        if self.tab != next.tab
            || self.focused != next.focused
            || self.fields != next.fields
            || self.desktop_samples.len() != next.desktop_samples.len()
            || self
                .desktop_samples
                .iter()
                .zip(&next.desktop_samples)
                .filter(|(a, b)| a.abs_diff(**b) > 24)
                .take(12)
                .count()
                >= 12
        {
            return true;
        }
        if self.url != next.url || self.window_title != next.window_title {
            return true;
        }
        if self.scroll_summary != next.scroll_summary {
            return true;
        }
        if self.element_count.abs_diff(next.element_count) >= 2 {
            return true;
        }
        self.text_head != next.text_head
    }
}

#[derive(Debug, Clone)]
pub enum AutoAdaptation {
    /// Zero KV-Cache break: stay on the same `model` & `previous_response_id` chain,
    /// bumping `ThinkingSpeed` (`Fast -> Balanced`) or attaching SoM visual frames (`A11yRef -> HybridSom`).
    SameModelBoost {
        new_track: BrowserTrack,
        new_speed: ThinkingSpeed,
        reason: String,
    },
    /// Triggered after 2+ consecutive stalled steps: escalate to a stronger model via `TranscriptLedger`.
    ModelEscalation {
        next_engine: EngineId,
        next_model: String,
        next_track: BrowserTrack,
        next_speed: ThinkingSpeed,
        reason: String,
    },
}

/// Cache-preserving 4-stage lifecycle adaptive controller (`model == "auto"`):
/// 1. Turn-0 Triage: selects optimal starting `(model, track, speed)` from goal + live DOM/window signals;
/// 2. Cruise Lock: locks active model to preserve 90–95% prompt cache while progress continues;
/// 3. Stall Step 1: boosts `ThinkingSpeed` (`Fast -> Balanced`) & visual SoM *without* breaking session cache;
/// 4. Stall Step 2+: escalates up the model ladder (`luna -> terra -> sol -> astra / neon`) via hot-handoff.
pub struct AutoGearController {
    openai_ready: bool,
    gemini_ready: bool,
    pub current: GearSelection,
    last_fp: EnvFingerprint,
    stall_streak: usize,
}

impl AutoGearController {
    pub fn initialize(
        goal: &str,
        mode: ExecutionMode,
        requested_track: BrowserTrack,
        frame: &ObservationFrame,
        openai_ready: bool,
        gemini_ready: bool,
    ) -> Self {
        let current = select_initial_gear(
            goal,
            mode,
            requested_track,
            frame,
            openai_ready,
            gemini_ready,
        );
        Self {
            openai_ready,
            gemini_ready,
            current,
            last_fp: EnvFingerprint::from_frame(frame),
            stall_streak: 0,
        }
    }

    pub fn observe_step_and_adapt(
        &mut self,
        mode: ExecutionMode,
        executed_actions: &[CanonicalAction],
        next_frame: &ObservationFrame,
    ) -> Option<AutoAdaptation> {
        let next_fp = EnvFingerprint::from_frame(next_frame);
        // Non-UI sidecar or read-only inspection actions naturally keep viewport static; don't count as UI stall
        let is_non_mutating_step = executed_actions.iter().all(|a| {
            matches!(
                a,
                CanonicalAction::Screenshot
                    | CanonicalAction::A11yReadPage
                    | CanonicalAction::ExtractPageContent { .. }
                    | CanonicalAction::InspectRegion { .. }
                    | CanonicalAction::BackgroundWebResearch { .. }
                    | CanonicalAction::WaitForBackgroundTasks { .. }
                    | CanonicalAction::InspectMediaClip { .. }
                    | CanonicalAction::Move { .. }
                    | CanonicalAction::Wait { .. }
            )
        });

        let progressed = self.last_fp.meaningfully_changed(&next_fp);
        self.last_fp = next_fp;
        // Absence of an input value (native apps, password fields) is not
        // evidence of a failed edit. Never repeat typing to "prove" progress.
        let unknown_edit = executed_actions.iter().any(|a| {
            matches!(
                a,
                CanonicalAction::TypeText { .. }
                    | CanonicalAction::A11yType { .. }
                    | CanonicalAction::FillForm { .. }
            )
        });
        if progressed || unknown_edit || is_non_mutating_step {
            self.stall_streak = 0;
            return None;
        }

        self.stall_streak += 1;

        // Stage 2 (1st stall): Boost reasoning effort & attach SoM screenshot WITHOUT breaking KV-Cache!
        if self.stall_streak == 1 {
            let need_speed_boost = self.current.speed == ThinkingSpeed::Fast;
            let need_som_boost =
                mode == ExecutionMode::Browser && self.current.track == BrowserTrack::A11yRef;
            if need_speed_boost || need_som_boost {
                let new_speed = ThinkingSpeed::Balanced;
                let new_track = if need_som_boost {
                    BrowserTrack::HybridSom
                } else {
                    self.current.track
                };
                self.current.speed = new_speed;
                self.current.track = new_track;
                let reason = if need_som_boost {
                    "检测到单步未推进，保持会话缓存无损补挂离线 SoM 视觉并升至深度推理".to_string()
                } else {
                    "检测到界面未响应，保持会话缓存无损切换至深度推理档 (medium)".to_string()
                };
                self.current.reason = reason.clone();
                return Some(AutoAdaptation::SameModelBoost {
                    new_track,
                    new_speed,
                    reason,
                });
            }
        }

        // Stage 3 (2+ consecutive stalls): Escalate to next model tier via folded TranscriptLedger!
        if self.stall_streak >= 2 {
            if let Some((next_model, why)) =
                next_escalation_model(&self.current.model, self.openai_ready, self.gemini_ready)
            {
                let next_engine = resolve_engine_for_model(&next_model);
                let next_track = if mode == ExecutionMode::Browser
                    && self.current.track == BrowserTrack::A11yRef
                {
                    BrowserTrack::HybridSom
                } else {
                    self.current.track
                };
                let next_speed = ThinkingSpeed::Balanced;
                self.stall_streak = 0;
                self.current = GearSelection {
                    engine: next_engine,
                    model: next_model.clone(),
                    track: next_track,
                    speed: next_speed,
                    reason: why.clone(),
                };
                return Some(AutoAdaptation::ModelEscalation {
                    next_engine,
                    next_model,
                    next_track,
                    next_speed,
                    reason: why,
                });
            }
        }

        None
    }
}

pub fn select_initial_gear(
    goal: &str,
    mode: ExecutionMode,
    requested_track: BrowserTrack,
    frame: &ObservationFrame,
    openai_ready: bool,
    gemini_ready: bool,
) -> GearSelection {
    let lower = goal.to_lowercase();
    let wants_media = lower.contains("视频")
        || lower.contains("音频")
        || lower.contains("录音")
        || lower.contains("声音")
        || lower.contains("video")
        || lower.contains("audio")
        || lower.contains("podcast")
        || (frame
            .a11y_snapshot
            .as_ref()
            .and_then(|s| s.media_summary.as_ref())
            .is_some()
            && (lower.contains("听") || lower.contains("播放") || lower.contains("片段")));

    let is_read_only = (lower.contains("总结")
        || lower.contains("摘要")
        || lower.contains("阅读")
        || lower.contains("解读")
        || lower.contains("观察")
        || lower.contains("无需点击")
        || lower.contains("summarize")
        || lower.contains("extract"))
        && !lower.contains("搜索")
        && !lower.contains("检索")
        && !lower.contains("打开")
        && !lower.contains("填入")
        && !lower.contains("点击");

    let wants_deep_complex = lower.contains("排障")
        || lower.contains("对比多个")
        || lower.contains("canvas")
        || lower.contains("图表")
        || lower.contains("跨软件")
        || frame
            .a11y_snapshot
            .as_ref()
            .is_some_and(|s| s.has_canvas && !is_read_only);

    if wants_media && openai_ready {
        return GearSelection {
            engine: EngineId::OpenAi,
            model: "gpt-6.3-astra".to_string(),
            track: if mode == ExecutionMode::Browser {
                BrowserTrack::HybridSom
            } else {
                requested_track
            },
            speed: ThinkingSpeed::Balanced,
            reason: "Auto 分诊：识别到音视频分析需求，启用原生音视频旗舰 GPT-6.3 Astra".to_string(),
        };
    }

    match mode {
        ExecutionMode::Desktop => {
            if openai_ready {
                if is_read_only {
                    GearSelection {
                        engine: EngineId::OpenAi,
                        model: "gpt-6-luna".to_string(),
                        track: requested_track,
                        speed: ThinkingSpeed::Fast,
                        reason: "Auto 分诊：只读桌面态势观察，启用极速低成本 GPT-6 Luna"
                            .to_string(),
                    }
                } else if wants_deep_complex {
                    GearSelection {
                        engine: EngineId::OpenAi,
                        model: "gpt-6.2-sol".to_string(),
                        track: requested_track,
                        speed: ThinkingSpeed::Balanced,
                        reason: "Auto 分诊：复杂跨软件桌面 GUI，启用高精度 GPT-6.2 Sol".to_string(),
                    }
                } else {
                    GearSelection {
                        engine: EngineId::OpenAi,
                        model: "gpt-6.1-terra".to_string(),
                        track: requested_track,
                        speed: ThinkingSpeed::Fast,
                        reason: "Auto 分诊：标准全桌面操控，启用 Skydive 主力 GPT-6.1 Terra"
                            .to_string(),
                    }
                }
            } else {
                let model = if wants_deep_complex {
                    "gemini-4-neon"
                } else {
                    "gemini-4-hydrogen"
                };
                let _ = gemini_ready;
                GearSelection {
                    engine: EngineId::Gemini,
                    model: model.to_string(),
                    track: requested_track,
                    speed: if wants_deep_complex {
                        ThinkingSpeed::Balanced
                    } else {
                        ThinkingSpeed::Fast
                    },
                    reason: format!("Auto 分诊：启用 Gemini 桌面引擎 ({model})"),
                }
            }
        }
        ExecutionMode::Browser => {
            let elem_count = frame.a11y_snapshot.as_ref().map_or(0, |s| s.elements.len());
            if openai_ready {
                if is_read_only && elem_count > 0 {
                    GearSelection {
                        engine: EngineId::OpenAi,
                        model: "gpt-6-luna".to_string(),
                        track: BrowserTrack::A11yRef,
                        speed: ThinkingSpeed::Fast,
                        reason:
                            "Auto 分诊：纯网页阅读归纳，启用零截图 A11yRef + GPT-6 Luna 省流极速档"
                                .to_string(),
                    }
                } else if !wants_deep_complex {
                    let tr = if requested_track == BrowserTrack::VisionPixel {
                        BrowserTrack::VisionPixel
                    } else {
                        BrowserTrack::HybridSom
                    };
                    GearSelection {
                        engine: EngineId::OpenAi,
                        model: "gpt-6-luna".to_string(),
                        track: tr,
                        speed: ThinkingSpeed::Fast,
                        reason: "Auto 分诊：常规网页检索/填表，启用厘级高速 GPT-6 Luna + 融合感知"
                            .to_string(),
                    }
                } else {
                    GearSelection {
                        engine: EngineId::OpenAi,
                        model: "gpt-6.1-terra".to_string(),
                        track: BrowserTrack::HybridSom,
                        speed: ThinkingSpeed::Balanced,
                        reason:
                            "Auto 分诊：复杂动态/Canvas 网页交互，启用 GPT-6.1 Terra 深度融合档"
                                .to_string(),
                    }
                }
            } else {
                let model = if wants_deep_complex {
                    "gemini-4-neon"
                } else {
                    "gemini-4-hydrogen"
                };
                GearSelection {
                    engine: EngineId::Gemini,
                    model: model.to_string(),
                    track: BrowserTrack::HybridSom,
                    speed: if wants_deep_complex {
                        ThinkingSpeed::Balanced
                    } else {
                        ThinkingSpeed::Fast
                    },
                    reason: format!("Auto 分诊：启用 Gemini 融合感知档 ({model})"),
                }
            }
        }
    }
}

fn next_escalation_model(
    current_model: &str,
    openai_ready: bool,
    gemini_ready: bool,
) -> Option<(String, String)> {
    match current_model {
        "gpt-6-luna" if openai_ready => Some((
            "gpt-6.1-terra".to_string(),
            "连续 2 步未推进，Auto 自动升档至视觉更强的 GPT-6.1 Terra 接力救援".to_string(),
        )),
        "gpt-6.1-terra" if openai_ready => Some((
            "gpt-6.2-sol".to_string(),
            "连续 2 步未推进，Auto 自动升档至高精复杂界面档 GPT-6.2 Sol 接力救援".to_string(),
        )),
        "gpt-6.2-sol" => {
            if openai_ready {
                Some((
                    "gpt-6.3-astra".to_string(),
                    "复杂场景持续受阻，Auto 升至顶配旗舰 GPT-6.3 Astra 深度排障".to_string(),
                ))
            } else if gemini_ready {
                Some((
                    "gemini-4-neon".to_string(),
                    "切换跨引擎旗舰 Gemini 4 Neon 换视角排障".to_string(),
                ))
            } else {
                None
            }
        }
        "gemini-4-hydrogen" if gemini_ready => Some((
            "gemini-4-neon".to_string(),
            "连续 2 步未推进，Auto 自动升档至 Gemini 4 Neon 深度推理救援".to_string(),
        )),
        "gemini-4-neon" if openai_ready => Some((
            "gpt-6.2-sol".to_string(),
            "跨引擎热接力至 GPT-6.2 Sol 换视角突围".to_string(),
        )),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::types::BrowserReadV1;

    fn mock_browser_frame(url: &str, has_canvas: bool, media: Option<&str>) -> ObservationFrame {
        ObservationFrame {
            target: None,
            screenshot_b64: None,
            image_width: 1280,
            image_height: 800,
            current_url: Some(url.to_string()),
            window_title: Some("Demo".to_string()),
            tabs_summary: Some("#1* Demo".to_string()),
            scroll_summary: Some("0..800px / 1600px".to_string()),
            focused_element: None,
            foreground_window: None,
            a11y_snapshot: Some(BrowserReadV1 {
                version: 1,
                url: url.to_string(),
                title: "Demo".to_string(),
                gate_detected: None,
                scroll_ruler: "0..800px / 1600px".to_string(),
                focused_element: None,
                headings_outline: vec![],
                has_canvas,
                media_summary: media.map(ToOwned::to_owned),
                text: "Sample article content".to_string(),
                elements: vec![],
            }),
            region_crop_b64: None,
            extracted_content: None,
            gate_detected: None,
        }
    }

    #[test]
    fn identical_scroll_actions_that_move_and_reads_never_escalate() {
        let mut f = mock_browser_frame("https://example.test", false, None);
        let mut ctrl = AutoGearController::initialize(
            "阅读",
            ExecutionMode::Browser,
            BrowserTrack::HybridSom,
            &f,
            true,
            true,
        );
        for i in 1..=6 {
            f.scroll_summary = Some(format!("{}px", i * 500));
            let scroll = CanonicalAction::Scroll {
                point: crate::providers::types::ViewportPoint::clamped(0.5, 0.5),
                delta_x: 0,
                delta_y: 500,
            };
            assert!(ctrl
                .observe_step_and_adapt(ExecutionMode::Browser, &[scroll], &f)
                .is_none());
        }
        for _ in 0..4 {
            assert!(ctrl
                .observe_step_and_adapt(
                    ExecutionMode::Browser,
                    &[CanonicalAction::A11yReadPage],
                    &f
                )
                .is_none());
        }
    }

    #[test]
    fn auto_gear_routes_triage_and_escalates_on_stalls_without_thrashing() {
        let f_media =
            mock_browser_frame("https://example.com/lecture", false, Some("video#0(120s)"));
        let g_media = select_initial_gear(
            "帮我看一下这个视频第 30 秒讲了什么",
            ExecutionMode::Browser,
            BrowserTrack::HybridSom,
            &f_media,
            true,
            true,
        );
        assert_eq!(g_media.model, "gpt-6.3-astra");

        let f1 = mock_browser_frame("https://www.bing.com", false, None);
        let mut ctrl = AutoGearController::initialize(
            "搜索 Rust Tauri 架构",
            ExecutionMode::Browser,
            BrowserTrack::HybridSom,
            &f1,
            true,
            true,
        );
        assert_eq!(ctrl.current.model, "gpt-6-luna");
        assert_eq!(ctrl.current.speed, ThinkingSpeed::Fast);

        // Stall #1: same frame -> boosts speed to Balanced WITHOUT switching model (preserves cache!)
        let click_act = vec![CanonicalAction::A11yClick {
            target_ref: "e1".into(),
        }];
        let ad1 = ctrl.observe_step_and_adapt(ExecutionMode::Browser, &click_act, &f1);
        assert!(matches!(
            ad1,
            Some(AutoAdaptation::SameModelBoost {
                new_speed: ThinkingSpeed::Balanced,
                ..
            })
        ));
        assert_eq!(ctrl.current.model, "gpt-6-luna");

        // Stall #2: repeated identical frame & action -> escalates model from luna to terra!
        let ad2 = ctrl.observe_step_and_adapt(ExecutionMode::Browser, &click_act, &f1);
        assert!(matches!(
            ad2,
            Some(AutoAdaptation::ModelEscalation { ref next_model, .. }) if next_model == "gpt-6.1-terra"
        ));
    }
}
