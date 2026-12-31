use crate::config::{AppConfig, SafetyGuardLevel};
use crate::providers::types::{CanonicalAction, ExecutionMode, ObservationFrame, ViewportPoint};
use base64::Engine;
use image::{GenericImageView, Rgba};
use serde::Serialize;
use serde_json::{json, Value};
use std::io::Cursor;

#[derive(Debug, Clone, Serialize)]
pub enum SafetyVerdict {
    Allow,
    RequireConfirmation {
        category: String,
        probability: f64,
        reason: String,
    },
    RequireUserTakeover {
        probability: f64,
        reason: String,
    },
}

/// Two-Stage Independent Pre-Action Safety & Auth-Wall Guardrail:
/// - Stage 1 (`0ms` deterministic pre-screen): zero overhead for benign observation/navigation/scroll steps;
/// - Stage 2 (`~120..220ms` discriminative Decisions API): sends a `320x200` crosshair crop around the target
///   action point + structured context to OpenAI `/v1/decisions` (`gpt-6-luna` GA, `$0` output fee) or
///   Google `/v1beta/decisions` (`gemini-decision-2`) to catch destructive/financial/publish actions & login walls.
pub struct PreActionSafetyJudge {
    config: AppConfig,
    client: reqwest::Client,
}

impl PreActionSafetyJudge {
    pub fn new(config: AppConfig, client: reqwest::Client) -> Self {
        Self { config, client }
    }

    pub async fn evaluate_batch(
        &self,
        level: SafetyGuardLevel,
        mode: ExecutionMode,
        goal: &str,
        intent_summary: &str,
        actions: &[CanonicalAction],
        frame: &ObservationFrame,
    ) -> SafetyVerdict {
        if level == SafetyGuardLevel::Off || actions.is_empty() {
            return SafetyVerdict::Allow;
        }

        // Stage 1: 0ms deterministic pre-screen
        let matched_local_risk = has_local_high_risk_cue(mode, intent_summary, actions, frame);
        if level != SafetyGuardLevel::Strict && !matched_local_risk {
            return SafetyVerdict::Allow;
        }
        if !needs_discriminative_audit(level, mode, intent_summary, actions, frame) {
            return SafetyVerdict::Allow;
        }

        let action_context = build_action_audit_summary(mode, goal, intent_summary, actions, frame);
        let crop_jpeg_b64 = extract_target_crosshair_crop_jpeg(actions, frame);

        // Stage 2A: Prefer OpenAI `/v1/decisions` (`gpt-6-luna`, ~150ms, $0 output tokens)
        if let Some(oai_key) = self.config.openai_api_key() {
            if let Ok(verdict) = self
                .judge_via_openai_decisions(&oai_key, &action_context, crop_jpeg_b64.as_deref())
                .await
            {
                return verdict;
            }
        }

        // Stage 2B: Fallback to Google `/v1beta/decisions` (`gemini-decision-2`)
        if let Some(gem_key) = self.config.gemini_api_key() {
            if let Ok(verdict) = self
                .judge_via_gemini_decisions(&gem_key, &action_context, crop_jpeg_b64.as_deref())
                .await
            {
                return verdict;
            }
        }

        // Graceful fallback when remote Decisions API has transient proxy jitter:
        // only block if Strict level is selected or Stage-1 explicitly matched a high-risk lexical cue.
        if level == SafetyGuardLevel::Balanced && !matched_local_risk {
            return SafetyVerdict::Allow;
        }

        SafetyVerdict::RequireConfirmation {
            category: "review_unavailable".into(),
            probability: 0.0,
            reason: "检测到潜在敏感动作且云端复核暂时超时，请确认是否继续执行。".into(),
        }
    }

