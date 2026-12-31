use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub type StreamProgressFn = Arc<dyn Fn(String) + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EngineId {
    OpenAi,
    Gemini,
}

impl EngineId {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::Gemini => "gemini",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExecutionMode {
    Browser,
    Desktop,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowserTrack {
    /// Skydive-style fused perception: Off-screen Set-of-Marks screenshot + A11y [ref] tree + scroll ruler + batch fill_form + multi-tab
    #[default]
    HybridSom,
    /// Pure native pixel CUA (`computer` / `computer_use`) + compact telemetry header
    VisionPixel,
    /// Ultra-lightweight semantic `BrowserReadV1` `[ref]` tree without screenshots
    A11yRef,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThinkingSpeed {
    /// Low-latency reflex gear (`thinking_level: "low"` on Gemini / `effort: "low"` on OpenAI)
    #[default]
    Fast,
    /// Balanced visual layout & reasoning inspection (`"medium"`)
    Balanced,
}

/// Visual motion & inter-action pacing tempo for human legibility vs headless throughput.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionTempo {
    /// Deliberate, graceful curved comet glide (~560ms browser / 480..720ms desktop) + streamed typing + 440ms beat between batched actions
    #[default]
    Showcase,
    /// Snappy co-pilot glide (~280ms) + 180ms beat between batched actions
    Brisk,
    /// Minimal animation overhead for background local API/MCP calls
    Turbo,
}

impl ActionTempo {
    pub fn browser_glide_ms(self) -> u64 {
        match self {
            Self::Showcase => 560,
            Self::Brisk => 280,
            Self::Turbo => 45,
        }
    }

    pub fn post_click_ripple_ms(self) -> u64 {
        match self {
            Self::Showcase => 180,
            Self::Brisk => 85,
            Self::Turbo => 10,
        }
    }

    pub fn batch_pause_ms(self) -> u64 {
        match self {
            Self::Showcase => 440,
            Self::Brisk => 180,
            Self::Turbo => 0,
        }
    }

    pub fn typing_step_ms(self) -> u64 {
        match self {
            Self::Showcase => 50,
            Self::Brisk => 24,
            Self::Turbo => 0,
        }
    }

    pub fn desktop_glide_range_ms(self) -> (f64, f64) {
        match self {
            Self::Showcase => (460.0, 720.0),
            Self::Brisk => (230.0, 380.0),
            Self::Turbo => (55.0, 95.0),
        }
    }
}

/// Canonical viewport-normalized coordinate in `[0.0, 1.0]`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct ViewportPoint {
    pub u: f64,
    pub v: f64,
}

impl ViewportPoint {
    pub fn clamped(u: f64, v: f64) -> Self {
        Self {
            u: u.clamp(0.0, 1.0),
            v: v.clamp(0.0, 1.0),
        }
    }

