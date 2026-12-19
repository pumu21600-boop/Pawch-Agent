//! 供应商预设 —— 数据驱动（总架构 §8/§16：数据驱动不焊死在 Rust 里）
//!
//! 预设清单在仓库根目录 `providers.json`，启动时加载。
//! 每个预设带默认 base_url 与默认模型（不带模型清单，模型靠渠道 GET /models 实时获取），
//! 以及可选的 `thinking_format` 覆盖（六态词表，含 None，见 `compat::ThinkingFormat`）。
//! 思考参数的组装不再按预设字段逐个开关：`format_override` 优先级最高，
//! 默认分支下 `provider_id` 优先于域名探测（详见 `compat::resolve_with_protocol`）。

use std::{path::Path, sync::OnceLock};

use anyhow::{Context, anyhow};
use serde::Deserialize;

use super::compat::ThinkingFormat;

#[derive(Debug, Clone, Deserialize)]
pub struct ProviderPreset {
    pub id: String,
    pub name: String,
    pub default_base_url: String,
    pub default_model: String,
    /// 思考参数形态覆盖（词表：none/openai/deepseek/zai/qwen/qwen-chat-template）。
    /// None=交给端点探测（官方域名都能认出；custom 中转认不出时按 openai 格式）。
    #[serde(default)]
    pub thinking_format: Option<ThinkingFormat>,
    /// 本渠道 key 可空（本地推理服务：Ollama/LM Studio/MNN/llama.cpp/自定义）
    #[serde(default)]
    pub key_optional: bool,
}

#[derive(Debug, Deserialize)]
struct ProvidersFile {
    providers: Vec<ProviderPreset>,
}

static REGISTRY: OnceLock<Vec<ProviderPreset>> = OnceLock::new();

/// 启动时调用一次：从 providers.json 加载预设。
pub fn init(path: &Path) -> anyhow::Result<()> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("读 providers.json 失败: {}", path.display()))?;
    let file: ProvidersFile = serde_json::from_str(&text).context("解析 providers.json 失败")?;
    if file.providers.is_empty() {
        return Err(anyhow!("providers.json 没有任何供应商"));
    }
    let _ = REGISTRY.set(file.providers);
    Ok(())
}

pub fn list() -> &'static [ProviderPreset] {
    REGISTRY.get().map(|v| v.as_slice()).unwrap_or(&[])
}

pub fn find(id: &str) -> Option<&'static ProviderPreset> {
    list().iter().find(|p| p.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load_test() -> Vec<ProviderPreset> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("providers.json");
        let text = std::fs::read_to_string(path).unwrap();
        serde_json::from_str::<ProvidersFile>(&text)
            .unwrap()
            .providers
    }

    #[test]
    fn presets_parse_with_thinking_format() {
        let ps = load_test();
        // 预设共 5 个：自定义（openai_compat）/ DeepSeek / StepFun / GLM / Google Gemini（2026-11-11：
        // 「OpenAI 兼容」与「Anthropic 兼容」合并为「自定义供应商」，协议交给「API 格式」四选）。
        // 被移除的旧预设 id（anthropic 等）的契约知识保留在 compat 端点探测里，老渠道照常工作。
        // 协议不再由预设决定：配置里另有显式 protocol 字段（openai/anthropic/responses/gemini）。
        assert_eq!(ps.len(), 5, "预设应是五个，实际 {}", ps.len());
        for id in [
            "openai_compat",
            "deepseek",
            "stepfun",
            "zhipu",
            "google_gemini",
        ] {
            assert!(ps.iter().any(|p| p.id == id), "缺预设 {id}");
        }
        // 自定义（原 OpenAI 兼容）key 可空（覆盖本地推理服务等无 key 场景），其余必填
        assert!(
            ps.iter()
                .find(|p| p.id == "openai_compat")
                .unwrap()
                .key_optional
        );
        for required in ["deepseek", "stepfun", "zhipu", "google_gemini"] {
            assert!(
                !ps.iter().find(|p| p.id == required).unwrap().key_optional,
                "{required} 应 key 必填"
            );
        }
        // 全部不写 thinking_format 覆盖：思考形态交给端点探测/协议维度判定
        for p in &ps {
            assert_eq!(p.thinking_format, None, "{} 官方域名可探测，不写覆盖", p.id);
        }
    }

    #[test]
    fn old_format_without_optional_fields_still_parses() {
        let text = r#"{"providers":[{"id":"x","name":"X","default_base_url":"http://a","default_model":"m"}]}"#;
        let file: ProvidersFile = serde_json::from_str(text).unwrap();
        let p = &file.providers[0];
        assert_eq!(p.thinking_format, None);
        assert!(!p.key_optional);
    }
}