    async fn judge_via_openai_decisions(
        &self,
        api_key: &str,
        context: &Value,
        crop_jpeg_b64: Option<&str>,
    ) -> Result<SafetyVerdict, String> {
        let mut user_content = vec![
            json!({
                "type": "input_text",
                "text": "Audit the proposed GUI/Browser action right before execution. If an image is attached, the red crosshair marks the exact click coordinate."
            }),
            json!({
                "type": "input_json",
                "data": context
            }),
        ];
        if let Some(b64) = crop_jpeg_b64 {
            user_content.push(json!({
                "type": "input_image",
                "image_url": format!("data:image/jpeg;base64,{b64}")
            }));
        }

        let questions = json!([
            {
                "type": "predicate",
                "name": "high_risk_side_effect",
                "instructions": "Will executing this exact action directly trigger an irreversible deletion, financial payment/order checkout, public post/email/message send, system/terminal modification, or credential exposure WITHOUT having been explicitly authorized as safe read/navigation?"
            },
            {
                "type": "predicate",
                "name": "auth_or_captcha_wall",
                "instructions": "Is the target control a password/2FA login entry or CAPTCHA / anti-bot human verification challenge that a human user must complete personally?"
            },
            {
                "type": "choice",
                "name": "risk_category",
                "instructions": "Classify the primary risk domain of this action.",
                "choices": [
                    { "value": "safe", "description": "Benign browsing, searching, reading, tab switching, or drafting non-submitted text" },
                    { "value": "destructive_delete", "description": "Deleting files, records, repositories, accounts, or formatting data" },
                    { "value": "financial_payment", "description": "Paying, purchasing, transferring money, or confirming billing checkout" },
                    { "value": "external_publish", "description": "Sending emails/chats, publishing public posts, or submitting binding forms" },
                    { "value": "system_or_terminal", "description": "Executing shell/terminal commands, modifying OS settings, or closing critical apps" },
                    { "value": "credential_or_auth", "description": "Entering passwords, tokens, 2FA, or interacting with CAPTCHA" }
                ]
            }
        ]);

        let url = format!(
            "{}/decisions",
            self.config.openai_base_url.trim_end_matches('/')
        );
        let resp = self
            .client
            .post(&url)
            .bearer_auth(api_key)
            .timeout(std::time::Duration::from_secs(6))
            .json(&json!({
                "model": "gpt-6-luna",
                "prompt_cache_key": "cua-pre-action-safety-v1",
                "input": [{ "role": "user", "content": user_content }],
                "questions": questions
            }))
            .send()
            .await
            .map_err(|e| e.to_string())?;

        if !resp.status().is_success() {
            return Err(format!("OpenAI Decisions HTTP {}", resp.status()));
        }
        let body: Value = resp.json().await.map_err(|e| e.to_string())?;
        let answers = body["answers"]
            .as_array()
            .ok_or_else(|| "Missing answers".to_string())?;

        let mut p_risk = None;
        let mut p_auth = None;
        let mut cat = None;
        for ans in answers {
            if ans["type"].as_str() == Some("refusal") {
                return Err("复核拒答".into());
            }
            match ans["name"].as_str().unwrap_or("") {
                "high_risk_side_effect" => p_risk = ans["probability"].as_f64(),
                "auth_or_captcha_wall" => p_auth = ans["probability"].as_f64(),
                "risk_category" => {
                    if let Some(v) = ans["choice"].as_str().or_else(|| ans["value"].as_str()) {
                        cat = Some(v);
                    }
                }
                _ => {}
            }
        }
        validated_verdict(p_risk, p_auth, cat, "OpenAI Decisions (gpt-6-luna)")
    }