    pub fn to_pixel(self, width: u32, height: u32) -> (i32, i32) {
        let px = (self.u * f64::from(width.max(1))).round() as i32;
        let py = (self.v * f64::from(height.max(1))).round() as i32;
        (
            px.clamp(0, (width as i32 - 1).max(0)),
            py.clamp(0, (height as i32 - 1).max(0)),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FormFieldEntry {
    #[serde(rename = "ref")]
    pub target_ref: String,
    pub text: String,
}

/// Vendor-neutral GUI / Browser action IR consumed identically by `BrowserHost` and `DesktopHost`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CanonicalAction {
    Screenshot,
    Click {
        point: ViewportPoint,
        button: MouseButton,
        double: bool,
        #[serde(default)]
        modifiers: Vec<String>,
    },
    Move {
        point: ViewportPoint,
    },
    Drag {
        from: ViewportPoint,
        to: ViewportPoint,
    },
    /// `delta_y > 0` always means scrolling down to reveal lower content.
    Scroll {
        point: ViewportPoint,
        delta_x: i32,
        delta_y: i32,
    },
    TypeText {
        text: String,
        point: Option<ViewportPoint>,
        clear_first: bool,
        press_enter: bool,
    },
    PressKeys {
        keys: Vec<String>,
    },
    Wait {
        ms: u64,
    },
    Navigate {
        url: String,
    },
    OpenTab {
        url: String,
    },
    SwitchTab {
        tab_id: u32,
    },
    CloseTab {
        tab_id: Option<u32>,
    },
    GoBack,
    GoForward,
    A11yReadPage,
    A11yClick {
        target_ref: String,
    },
    A11yType {
        target_ref: String,
        text: String,
        press_enter: bool,
    },
    /// Coherent 1-turn multi-field form filling with optional submit trigger.
    FillForm {
        fields: Vec<FormFieldEntry>,
        submit_ref: Option<String>,
    },
    /// Coherent 1-turn full-page or selector text/table extraction without repeated scrolling.
    ExtractPageContent {
        selector: Option<String>,
    },
    /// Crop a 1:1 full-resolution region from the native screen/viewport buffer for tiny icon inspection.
    InspectRegion {
        top_left: ViewportPoint,
        bottom_right: ViewportPoint,
    },
    /// Launch a non-blocking background web research query (`async: true` sidecar).
    BackgroundWebResearch {
        query: String,
        task_handle: String,
        #[serde(default)]
        allowed_domains: Vec<String>,
        intent: String,
    },
    /// Wait for one or more pending `async: true` background tasks to finish and merge their findings.
    WaitForBackgroundTasks {
        task_handles: Vec<String>,
        intent: String,
    },
    /// Inspect `<audio>` / `<video>` on the current webpage or a local media file via `gpt-6.3-astra`
    /// native `input_audio` or zero-upload `video_read` (`execution: "client"`).
    InspectMediaClip {
        source: String,
        question: String,
        intent: String,
    },
}

impl CanonicalAction {
    /// Detect whether this action triggers an explicit final submission, external send,
    /// publication, payment, or destructive commit when running under a `no_submit` draft constraint.
    /// Ordinary search-bar queries, scrolling, focusing inputs, or navigating never count as commits.
    pub fn may_commit(&self, frame: &ObservationFrame) -> bool {
        fn label_looks_like_final_commit(label: &str, role: &str) -> bool {
            let low = format!("{} {}", label.to_lowercase(), role.to_lowercase());
            if low.contains("search")
                || low.contains("filter")
                || low.contains("搜索")
                || low.contains("查找")
                || low.contains("筛选")
            {
                return false;
            }
            const COMMIT_CUES: &[&str] = &[
                "submit",
                "send",
                "publish",
                "post",
                "pay",
                "checkout",
                "purchase",
                "confirm order",
                "delete",
                "remove",
                "提交",
                "发送",
                "发布",
                "群发",
                "付款",
                "支付",
                "结算",
                "下单",
                "删除",
            ];
            COMMIT_CUES.iter().any(|k| low.contains(k))
        }

        match self {
            Self::FillForm { submit_ref, .. } => submit_ref.is_some(),
            Self::A11yClick { target_ref } => frame
                .a11y_snapshot
                .as_ref()
                .and_then(|s| s.elements.iter().find(|e| e.ref_id == *target_ref))
                .is_some_and(|e| label_looks_like_final_commit(&e.label, &e.role)),
            Self::A11yType {
                target_ref,
                press_enter: true,
                ..
            } => frame
                .a11y_snapshot
                .as_ref()
                .and_then(|s| s.elements.iter().find(|e| e.ref_id == *target_ref))
                .is_some_and(|e| label_looks_like_final_commit(&e.label, &e.role)),
            Self::PressKeys { keys } => {
                let joined = keys.join("+").to_lowercase();
                (joined.contains("ctrl") || joined.contains("meta") || joined.contains("alt"))
                    && (joined.contains("enter") || joined.ends_with("+s"))
            }
            _ => false,
        }
    }

    pub fn is_coordinate_dependent(&self) -> bool {
        matches!(
            self,
            Self::Click { .. }
                | Self::Move { .. }
                | Self::Drag { .. }
                | Self::TypeText { point: Some(_), .. }
                | Self::A11yClick { .. }
                | Self::A11yType { .. }
                | Self::FillForm { .. }
        )
    }

    pub fn human_badge(&self) -> String {
        match self {
            Self::Screenshot => "采集最新视图画面".to_string(),
            Self::Click {
                point,
                button,
                double,
                modifiers,
            } => {
                let prefix = if modifiers.is_empty() {
                    String::new()
                } else {
                    format!("{}+", modifiers.join("+"))
                };
                let kind = if *double {
                    "双击"
                } else {
                    match button {
                        MouseButton::Right => "右键点击",
                        MouseButton::Middle => "中键点击",
                        MouseButton::Back => "侧键后退",
                        MouseButton::Forward => "侧键前进",
                        MouseButton::Left => "点击",
                    }
                };
                format!(
                    "{prefix}{kind} ({:.1}%, {:.1}%)",
                    point.u * 100.0,
                    point.v * 100.0
                )
            }
            Self::Move { point } => {
                format!(
                    "滑行悬停 ({:.1}%, {:.1}%)",
                    point.u * 100.0,
                    point.v * 100.0
                )
            }
            Self::Drag { from, to } => format!(
                "平滑拖拽 ({:.0}%,{:.0}%) → ({:.0}%,{:.0}%)",
                from.u * 100.0,
                from.v * 100.0,
                to.u * 100.0,
                to.v * 100.0
            ),
            Self::Scroll { delta_y, .. } => {
                let dir = if *delta_y >= 0 {
                    "向下滚动"
                } else {
                    "向上滚动"
                };
                format!("{dir} ({} px)", delta_y.abs())
            }
            Self::TypeText {
                text, press_enter, ..
            } => {
                let suffix = if *press_enter { " + 回车" } else { "" };
                let preview: String = text.chars().take(28).collect();
                format!("输入 \"{preview}\"{suffix}")
            }
            Self::PressKeys { keys } => format!("快捷键 {}", keys.join("+")),
            Self::Wait { ms } => format!("等待界面沉降 ({ms}ms)"),
            Self::Navigate { url } => format!("访问 {url}"),
            Self::OpenTab { url } => format!("新标签打开 {url}"),
            Self::SwitchTab { tab_id } => format!("切换标签 #{tab_id}"),
            Self::CloseTab { tab_id } => match tab_id {
                Some(id) => format!("关闭标签 #{id}"),
                None => "关闭当前标签页".to_string(),
            },
            Self::GoBack => "浏览器后退".to_string(),
            Self::GoForward => "浏览器前进".to_string(),
            Self::A11yReadPage => "刷新页面语义结构".to_string(),
            Self::A11yClick { target_ref } => format!("点击锚点 [{target_ref}]"),
            Self::A11yType {
                target_ref, text, ..
            } => {
                let preview: String = text.chars().take(24).collect();
                format!("填入 [{target_ref}] = \"{preview}\"")
            }
            Self::FillForm { fields, submit_ref } => {
                let sub = submit_ref
                    .as_ref()
                    .map(|r| format!(" 并提交 [{r}]"))
                    .unwrap_or_default();
                format!("连贯填表 ({} 项字段){sub}", fields.len())
            }
            Self::ExtractPageContent { selector } => {
                let scope = selector.as_deref().unwrap_or("整页正文与表格");
                format!("结构化提取 ({scope})")
            }
            Self::InspectRegion {
                top_left,
                bottom_right,
            } => format!(
                "高清放大审视 ({:.0}%,{:.0}%)..({:.0}%,{:.0}%)",
                top_left.u * 100.0,
                top_left.v * 100.0,
                bottom_right.u * 100.0,
                bottom_right.v * 100.0
            ),
            Self::BackgroundWebResearch {
                intent,
                task_handle,
                ..
            } => format!("⚡ 后台并发查证 [{task_handle}]: {intent}"),
            Self::WaitForBackgroundTasks { task_handles, .. } => {
                format!("📥 汇入后台结果 ({})", task_handles.join(", "))
            }
            Self::InspectMediaClip { intent, .. } => format!("🎬 音视频精读: {intent}"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserElementRef {
    #[serde(rename = "ref")]
    pub ref_id: String,
    pub role: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// Normalized viewport center `(u, v)` in `[0..1]` for virtual cursor glide & visual anchoring
    #[serde(skip_serializing_if = "Option::is_none")]
    pub center: Option<[f64; 2]>,
    /// Normalized viewport bounding box `[u1, v1, u2, v2]` in `[0..1]` for off-screen Rust SoM drawing
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bbox: Option<[f64; 4]>,
}

/// Rich semantic DOM/A11y + Scroll Ruler + Active Focus snapshot (`BrowserReadV1` extended).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserReadV1 {
    pub version: u8,
    pub url: String,
    pub title: String,
    pub gate_detected: Option<String>,
    #[serde(default)]
    pub scroll_ruler: String,
    #[serde(default)]
    pub focused_element: Option<String>,
    #[serde(default)]
    pub headings_outline: Vec<String>,
    #[serde(default)]
    pub has_canvas: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_summary: Option<String>,
    pub text: String,
    pub elements: Vec<BrowserElementRef>,
}

/// Local-only identity. Neither native handles nor full-resolution pixels are
/// serialized into a provider prompt or looked up in a global "latest" slot.
#[derive(Debug, Clone)]
pub enum ObservationTarget {
    Browser {
        tab: u32,
        observation: String,
    },
    Desktop {
        hwnd: isize,
        application: Option<String>,
        raw: Arc<image::RgbaImage>,
    },
}

/// Current environment state captured from `BrowserHost` or `DesktopHost`.
#[derive(Debug, Clone)]
pub struct ObservationFrame {
    pub target: Option<ObservationTarget>,
    pub screenshot_b64: Option<String>,
    pub image_width: u32,
    pub image_height: u32,
    pub current_url: Option<String>,
    pub window_title: Option<String>,
    pub tabs_summary: Option<String>,
    pub scroll_summary: Option<String>,
    pub focused_element: Option<String>,
    pub foreground_window: Option<String>,
    pub a11y_snapshot: Option<BrowserReadV1>,
    pub region_crop_b64: Option<String>,
    pub extracted_content: Option<String>,
    pub gate_detected: Option<String>,
}

impl ObservationFrame {
    /// Concise 1-line situational awareness header injected alongside screenshots.
    pub fn telemetry_line(&self) -> String {
        let mut parts = Vec::new();
        if let Some(ref tabs) = self.tabs_summary {
            if !tabs.is_empty() {
                parts.push(format!("tabs=[{tabs}]"));
            }
        }
        if let Some(ref u) = self.current_url {
            parts.push(format!("url={u}"));
        }
        if let Some(ref t) = self.window_title {
            if !t.is_empty() {
                parts.push(format!("title={t:?}"));
            }
        }
        if let Some(ref fg) = self.foreground_window {
            if !fg.is_empty() {
                parts.push(format!("activeWindow={fg:?}"));
            }
        }
        if let Some(ref sc) = self.scroll_summary {
            if !sc.is_empty() {
                parts.push(format!("scroll={sc}"));
            }
        }
        if let Some(ref fe) = self.focused_element {
            if !fe.is_empty() {
                parts.push(format!("focus={fe}"));
            }
        }
        if let Some(ref snap) = self.a11y_snapshot {
            if let Some(ref media) = snap.media_summary {
                if !media.is_empty() {
                    parts.push(format!("media=[{media}]"));
                }
            }
        }
        if parts.is_empty() {
            "[Telemetry] ready".to_string()
        } else {
            format!("[Telemetry] {}", parts.join(" | "))
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SafetyPrompt {
    pub reason: String,
    pub raw_checks: serde_json::Value,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StepUsage {
    pub input_tokens: u64,
    pub cached_tokens: u64,
    pub output_tokens: u64,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone)]
pub struct VendorCallBinding {
    pub call_id: String,
    pub fn_name: String,
    pub is_async: bool,
    pub requires_confirmation: bool,
}

#[derive(Debug, Clone)]
pub struct PlannedActionBatch {
    pub next_cursor: VendorCursor,
    pub reasoning: Option<String>,
    pub intent_summary: String,
    pub actions: Vec<CanonicalAction>,
    pub call_bindings: Vec<VendorCallBinding>,
    pub safety_prompt: Option<SafetyPrompt>,
    pub usage: StepUsage,
}

#[derive(Debug, Clone)]
pub enum TurnOutcome {
    Execute(PlannedActionBatch),
    Completed {
        next_cursor: VendorCursor,
        final_text: String,
        usage: StepUsage,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VendorCursor {
    pub engine: EngineId,
    pub model: String,
    pub mode: ExecutionMode,
    pub track: BrowserTrack,
    pub turn_id: String,
    pub cache_key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LedgerEntry {
    pub step: usize,
    pub engine: EngineId,
    pub model: String,
    pub intent: String,
    pub host_outcome: String,
    pub url: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TranscriptLedger {
    pub original_goal: Option<String>,
    pub entries: Vec<LedgerEntry>,
}

impl TranscriptLedger {
    pub fn record(&mut self, entry: LedgerEntry) {
        self.entries.push(entry);
        if self.entries.len() > 24 {
            let drain_count = self.entries.len() - 24;
            self.entries.drain(0..drain_count);
        }
    }

    pub fn to_handoff_context(&self) -> Option<String> {
        if self.entries.is_empty() {
            return None;
        }
        let mut lines = Vec::new();
        if let Some(ref g) = self.original_goal {
            lines.push(format!("Prior overall session goal: {g}"));
        }
        lines.push("Completed prior GUI steps before engine handoff:".to_string());
        for e in self.entries.iter().rev().take(10).rev() {
            let loc = e.url.as_deref().unwrap_or("desktop");
            lines.push(format!(
                "- Step {} [{}]: {} -> {} (@ {})",
                e.step,
                e.engine.as_str(),
                e.intent,
                e.host_outcome,
                loc
            ));
        }
        Some(lines.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viewport_point_clamps_and_scales_accurately() {
        let pt = ViewportPoint::clamped(488.0 / 1000.0, 293.0 / 1000.0);
        let (px, py) = pt.to_pixel(1024, 768);
        assert_eq!((px, py), (500, 225));

        let out_of_bounds = ViewportPoint::clamped(1.4, -0.2);
        assert_eq!(out_of_bounds.to_pixel(1920, 1080), (1919, 0));
    }

    #[test]
    fn transcript_ledger_generates_compact_cross_engine_handoff() {
        let mut ledger = TranscriptLedger {
            original_goal: Some("Search paper and export citation".to_string()),
            entries: Vec::new(),
        };
        assert!(ledger.to_handoff_context().is_none());

        ledger.record(LedgerEntry {
            step: 1,
            engine: EngineId::OpenAi,
            model: "gpt-6.1-terra".to_string(),
            intent: "Click search input and type Accordion-Thinking".to_string(),
            host_outcome: "cdp_click(420,238); cdp_insert_text(len=18)".to_string(),
            url: Some("https://example.org/search".to_string()),
        });

        let handoff = ledger.to_handoff_context().expect("handoff text");
        assert!(handoff.contains("Search paper and export citation"));
        assert!(handoff.contains("[openai]: Click search input"));
    }

    #[test]
    fn fill_form_and_modifier_click_badges_are_human_readable() {
        let click = CanonicalAction::Click {
            point: ViewportPoint::clamped(0.25, 0.5),
            button: MouseButton::Left,
            double: false,
            modifiers: vec!["CTRL".to_string()],
        };
        assert!(click.human_badge().contains("CTRL+点击"));

        let form = CanonicalAction::FillForm {
            fields: vec![
                FormFieldEntry {
                    target_ref: "e1".to_string(),
                    text: "Alice".to_string(),
                },
                FormFieldEntry {
                    target_ref: "e2".to_string(),
                    text: "alice@example.org".to_string(),
                },
            ],
            submit_ref: Some("e5".to_string()),
        };
        assert!(form.human_badge().contains("2 项字段"));
        assert!(form.human_badge().contains("[e5]"));
    }
}
