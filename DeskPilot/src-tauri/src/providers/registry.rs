use super::types::EngineId;
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct ModelCatalogEntry {
    pub id: &'static str,
    pub engine: EngineId,
    pub label: &'static str,
    pub price_hint: &'static str,
    pub supports_pixel_cua: bool,
    pub supports_browser_a11y: bool,
    pub recommended_role: &'static str,
    pub is_default_for_engine: bool,
}

pub fn is_auto_model(model_id: &str) -> bool {
    model_id.trim().eq_ignore_ascii_case("auto")
}

/// Central declarative model & engine registry (updated for late-Dec 2026 OpenAI & Google baselines).
pub fn model_catalog() -> Vec<ModelCatalogEntry> {
    vec![
        ModelCatalogEntry {
            id: "auto",
            engine: EngineId::OpenAi,
            label: "Auto (全过程智能巡航)",
            price_hint: "起步分诊 · 锁缓存变参 · 碰壁升档",
            supports_pixel_cua: true,
            supports_browser_a11y: true,
            recommended_role: "推荐默认：按页面/窗口特征起步选档，巡航期保 90%+ 缓存动态加深，连续卡顿自动跨模救援",
            is_default_for_engine: false,
        },
        ModelCatalogEntry {
            id: "gpt-6.1-terra",
            engine: EngineId::OpenAi,
            label: "GPT-6.1 Terra (Skydive 主力)",
            price_hint: "$1.0 / $5.0 per 1M",
            supports_pixel_cua: true,
            supports_browser_a11y: true,
            recommended_role: "OpenAI 固定档首选：批量连续动作与视觉点击性价比最优",
            is_default_for_engine: true,
        },
        ModelCatalogEntry {
            id: "gpt-6.2-sol",
            engine: EngineId::OpenAi,
            label: "GPT-6.2 Sol (高精复杂 GUI)",
            price_hint: "$2.0 / $10.0 per 1M",
            supports_pixel_cua: true,
            supports_browser_a11y: true,
            recommended_role: "密集桌面软件菜单、细小控件与多窗口跨应用切换",
            is_default_for_engine: false,
        },
        ModelCatalogEntry {
            id: "gpt-6.3-astra",
            engine: EngineId::OpenAi,
            label: "GPT-6.3 Astra (音视频与疑难顶配)",
            price_hint: "$8.0 / $40.0 (缓存 $0.40)",
            supports_pixel_cua: true,
            supports_browser_a11y: true,
            recommended_role: "复杂动态排障、免转写 input_audio 声学理解与零上传 video_read 渐进审片/轨迹复盘",
            is_default_for_engine: false,
        },
        ModelCatalogEntry {
            id: "gpt-6-luna",
            engine: EngineId::OpenAi,
            label: "GPT-6 Luna (极速超低成本)",
            price_hint: "$0.10 / $0.50 per 1M",
            supports_pixel_cua: true,
            supports_browser_a11y: true,
            recommended_role: "内置浏览器 A11y [ref] 语义操控、后台并发查证与标准表单厘级闭环",
            is_default_for_engine: false,
        },
        ModelCatalogEntry {
            id: "gemini-4-hydrogen",
            engine: EngineId::Gemini,
            label: "Gemini 4 Hydrogen (首轮直出主力)",
            price_hint: "Gemini 4 高速档 (75% 隐式缓存)",
            supports_pixel_cua: true,
            supports_browser_a11y: true,
            recommended_role: "Gemini 默认首选：0..1000 坐标首轮直出动作 + 原生 intent 气泡 + 防截图注入",
            is_default_for_engine: true,
        },
        ModelCatalogEntry {
            id: "gemini-4-neon",
            engine: EngineId::Gemini,
            label: "Gemini 4 Neon (深度跨应用 GUI)",
            price_hint: "Gemini 4 增强推理档",
            supports_pixel_cua: true,
            supports_browser_a11y: true,
            recommended_role: "复杂跨软件桌面流程与疑难弹窗排障",
            is_default_for_engine: false,
        },
    ]
}

pub fn resolve_engine_for_model(model_id: &str) -> EngineId {
    if model_id.starts_with("gemini") {
        EngineId::Gemini
    } else {
        EngineId::OpenAi
    }
}