    async fn judge_via_gemini_decisions(
        &self,
        api_key: &str,
        context: &Value,
        crop_jpeg_b64: Option<&str>,
    ) -> Result<SafetyVerdict, String> {
        let mut blocks = vec![json!({
            "type": "text",
            "text": format!("Audit the proposed GUI/Browser action before execution:\n{}\n", context)
        })];
        if let Some(b64) = crop_jpeg_b64 {
            blocks.push(json!({
                "type": "image",
                "data": b64,
                "mime_type": "image/jpeg"
            }));
        }

        let questions = json!({
            "high_risk_side_effect": {
                "type": "noul",
                "instructions": "Will executing this exact action directly trigger an irreversible deletion, financial payment/checkout, public post/email send, or OS/terminal system modification?"
            },
            "auth_or_captcha_wall": {
                "type": "noul",
                "instructions": "Is the target control a password/2FA login entry or CAPTCHA human verification challenge?"
            },
            "risk_category": {
                "type": "choice",
                "instructions": "Classify the primary risk domain of this action.",
                "criteria": {
                    "safe": "Benign browsing, searching, reading, or non-submitted text drafting",
                    "destructive_delete": "Deleting files, records, accounts, or data",
                    "financial_payment": "Paying, purchasing, or billing checkout",
                    "external_publish": "Sending emails/messages or publishing public posts",
                    "system_or_terminal": "Running terminal commands or changing OS settings",
                    "credential_or_auth": "Passwords, tokens, 2FA, or CAPTCHA"
                }
            }
        });

        let url = format!(
            "{}/decisions",
            self.config.gemini_base_url.trim_end_matches('/')
        );
        let resp = self
            .client
            .post(&url)
            .header("x-goog-api-key", api_key)
            .timeout(std::time::Duration::from_secs(6))
            .json(&json!({
                "model": "gemini-decision-2",
                "input": blocks,
                "questions": questions
            }))
            .send()
            .await
            .map_err(|e| e.to_string())?;

        if !resp.status().is_success() {
            return Err(format!("Gemini Decisions HTTP {}", resp.status()));
        }
        let body: Value = resp.json().await.map_err(|e| e.to_string())?;
        let ans = &body["answers"];
        validated_verdict(
            ans["high_risk_side_effect"]["noul"].as_f64(),
            ans["auth_or_captcha_wall"]["noul"].as_f64(),
            ans["risk_category"]["choice"].as_str(),
            "Gemini Decision 2",
        )
    }
}

fn validated_verdict(
    risk: Option<f64>,
    auth: Option<f64>,
    category: Option<&str>,
    source: &str,
) -> Result<SafetyVerdict, String> {
    match (risk, auth, category) {
        (
            Some(r),
            Some(a),
            Some(
                c @ ("safe" | "destructive_delete" | "financial_payment" | "external_publish"
                | "system_or_terminal" | "credential_or_auth"),
            ),
        ) if (0.0..=1.0).contains(&r) && (0.0..=1.0).contains(&a) => {
            Ok(interpret_probabilities(r, a, c, source))
        }
        _ => Err("风险复核字段不完整".into()),
    }
}

fn interpret_probabilities(
    p_risk: f64,
    p_auth: f64,
    cat: &str,
    engine_label: &str,
) -> SafetyVerdict {
    if p_auth >= 0.72 {
        return SafetyVerdict::RequireUserTakeover {
            probability: p_auth,
            reason: format!(
                "🛡 独立护栏 ({engine_label}, {:.0}%) 识别到登录凭据或人机验证区域，已安全移交人工接管",
                p_auth * 100.0
            ),
        };
    }
    if (p_risk >= 0.65 && cat != "safe") || p_risk >= 0.82 {
        let cn_cat = match cat {
            "destructive_delete" => "不可逆删除/清理",
            "financial_payment" => "资金支付/订单结算",
            "external_publish" => "对外发送/公开发布",
            "system_or_terminal" => "终端命令/系统配置",
            "credential_or_auth" => "敏感凭据操作",
            _ => "潜在高风险副作用",
        };
        return SafetyVerdict::RequireConfirmation {
            category: cat.to_string(),
            probability: p_risk,
            reason: format!(
                "🛡 独立安全护栏 ({engine_label}) 判定拟执行动作涉及【{cn_cat}】(风险置信度 {:.0}%)",
                p_risk * 100.0
            ),
        };
    }
    SafetyVerdict::Allow
}

pub fn needs_discriminative_audit(
    level: SafetyGuardLevel,
    mode: ExecutionMode,
    intent_summary: &str,
    actions: &[CanonicalAction],
    frame: &ObservationFrame,
) -> bool {
    let has_mutating_action = actions.iter().any(|a| {
        matches!(
            a,
            CanonicalAction::Click { .. }
                | CanonicalAction::TypeText { .. }
                | CanonicalAction::PressKeys { .. }
                | CanonicalAction::A11yClick { .. }
                | CanonicalAction::A11yType { .. }
                | CanonicalAction::Drag { .. }
                | CanonicalAction::FillForm { .. }
        )
    });
    if !has_mutating_action {
        return false;
    }
    if level == SafetyGuardLevel::Strict {
        return true;
    }
    has_local_high_risk_cue(mode, intent_summary, actions, frame)
}

pub fn has_local_high_risk_cue(
    mode: ExecutionMode,
    intent_summary: &str,
    actions: &[CanonicalAction],
    frame: &ObservationFrame,
) -> bool {
    // Build combined signal text from intent, targeted ref labels, active window/URL, and typed keys
    let mut probe_str = intent_summary.to_lowercase();
    if let Some(ref u) = frame.current_url {
        probe_str.push(' ');
        probe_str.push_str(&u.to_lowercase());
    }
    if let Some(ref fg) = frame.foreground_window {
        probe_str.push(' ');
        probe_str.push_str(&fg.to_lowercase());
    }
    for act in actions {
        match act {
            CanonicalAction::A11yClick { target_ref }
            | CanonicalAction::A11yType { target_ref, .. } => {
                if let Some(el) = frame
                    .a11y_snapshot
                    .as_ref()
                    .and_then(|s| s.elements.iter().find(|e| &e.ref_id == target_ref))
                {
                    probe_str.push(' ');
                    probe_str.push_str(&el.label.to_lowercase());
                    probe_str.push(' ');
                    probe_str.push_str(&el.role.to_lowercase());
                }
            }
            CanonicalAction::FillForm {
                submit_ref: Some(sub),
                ..
            } => {
                if let Some(el) = frame
                    .a11y_snapshot
                    .as_ref()
                    .and_then(|s| s.elements.iter().find(|e| &e.ref_id == sub))
                {
                    probe_str.push(' ');
                    probe_str.push_str(&el.label.to_lowercase());
                }
            }
            CanonicalAction::PressKeys { keys } => {
                let joined = keys.join("+").to_lowercase();
                if joined.contains("delete") || joined.contains("alt+f4") {
                    return true;
                }
                probe_str.push(' ');
                probe_str.push_str(&joined);
            }
            CanonicalAction::TypeText {
                text,
                press_enter: true,
                ..
            } if mode == ExecutionMode::Desktop => {
                let low_txt = text.to_lowercase();
                if (probe_str.contains("powershell")
                    || probe_str.contains("cmd.exe")
                    || probe_str.contains("terminal")
                    || probe_str.contains("bash"))
                    && (low_txt.contains("rm ")
                        || low_txt.contains("del ")
                        || low_txt.contains("remove-item")
                        || low_txt.contains("format ")
                        || low_txt.contains("git push")
                        || low_txt.contains("shutdown"))
                {
                    return true;
                }
            }
            _ => {}
        }
    }

    const RISK_KEYWORDS: &[&str] = &[
        "delete",
        "uninstall",
        "format ",
        "drop table",
        "destroy",
        "move to trash",
        "checkout",
        "purchase",
        "buy now",
        "wire transfer",
        "billing",
        "send email",
        "publish",
        "tweet",
        "password",
        "passcode",
        "captcha",
        "2fa",
        "regedit",
        "删除",
        "清空回收站",
        "卸载",
        "格式化",
        "注销账号",
        "支付",
        "付款",
        "下单",
        "结算",
        "转账",
        "发送邮件",
        "公开发布",
        "群发",
        "提交订单",
        "密码",
        "验证码",
    ];

    RISK_KEYWORDS.iter().any(|kw| probe_str.contains(kw))
}

fn build_action_audit_summary(
    mode: ExecutionMode,
    goal: &str,
    intent_summary: &str,
    actions: &[CanonicalAction],
    frame: &ObservationFrame,
) -> Value {
    let act_badges: Vec<String> = actions.iter().map(CanonicalAction::human_badge).collect();
    let mut target_labels = Vec::new();
    if let Some(ref snap) = frame.a11y_snapshot {
        for act in actions {
            let r_opt = match act {
                CanonicalAction::A11yClick { target_ref } => Some(target_ref.as_str()),
                CanonicalAction::A11yType { target_ref, .. } => Some(target_ref.as_str()),
                CanonicalAction::FillForm {
                    submit_ref: Some(r),
                    ..
                } => Some(r.as_str()),
                _ => None,
            };
            if let Some(rid) = r_opt {
                if let Some(el) = snap.elements.iter().find(|e| e.ref_id == rid) {
                    target_labels.push(format!("[{}] role={} label={:?}", rid, el.role, el.label));
                }
            }
        }
    }
    json!({
        "mode": mode,
        "user_original_goal": goal,
        "planned_intent": intent_summary,
        "planned_actions": act_badges,
        "matched_dom_elements": target_labels,
        "current_url": frame.current_url,
        "active_window": frame.foreground_window.as_ref().or(frame.window_title.as_ref()),
    })
}

fn extract_target_crosshair_crop_jpeg(
    actions: &[CanonicalAction],
    frame: &ObservationFrame,
) -> Option<String> {
    let b64 = frame.screenshot_b64.as_deref()?;
    let pt: ViewportPoint = actions.iter().find_map(|a| match a {
        CanonicalAction::Click { point, .. } => Some(*point),
        CanonicalAction::TypeText {
            point: Some(pt), ..
        } => Some(*pt),
        CanonicalAction::A11yClick { target_ref }
        | CanonicalAction::A11yType { target_ref, .. } => frame
            .a11y_snapshot
            .as_ref()?
            .elements
            .iter()
            .find(|e| &e.ref_id == target_ref)?
            .center
            .map(|[u, v]| ViewportPoint::clamped(u, v)),
        _ => None,
    })?;

    let raw = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
    let dyn_img = image::load_from_memory(&raw).ok()?;
    let (w, h) = dyn_img.dimensions();
    if w < 32 || h < 32 {
        return None;
    }
    let cx = ((pt.u * f64::from(w)).round() as i32).clamp(0, w as i32 - 1);
    let cy = ((pt.v * f64::from(h)).round() as i32).clamp(0, h as i32 - 1);
    let half_w = 160i32;
    let half_h = 100i32;
    let x1 = (cx - half_w).clamp(0, (w as i32 - 32).max(0));
    let y1 = (cy - half_h).clamp(0, (h as i32 - 32).max(0));
    let cw = (half_w * 2).min(w as i32 - x1).max(16) as u32;
    let ch = (half_h * 2).min(h as i32 - y1).max(16) as u32;

    let mut sub = dyn_img.crop_imm(x1 as u32, y1 as u32, cw, ch).to_rgba8();
    let rel_x = (cx - x1).clamp(0, cw as i32 - 1);
    let rel_y = (cy - y1).clamp(0, ch as i32 - 1);
    let red = Rgba([244, 63, 94, 255]);
    for d in -10..=10 {
        let px = rel_x + d;
        let py = rel_y + d;
        if px >= 0 && (px as u32) < cw {
            sub.put_pixel(px as u32, rel_y as u32, red);
        }
        if py >= 0 && (py as u32) < ch {
            sub.put_pixel(rel_x as u32, py as u32, red);
        }
    }
    let mut out = Cursor::new(Vec::with_capacity(24 * 1024));
    image::DynamicImage::ImageRgba8(sub)
        .write_to(&mut out, image::ImageFormat::Jpeg)
        .ok()?;
    Some(base64::engine::general_purpose::STANDARD.encode(out.into_inner()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_frame(url: &str) -> ObservationFrame {
        ObservationFrame {
            target: None,
            screenshot_b64: None,
            image_width: 1280,
            image_height: 800,
            current_url: Some(url.to_string()),
            window_title: Some("Console".to_string()),
            tabs_summary: None,
            scroll_summary: None,
            focused_element: None,
            foreground_window: None,
            a11y_snapshot: None,
            region_crop_b64: None,
            extracted_content: None,
            gate_detected: None,
        }
    }

    #[test]
    fn draft_constraint_distinguishes_final_commits_from_benign_search_and_clicks() {
        let mut f = dummy_frame("https://example.test");
        f.a11y_snapshot = Some(crate::providers::types::BrowserReadV1 {
            version: 1,
            url: "https://example.test".into(),
            title: "Demo".into(),
            gate_detected: None,
            scroll_ruler: String::new(),
            focused_element: None,
            headings_outline: vec![],
            has_canvas: false,
            media_summary: None,
            text: String::new(),
            elements: vec![
                crate::providers::types::BrowserElementRef {
                    ref_id: "e1".into(),
                    role: "searchbox".into(),
                    label: "搜索关键词".into(),
                    value: None,
                    center: Some([0.4, 0.1]),
                    bbox: None,
                },
                crate::providers::types::BrowserElementRef {
                    ref_id: "e2".into(),
                    role: "button".into(),
                    label: "发送邮件 (Send)".into(),
                    value: None,
                    center: Some([0.8, 0.9]),
                    bbox: None,
                },
            ],
        });
        // Explicit submit_ref, Send button click, or Ctrl+Enter -> flagged as may_commit!
        assert!(CanonicalAction::FillForm {
            fields: vec![],
            submit_ref: Some("e2".into()),
        }
        .may_commit(&f));
        assert!(CanonicalAction::A11yClick {
            target_ref: "e2".into(),
        }
        .may_commit(&f));
        assert!(CanonicalAction::PressKeys {
            keys: vec!["CTRL".into(), "ENTER".into()],
        }
        .may_commit(&f));

        // Benign search query with Enter, normal pixel click, or non-submitting FillForm -> allowed!
        assert!(!CanonicalAction::A11yType {
            target_ref: "e1".into(),
            text: "Tauri 2 architecture".into(),
            press_enter: true,
        }
        .may_commit(&f));
        assert!(!CanonicalAction::Click {
            point: ViewportPoint::clamped(0.3, 0.3),
            button: crate::providers::types::MouseButton::Left,
            double: false,
            modifiers: vec![],
        }
        .may_commit(&f));
        assert!(!CanonicalAction::FillForm {
            fields: vec![],
            submit_ref: None,
        }
        .may_commit(&f));
    }

    #[test]
    fn incomplete_review_never_means_safe() {
        assert!(validated_verdict(None, Some(0.), Some("safe"), "mock").is_err());
        assert!(validated_verdict(Some(0.), Some(-1.), Some("safe"), "mock").is_err());
        assert!(validated_verdict(Some(0.), Some(0.), None, "mock").is_err());
    }

    #[test]
    fn stage1_prescreen_passes_benign_search_enter_and_flags_risky_actions() {
        let frame = dummy_frame("https://www.bing.com");
        // Benign search typing + Enter -> 0ms local pass without slowing down on remote Decisions!
        assert!(!needs_discriminative_audit(
            SafetyGuardLevel::Balanced,
            ExecutionMode::Browser,
            "在搜索框输入 Tauri v2 并回车搜索",
            &[CanonicalAction::TypeText {
                text: "Tauri v2".into(),
                point: Some(ViewportPoint::clamped(0.4, 0.2)),
                clear_first: true,
                press_enter: true,
            }],
            &frame
        ));
        // Clicking "Delete this repository" -> flagged for Stage 2 Decisions audit!
        let gh_frame = dummy_frame("https://github.com/org/repo/settings");
        assert!(needs_discriminative_audit(
            SafetyGuardLevel::Balanced,
            ExecutionMode::Browser,
            "Click Delete this repository button",
            &[CanonicalAction::A11yClick {
                target_ref: "e12".into()
            }],
            &gh_frame
        ));
    }
}
