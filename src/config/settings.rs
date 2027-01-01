//! 用户设置持久化 —— settings.json（工程根目录）
//!
//! 架构设计（彻底重构）：
//! 1. **单一真理源**：废除顶层冗余镜像字段与位置元组手抄；每套配置独立自治。
//! 2. **Config 为一等实体**：包含渠道信息、模型选择、DPAPI 专属密钥、采样与思考参数、模型多模态能力标记。
//! 3. **RolesSettings 角色路由**：支持摘要、嵌入、多模态视觉/视频/音频、子代理、预算降级及降级链路由（无 primary/title 字段）。
//! 4. **DPAPI 密钥隔离**：按配置独立加密保存（CryptProtectData），不入日志、不出内存。
//!
//! ## 配置面地图（收敛：三类五面，写入口各一）
//!
//! | 面 | 性质 | 写入口（grep 实证唯一） |
//! |----|------|------------------------|
//! | `config.toml` | 默认配置与运行时项 | 支持 `set_config_key*` 运行时写回（启动读入 + 面板改参写回） |
//! | `providers.json` | 预设目录（随包只读） | 无运行时写（`gateway::providers::init` 一次性读入） |
//! | `settings.json` | **唯一运行时用户配置** | `crate::storage::write_settings`（存储一门，原子写 + 审计）|
//! | `mcp_tokens.json` | 运行时状态·机密（DPAPI 逐条加密）| `crate::mcp::oauth` 内部原子写（独立国自持）|
//! | `plugin_data/` | 运行时状态·插件命名空间 KV | `crate::storage::plugin_write_at` / `plugin_delete_at`（键名白名单） |
//!
//! 旧字段名兼容（起）：serde alias 垫片退役，统一走 `parse_settings` →
//! `migrate_legacy_field_names` 单一迁移入口（纯函数、带单测；未来改名只追加一行）。

use std::collections::BTreeMap;

use anyhow::anyhow;
use base64::Engine;
use serde::{Deserialize, Serialize};
#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    },
};

use crate::gateway::providers;

const ENTROPY: &[u8] = b"agent-gateway-settings-v1";

/// 模型能力标记（：支持工具调用、图片解析、视频解析、音频解析）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
pub struct ModelCapabilities {
    #[serde(default = "default_true")]
    pub tools: bool,
    #[serde(default)]
    pub vision: bool,
    #[serde(default)]
    pub video: bool,
    #[serde(default)]
    pub audio: bool,
}

fn default_true() -> bool {
    true
}

impl Default for ModelCapabilities {
    fn default() -> Self {
        Self {
            tools: true,
            vision: false,
            video: false,
            audio: false,
        }
    }
}

/// 单个模型的参数覆盖（「同渠道不同模型各自调参」）。
/// 全部 Option：None = 回落配置级字段（渠道默认更远）；capabilities 为 Some
/// 时整体覆盖（「这个模型不支持音频」是明确声明，不做字段级回落）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, ts_rs::TS)]
pub struct ModelParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(type = "number | null")]
    pub context_length: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(type = "number | null")]
    pub max_output_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f64>,
    /// 思考开关/档位（同 Config.thinking）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_style: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<ModelCapabilities>,
}

// 按模型名「智能推导」能力的机制整体退役——聚合渠道上模型名与真实能力
// 对不上（统计不过来），预测错的徽章/门控比没有更糟。能力一律以用户手动勾选为准：
// 新建/迁移配置用 Default（tools 开、其余关，user_set=false），媒体门控只认勾选值。

/// 角色路由配置（支持摘要、嵌入、多模态视觉/视频/音频、子代理、预算降级及降级链路由，无 primary/title 字段）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
pub struct RolesSettings {
    /// 滚动摘要专用配置名或 id（未设回落主力渠道）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// 视觉/图片理解专用配置名或 id（多模态旁路代理）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vision: Option<String>,
    /// 视频理解专用配置名或 id（多模态旁路代理）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video: Option<String>,
    /// 音频理解专用配置名或 id（多模态旁路代理）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<String>,
    /// 向量嵌入专用配置名或 id（记忆库语义检索；未设时用本地哈希向量，不用主渠道兜底）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedding: Option<String>,
    /// 预算降级渠道——单任务累计 token 超 [hooks] budget_tokens 后，剩余步骤改走它
    /// （B3 解析链：settings.roles.budget > config.toml [roles].budget > 不降级）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget: Option<String>,
    /// 子代理专用渠道（B3 解析链：settings.roles.subagent > config.toml [roles].subagent
    /// > 回落主渠道；派发时的请求级 model 覆盖优先于此）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent: Option<String>,
    /// 子代理默认派发模型：parent=跟随父对话（默认，用父任务
    /// 当前轮正在跑的渠道/模型）、custom=用下方 subagent 专用配置。
    /// 派发时的显式 model 参数永远优先。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent_mode: Option<String>,
}

/// 内置功能开关（插件页「内置」组的可开关功能行）。缺省值见各字段（如 `cancel_on_disconnect` 默认 false，其余多为 true）——旧 settings.json
/// 无此字段时按默认值兜底；关掉的语义见各字段注释（全部复用现成的退化路径）。
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
pub struct FeatureSettings {
    /// 功能桥接（原「角色分工」渠道路由）：关 = 摘要/嵌入/多模态/子代理/预算降级
    /// 全部回主渠道或默认退化（config.toml [roles] 一并不再生效）
    #[serde(default = "default_true")]
    pub roles: bool,
    /// 界面微调（引擎 + 手写 CSS）：关 = 收起工具入口，已调好的样式继续生效
    #[serde(default = "default_true")]
    pub css_tool: bool,
    /// 记忆库入口（可视化/检索）：关 = 只藏入口，记忆功能本体不受影响
    #[serde(default = "default_true")]
    pub galaxy: bool,
    /// SSE 断线即取消本轮任务（审计 07）：关（默认）= 任务在后台跑完，刷新页面能接着聊；
    /// 开 = 检测到连接断开就取消本轮，不再继续烧 token
    #[serde(default)]
    pub cancel_on_disconnect: bool,
    /// 允许Pawch调整自身界面和设置（2026-10-03 定为 B）：关 = agent 所有「改自身」动作（设置/渠道/
    /// 插件技能启停/定时任务/会话管理/面板）一律拒绝并引导用户到插件页打开；
    /// 开 = 按当前审批档位放行（红线仍必问）。只读不闸。
    /// 默认开——与插件行「装着即启用」一致（行开关是唯一真相，toggle 会同步写这里）。
    #[serde(default = "default_true")]
    pub self_mod: bool,
    /// 电脑操作总闸：关 = computer 工具下架（模型看不到、
    /// 硬调用也拒绝），面板「查看屏幕」入口同步收起；开 = 按审批档位正常用。
    #[serde(default = "default_true")]
    pub computer: bool,
}

impl Default for FeatureSettings {
    fn default() -> Self {
        Self {
            roles: true,
            css_tool: true,
            galaxy: true,
            cancel_on_disconnect: false,
            self_mod: true,
            computer: true,
        }
    }
}

impl FeatureSettings {
    /// 按键读开关（键名不认识返回 None）。界面要显示「这个功能现在到底是开还是关」
    /// 只能读这里——插件行的 enabled 只是停用名单，不代表功能状态
    /// （2026-11-01 真机实测：断线取消界面开关亮着，features 里却是 false）。
    pub fn get(&self, key: &str) -> Option<bool> {
        match key {
            "roles" => Some(self.roles),
            "css_tool" => Some(self.css_tool),
            "galaxy" => Some(self.galaxy),
            "cancel_on_disconnect" => Some(self.cancel_on_disconnect),
            "self_mod" => Some(self.self_mod),
            "computer" => Some(self.computer),
            _ => None,
        }
    }

    /// 按键写开关。键名不在 `crate::plugin::ui::FEATURE_KEYS` 里 = 编程错误：
    /// serde 对未知字段静默丢弃，那种「开关写了却没生效」比报错更难查，所以显式报错。
    pub fn set(&mut self, key: &str, value: bool) -> Result<(), String> {
        match key {
            "roles" => self.roles = value,
            "css_tool" => self.css_tool = value,
            "galaxy" => self.galaxy = value,
            "cancel_on_disconnect" => self.cancel_on_disconnect = value,
            "self_mod" => self.self_mod = value,
            "computer" => self.computer = value,
            other => {
                return Err(format!(
                    "未知功能键 {other}（可选：{}）",
                    crate::plugin::ui::FEATURE_KEYS.join(" / ")
                ));
            }
        }
        Ok(())
    }
}

/// 安卓模拟器（内置插件「安卓」）配置。SDK 路径显式配置是硬要求：GB 级工具链
/// 不许落工作区（2026-11-21 实锤装一次 SDK 刷爆 git/产物面板）。空 = 按
/// PAWCH_AGENT_ANDROID_SDK / ANDROID_SDK_ROOT / ANDROID_HOME / 常见路径找。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AndroidSettings {
    /// Android SDK 根目录（含 platform-tools/adb.exe 与 emulator/emulator.exe）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sdk_path: Option<String>,
    /// 默认 AVD 名；空 = 取列表最后一个（avdmanager 建的最新）或第一个可用
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avd: Option<String>,
    /// gRPC 控制端口（EmulatorController；只连环回）。0 = 默认 8554
    #[serde(default)]
    pub grpc_port: u16,
    /// 无窗口启动（画面走 gRPC 帧流，面板内嵌）。false = 有头窗口
    #[serde(default = "default_android_no_window")]
    pub no_window: bool,
    /// 模拟器内存 MB（0 = 默认 2048）
    #[serde(default)]
    pub memory_mb: u32,
    /// 模拟器 CPU 核数（0 = 默认 2）
    #[serde(default)]
    pub cores: u32,
    /// GPU 渲染后端："host"（默认，真 GPU 卸载；2026-11-23 实测渲染负载 CPU 15s→3.8s/8s）
    /// 或 "swiftshader_indirect"（软件渲染；显卡驱动异常时用它，视频/动画 CPU 会打满）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu: Option<String>,
}

impl Default for AndroidSettings {
    fn default() -> Self {
        Self {
            sdk_path: None,
            avd: None,
            grpc_port: 8554,
            no_window: true,
            memory_mb: 2048,
            cores: 2,
            gpu: None,
        }
    }
}

fn default_android_no_window() -> bool {
    true
}

impl AndroidSettings {
    /// 归一化：0 值回落默认（旧 settings.json 里 grpc_port/memory_mb/cores 缺省是 0）
    pub fn port(&self) -> u16 {
        if self.grpc_port == 0 {
            8554
        } else {
            self.grpc_port
        }
    }
    pub fn mem(&self) -> u32 {
        if self.memory_mb == 0 {
            2048
        } else {
            self.memory_mb
        }
    }
    pub fn cpu(&self) -> u32 {
        if self.cores == 0 { 2 } else { self.cores }
    }
    /// GPU 渲染后端（emulator -gpu 的值）。host = 真机 GPU 卸载；显卡驱动异常可切
    /// swiftshader_indirect（纯软件渲染，视频/动画 CPU 直接打满——2026-11-23 实测）。
    pub fn gpu_mode(&self) -> &'static str {
        match self.gpu.as_deref().map(str::trim) {
            Some("swiftshader_indirect") | Some("swiftshader") => "swiftshader_indirect",
            _ => "host",
        }
    }
}

/// 成本台账设置（插件化后由「使用统计」插件的价格设置页维护）。
/// 单价一律以**美元 / 1M tokens** 规范存储（台账与硬闸的口径）；界面按 `currency` 显示，
/// 人民币值按 `usd_cny_rate` 折算——切币种只换展示，不动历史账。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CostSettings {
    /// 展示币种："USD"（默认）| "CNY"
    #[serde(default = "default_currency")]
    pub currency: String,
    /// 汇率：1 USD = N CNY（人民币展示与录入折算用；填 0 或负值按 1 处理）
    #[serde(default = "default_usd_cny_rate")]
    pub usd_cny_rate: f64,
    /// 价格表：一行 = 一个「供应商 host + 模型 id」的三个单价（美元 / 1M tokens）。
    /// host 或 model 可为 `*` = 通配兜底（精确匹配优先于通配）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prices: Vec<ModelPrice>,
}

fn default_currency() -> String {
    "USD".to_string()
}
fn default_usd_cny_rate() -> f64 {
    7.2
}

/// 一条模型价格（美元 / 1M tokens）。`provider` 记渠道 base_url 的 host——
/// **同模型 id 不同供应商是两行**，靠 host 区分，绝不只看模型名。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelPrice {
    /// 渠道 host（如 api.deepseek.com；`*` = 任意供应商的通配兜底）
    pub provider: String,
    /// 模型 id（如 deepseek-chat；`*` = 该供应商下任意模型的兜底）
    pub model: String,
    /// 输入单价（未命中缓存部分）
    pub prompt: f64,
    /// 缓存命中输入单价
    #[serde(default)]
    pub cached: f64,
    /// 输出单价
    #[serde(default)]
    pub completion: f64,
}

/// 一套配置（渠道信息 + 模型 + 本配置专属 key + 协议形态与采样参数 + 能力标记）。
///
/// B1 清除语义（固化，前后端任何一方改动必须对照本条）：
/// `0`=清除长度类（context_length/max_output_tokens）；负数=清除采样类（temperature/top_p）；
/// 空串/auto=清除思考类（thinking/thinking_style）；clear_key=true=清 key。
/// 「思考档位被吞」事故即源于此约定未成文。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Config {
    pub id: String,
    /// 用户起的名字；空则自动补「配置 N」
    #[serde(default)]
    pub name: String,
    pub provider_id: String,
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub models: Vec<String>,
    /// 本配置专属 key（DPAPI 密文 base64）；同地址的不同配置各有各的 key
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_cipher: Option<String>,
    /// 该配置模型的上下文长度（tokens）；影响圆环预算，未设走全局 [context].budget_tokens
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_length: Option<u64>,
    /// 该配置模型的最大输出长度（tokens）；随请求作为 max_tokens 发给渠道
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u64>,
    /// 采样参数：None=不发字段走渠道默认
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f64>,
    /// 思考开关/档位："on"/"off"/low/medium/high/xhigh/max/minimal；None=渠道默认
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<String>,
    /// 思考/协议规范形态覆盖（思考形态词表，只增不改名——B4 固化）：
    /// 空=auto 端点探测；none/openai/deepseek/zai/qwen/qwen-chat-template；
    /// 旧值（thinking_object/reasoning_effort/enable_thinking*）自动映射。
    /// 新形态入词表必须附真实渠道冒烟记录。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_style: Option<String>,
    /// 传输协议锁定（「API 格式」四选）：openai=Chat Completions、
    /// anthropic=Anthropic Messages、responses=OpenAI Responses、gemini=Google Gemini；空=旧档未设置，
    /// 按端点特征推初值（anthropic 预设/官方域//anthropic 挂载 → Messages，generativelanguage.googleapis.com 非 /openai → Gemini，其余 →
    /// Completions）。UI 只有四项，没有「自动」档；预设不背协议的账。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol: Option<String>,
    /// 「自动补后缀」勾选框（默认勾选）：勾=按惯例补 /v1/messages、/chat/completions、
    /// /v1/responses 或 Gemini 端点后缀；不勾=Base URL 即最终地址，原样直发一个字符不加。
    #[serde(default = "default_true")]
    pub auto_suffix: bool,
    /// 模型能力标记（工具调用/图片/视频/音频解析）
    #[serde(default)]
    pub capabilities: ModelCapabilities,
    /// 每个模型各自的参数覆盖（键 = 模型 id）；没配的模型回落到上面的配置级字段。
    /// 这样同一渠道下可以「文本模型不勾音视频、omni 模型勾音频」并存。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub model_params: BTreeMap<String, ModelParams>,
    /// 历史保留字段（能力标记所有权）：按模型名智能推导机制已退役（见上方说明），
    /// 现能力一律以用户手动勾选为准，不再触发自动推导覆盖。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub capabilities_user_set: bool,
}

impl Config {
    /// 「API 格式」四选的生效值：显式指定优先；旧档未设置时按端点特征推初值
    /// （provider_id=anthropic、官方域或 /anthropic 挂载 → Messages，generativelanguage.googleapis.com 非 /openai → Gemini，其余 →
    /// Completions）。推导只服务旧档迁移/新档初值，UI 没有「自动」档。
    pub fn effective_protocol(&self) -> crate::gateway::Protocol {
        use crate::gateway::Protocol;
        match self.protocol.as_deref() {
            Some("anthropic") => Protocol::AnthropicMessages,
            Some("responses") => Protocol::OpenAiResponses,
            Some("openai") => Protocol::OpenAiCompletions,
            Some("gemini") | Some("google") | Some("google-gemini") => Protocol::GoogleGemini,
            _ => {
                let eff = self.effective_base_url();
                let leff = eff.to_ascii_lowercase();
                if crate::gateway::anthropic::is_anthropic_endpoint(
                    Some(&self.provider_id),
                    Some(&eff),
                ) {
                    Protocol::AnthropicMessages
                } else if leff.contains("generativelanguage.googleapis.com")
                    && !leff.contains("/openai")
                {
                    Protocol::GoogleGemini
                } else {
                    Protocol::OpenAiCompletions
                }
            }
        }
    }

    /// 生效的 base_url：自定义 > 预设默认
    pub fn effective_base_url(&self) -> String {
        if !self.base_url.trim().is_empty() {
            self.base_url.trim().to_string()
        } else {
            providers::find(&self.provider_id)
                .map(|p| p.default_base_url.clone())
                .unwrap_or_default()
        }
    }

    /// 生效的模型：已选 > 勾选列表的第一个 > 预设默认
    pub fn effective_model(&self) -> String {
        if !self.model.trim().is_empty() {
            self.model.trim().to_string()
        } else if let Some(first) = self.models.first() {
            first.clone()
        } else {
            providers::find(&self.provider_id)
                .map(|p| p.default_model.clone())
                .unwrap_or_default()
        }
    }

    /// 是否已保存 key
    #[allow(dead_code)]
    pub fn has_key(&self) -> bool {
        self.key_cipher.is_some()
    }

    /// 指定模型生效的参数：模型级覆盖 > 配置级回落。
    /// `model` 为空时按 effective_model 取。
    pub fn params_for(&self, model: &str) -> ModelParams {
        let m = if model.trim().is_empty() {
            self.effective_model()
        } else {
            model.trim().to_string()
        };
        let over = self.model_params.get(&m);
        ModelParams {
            context_length: over.and_then(|p| p.context_length).or(self.context_length),
            max_output_tokens: over
                .and_then(|p| p.max_output_tokens)
                .or(self.max_output_tokens),
            temperature: over.and_then(|p| p.temperature).or(self.temperature),
            top_p: over.and_then(|p| p.top_p).or(self.top_p),
            thinking: over
                .and_then(|p| p.thinking.clone())
                .or_else(|| self.thinking.clone()),
            thinking_style: over
                .and_then(|p| p.thinking_style.clone())
                .or_else(|| self.thinking_style.clone()),
            capabilities: over
                .and_then(|p| p.capabilities.clone())
                .or_else(|| Some(self.capabilities.clone())),
        }
    }

    /// 指定模型的能力标记：模型级 > 配置级。
    pub fn caps_for(&self, model: &str) -> ModelCapabilities {
        self.params_for(model)
            .capabilities
            .unwrap_or_else(|| self.capabilities.clone())
    }

    /// key 的尾 4 位提示
    #[allow(dead_code)]
    pub fn key_hint(&self) -> String {
        self.decrypted_key()
            .map(|k| {
                let n = k.chars().count();
                if n > 4 {
                    k.chars().skip(n - 4).collect::<String>()
                } else {
                    k
                }
            })
            .unwrap_or_default()
    }

    /// DPAPI 解密本配置专属 key（仅内存，绝不序列化、绝不出日志）。
    /// B2 key 回落链（固化）：请求显式 key > 激活配置 DPAPI key >
    /// DEEPSEEK_API_KEY 环境变量；key 永不出日志、永不出 JSONL。
    pub fn decrypted_key(&self) -> Option<String> {
        self.key_cipher.as_deref().and_then(Settings::decrypt)
    }

    /// 保存 key 到本配置
    pub fn set_key(&mut self, key: &str) -> anyhow::Result<()> {
        let cipher = Settings::protect(key)?;
        self.key_cipher = Some(cipher);
        Ok(())
    }

    /// 清除本配置的 key
    pub fn clear_key(&mut self) {
        self.key_cipher = None;
    }
}

/// 根据模型名称智能推荐官方对齐协议规范
#[allow(dead_code)]
pub fn infer_protocol_preset(model_id: &str) -> Option<&'static str> {
    let id = model_id.trim().to_lowercase();
    if id.contains("deepseek") || id.contains("r1") {
        Some("deepseek")
    } else if id.contains("qwen") || id.contains("hunyuan") {
        Some("qwen")
    } else if id.contains("glm") || id.contains("doubao") {
        Some("zai")
    } else if id.contains("gpt-5") || id.contains("o1") || id.contains("o3") || id.contains("o4") {
        Some("openai")
    } else if id.contains("claude") {
        Some("claude")
    } else if id.contains("kimi") || id.contains("moonshot") {
        Some("moonshot")
    } else {
        None
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Settings {
    /// 当前激活配置 ID（起旧字段名 `active_profile_id` 由 parse_settings 迁移收口，垫片退役）
    #[serde(default)]
    pub active_config_id: Option<String>,

    /// 配置列表（按配置独立保存 provider/base_url/model/key/参数；旧名 `profiles` 走迁移入口）
    #[serde(default)]
    pub configs: Vec<Config>,

    /// 角色路由映射（摘要/嵌入/多模态旁路/子代理/预算降级/降级链，无 primary/title 字段）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roles: Option<RolesSettings>,

    /// 工作区：agent 实际操作的项目目录（None=工程根）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,

    /// 最近用过的工作区（新→旧，最多 8 个）
    #[serde(default)]
    pub recent_workspaces: Vec<String>,

    /// DSH 式侧边栏「重命名项目」：工作区路径 → 显示名（DSH 项目别名；空串=未起名）
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub workspace_aliases: BTreeMap<String, String>,

    /// 多文件夹项目（2026-11-04，对齐 ZCode）：工作区路径 → 该项目的额外根文件夹。
    /// 额外根与主目录同权限参与文件工具/@ 引用/文件面板（绝对路径寻址）；
    /// git/产物/记忆/终端 cwd 仍只在主目录。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub workspace_folders: BTreeMap<String, Vec<String>>,

    /// MCP server 配置（stdio transport；工具以 mcp__<server>__<tool> 接入）
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mcp_servers: Vec<McpServerCfg>,

    /// 停用的插件名单（plugins/ 目录名；停用的不加载、不参与面板插槽与数据桥）。
    /// 旧字段名 `disabled_extensions` 由 parse_settings 迁移收口（垫片退役），落盘写新名。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disabled_plugins: Vec<String>,

    /// 2026-10-02：停用的技能名单（技能名；停用的不进系统提示索引与 composer 菜单）。
    /// 与 disabled_plugins 同族，skills::set_disabled 进程内副本由启动与 toggle 端点灌入。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disabled_skills: Vec<String>,

    /// 用户手动关闭的工具总名单（覆盖 18 个内置工具 + 外部 MCP/WASM 工具；
    /// 关闭时不下发 schema 并在执行入口硬拒绝，复用 features.computer 机制）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disabled_tools: Vec<String>,

    /// 成本台账：展示币种 / 汇率 / 模型价格表（美元 / 1M tokens 规范存储）
    #[serde(default)]
    pub cost: CostSettings,

    /// 内置功能开关（插件页「内置」组的功能行；缺省值见 `FeatureSettings::default`）
    #[serde(default)]
    pub features: FeatureSettings,

    /// 安卓模拟器（内置插件「安卓」）：SDK 路径/AVD/启动参数
    #[serde(default)]
    pub android: AndroidSettings,

    /// 定时任务清单（cron 唤醒无头会话；设置→定时 页签维护）
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub schedules: Vec<crate::schedule::ScheduleTask>,

    /// 完成记录里被用户 × 掉的通知 key（notice_key = ts+task_id）。
    /// notices 缓冲本身重启即失，但桌面壳重启不重建 pawch-agent.exe 服务、设置弹窗每次重开
    /// 都重建组件，× 不落盘就会「明明叉掉了又回来」（2026-10-05 真机实测）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub schedule_dismissed: Vec<String>,

    /// 上下文压缩线（% 窗口，0–100；缺省 85）。达到阈值在本轮收尾后静默压缩——
    /// 可调阈值让用户自己把控上下文节奏：日常等于不压缩，撞线才付一次压缩成本。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compact_percent: Option<u8>,

    /// 自动压缩总开关（2026-12-05）：缺省开；关 = 到线也不自动压缩（阈值仍保留）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compact_enabled: Option<bool>,

    /// ask 提问后是否一直等待（缺省 true）。false = 到 ask_timeout_secs 自动按最佳判断继续。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ask_wait_forever: Option<bool>,

    /// ask 提问超时秒数（缺省 300；仅 ask_wait_forever=false 生效）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ask_timeout_secs: Option<u64>,

    /// 浏览器空闲回收总开关（缺省 false = 不自动回收）。开着时按真实交互计时，
    /// 超过 browser_idle_reclaim_minutes 回收（面板开着但一直没操作也算空闲）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser_idle_reclaim: Option<bool>,

    /// 浏览器空闲回收分钟数（缺省 10，1–1440；仅 browser_idle_reclaim=true 生效）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser_idle_reclaim_minutes: Option<u64>,

    /// 瞬态报错/限流/5xx 自动重试次数上限（缺省 5，0–20；0 表示不重试）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_retries: Option<u32>,

    /// 子代理同时派发数量上限（0–20；0=禁止派发；未设回落 config.toml [subagent] max_concurrent）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent_max_concurrent: Option<usize>,

    /// 单个子代理最长运行时间（秒，0–86400；0=不限时）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent_timeout_secs: Option<u64>,

    // —— 历史迁移源（仅在反序列化旧版 settings.json 时读入，序列化时不写出） ——
    #[serde(default, skip_serializing)]
    pub keys: BTreeMap<String, String>,
    #[serde(default, skip_serializing)]
    pub key_cipher: Option<String>,
}

/// 进程级共享句柄：`AppState.settings` 与 agent 的 settings 工具用**同一个 Arc**，
/// 两边看到并写的是同一份状态（工具层不持 AppState，经此取；main 启动时装一次）。
static SHARED_SETTINGS: std::sync::OnceLock<std::sync::Arc<std::sync::RwLock<Settings>>> =
    std::sync::OnceLock::new();

/// main 启动时安装共享句柄（传入的 Arc 必须与 `AppState.settings` 同源）。
pub fn install_shared_settings(handle: std::sync::Arc<std::sync::RwLock<Settings>>) {
    let _ = SHARED_SETTINGS.set(handle);
}

/// 当前生效的报错自动重试上限（缺省 5，钳制在 0..=20）。
pub fn current_max_retries() -> u32 {
    SHARED_SETTINGS
        .get()
        .and_then(|h| h.read().ok().map(|s| s.max_retries.unwrap_or(5).min(20)))
        .unwrap_or(5)
}

/// 取共享设置句柄；未安装（测试/极早调用）返回 None。
pub(crate) fn shared_settings() -> Option<std::sync::Arc<std::sync::RwLock<Settings>>> {
    SHARED_SETTINGS.get().cloned()
}

/// MCP OAuth 配置（授权码 / client_credentials 两种流程）：
/// authorization_code=浏览器授权码流程（远程托管 MCP 服务登录）；
/// client_credentials=机器凭据直换 token（无浏览器）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpOAuthCfg {
    /// "authorization_code" | "client_credentials"
    #[serde(default = "default_oauth_type")]
    pub r#type: String,
    /// 预置 client_id；空=走 DCR 动态注册（授权码流程）
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub client_id: String,
    /// client_credentials 必填；授权码流程仅个别授权服务器要求
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub client_secret: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub scope: String,
    /// loopback 回调路径（默认 /callback）
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub redirect_path: String,
}

fn default_oauth_type() -> String {
    "authorization_code".to_string()
}

/// 单个 MCP server 的连接与策略配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpServerCfg {
    /// 服务名（工具名 mcp__<name>__<tool>；禁止包含 "__"）
    pub name: String,
    /// transport："stdio"（默认，本地子进程）| "http"（MCP Streamable HTTP 远端）
    #[serde(default = "default_transport")]
    pub transport: String,
    /// stdio：启动命令（如 npx / node / 绝对路径 exe）；http 时忽略
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// http：服务端点（形如 https://host/mcp）；stdio 时忽略
    #[serde(default)]
    pub url: String,
    /// http：自定义请求头（鉴权等；值只在内存与 settings.json，绝不进日志）
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    /// http：OAuth 登录配置（None=用手工 headers 或无需鉴权）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oauth: Option<McpOAuthCfg>,
    /// 启停（false 时工具不下发、不可调用）
    #[serde(default = "crate::config::settings::yes")]
    pub enabled: bool,
}
fn yes() -> bool {
    true
}
fn default_transport() -> String {
    "stdio".into()
}

/// key 存储作用域归一化：小写、去首尾空白与尾部 '/'。
pub fn normalize_base(url: &str) -> String {
    url.trim().trim_end_matches('/').to_lowercase()
}

/// 用于反序列化旧版 v0/v1 settings.json 顶层字段的过渡结构
#[derive(Debug, Deserialize)]
struct LegacyTopLevelFields {
    #[serde(default)]
    provider_id: Option<String>,
    #[serde(default)]
    base_url: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    models: Option<Vec<String>>,
    #[serde(default)]
    context_length: Option<u64>,
    #[serde(default)]
    max_output_tokens: Option<u64>,
    #[serde(default)]
    temperature: Option<f64>,
    #[serde(default)]
    top_p: Option<f64>,
    #[serde(default)]
    thinking: Option<String>,
    #[serde(default)]
    thinking_style: Option<String>,
}

impl Settings {
    /// 写功能总开关（插件开关联动用，见 server::plugins::toggle_plugin）。
    /// 未知键返回 Err（调用方落审计/报错，不静默）。
    pub fn set_feature(&mut self, key: &str, value: bool) -> Result<(), String> {
        self.features.set(key, value)
    }

    /// 读取；不存在时用 config.toml 的 gateway 节做种子。
    /// 逐级迁移：旧版单 key / keys 映射 -> configs 专属 key。
    pub fn load(seed_base_url: &str, seed_model: &str) -> Self {
        let path = Self::path();
        // 读不出 ≠ 文件不存在。文件在、但 read_to_string 失败（非 UTF-8：用户用 GBK
        // 编辑器改过；ACL 只读；瞬时共享冲突）时**绝不能**当首次启动处理——那条路
        // 会用默认设置把用户的 key 密文 / MCP servers / 定时任务整份覆盖掉（write 会
        // 成功而 read 失败，数据直接没了）。走与「解析失败」同一条兜底：坏文件先改名
        // 备份再重建默认；连改名都失败就干脆不落盘，盘上原文件原样留着。
        // （对照 session::save 的同构防线「存在却读不出就拒绝覆写」，2026-10-08 已建）
        let mut allow_save = true;
        match std::fs::read_to_string(&path) {
            Ok(text) => match settings_from_text(&text) {
                Ok(s) => {
                    // 落盘前留一份 .bak（2026-10-04 真机教训：settings.json 丢过一次
                    // 整个 mcp_servers，触发原因没定位到，先保证任何丢失可回退一份）
                    let _ = std::fs::copy(&path, path.with_extension("json.bak"));
                    // 不在启动时无条件整份 save：Settings 没有 flatten，未知/前向兼容
                    // 字段会被静默丢弃；迁移在内存里照样生效，等用户真正保存时再落盘
                    // （2026-11-02 审计）。
                    return s;
                }
                Err(e) => {
                    // 解析失败：坏文件先改名备份，绝不静默用种子覆盖用户配置
                    crate::observability::console_err(&format!(
                        "[settings] 解析失败（{e}），坏文件备份后重建默认设置"
                    ));
                    allow_save = backup_corrupt(&path);
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // 首次启动：走下方种子
            }
            Err(e) => {
                crate::observability::console_err(&format!(
                    "[settings] 读取失败（{e}），按坏文件处理：改名备份后重建默认设置"
                ));
                allow_save = backup_corrupt(&path);
            }
        }

        let mut s = Self::default();
        // 安卓模拟器默认关闭（2026-11-22 用户拍板）：模拟器/SDK 是 GB 级自备环境，
        // 没装的机器打开面板只会看到引导空态——默认关，要用的在插件页打开。
        // 只在**全新 settings.json** 时生效；老用户文件里没有这个键就尊重文件现状。
        s.disabled_plugins
            .push(crate::android::ANDROID_PLUGIN.to_string());
        let model = if seed_model.is_empty() {
            "deepseek-chat".to_string()
        } else {
            seed_model.to_string()
        };
        let cap = ModelCapabilities::default();
        s.configs.push(Config {
            id: new_config_id(),
            name: "配置 1".to_string(),
            provider_id: "deepseek".to_string(),
            base_url: seed_base_url.to_string(),
            model,
            models: Vec::new(),
            key_cipher: None,
            context_length: None,
            max_output_tokens: None,
            temperature: None,
            top_p: None,
            thinking: None,
            thinking_style: None,
            protocol: None,
            auto_suffix: true,
            capabilities: cap,
            capabilities_user_set: false,
            model_params: Default::default(),
        });
        s.ensure_active_config();
        // 坏文件没能改名备份（文件被占用/只读）时不落盘：宁可这次用默认值跑，
        // 也不要把盘上那份原文件盖掉——用户的 key 和配置还在里面。
        if allow_save {
            let _ = s.save();
        }
        s
    }

    pub fn save(&self) -> anyhow::Result<()> {
        let mut to_save = self.clone();
        to_save.encrypt_mcp_secrets();
        let json = serde_json::to_string_pretty(&to_save)?;
        // 存储一门：settings.json 落盘只走 `storage::write_settings`（原子写 + 审计
        // 都在那里面）；这里是仓内唯一调用点。
        crate::storage::write_settings(&Self::path(), &json)
    }

    /// 落盘前用 DPAPI 加密 MCP 敏感字段（env / headers / oauth.client_secret），
    /// 内存对象保持明文不变，避免明文凭据写入 settings.json。
    fn encrypt_mcp_secrets(&mut self) {
        for srv in &mut self.mcp_servers {
            for val in srv.env.values_mut() {
                *val = encrypt_mcp_secret(val);
            }
            for val in srv.headers.values_mut() {
                *val = encrypt_mcp_secret(val);
            }
            if let Some(oauth) = &mut srv.oauth {
                oauth.client_secret = encrypt_mcp_secret(&oauth.client_secret);
            }
        }
    }

    /// 读盘后还原 MCP 敏感字段：带 `dpapi:` 前缀的密文走 DPAPI 解密，旧版明文原样兼容。
    fn decrypt_mcp_secrets(&mut self) {
        for srv in &mut self.mcp_servers {
            for val in srv.env.values_mut() {
                *val = decrypt_mcp_secret(val);
            }
            for val in srv.headers.values_mut() {
                *val = decrypt_mcp_secret(val);
            }
            if let Some(oauth) = &mut srv.oauth {
                oauth.client_secret = decrypt_mcp_secret(&oauth.client_secret);
            }
        }
    }

    /// settings.json 路径（外部监听与 load 共用；暴露成 pub(crate) 供 server 的
    /// 外部改动监听轮询同一个文件，别在两处各写一份路径拼装）。
    pub fn path_pub() -> std::path::PathBuf {
        crate::config::data_root().join("settings.json")
    }

    fn path() -> std::path::PathBuf {
        crate::config::data_root().join("settings.json")
    }
    /// 迁移历史按 provider 存储的 key 到 base_url
    fn migrate_provider_keys_to_urls(&mut self) {
        let mut moved = Vec::new();
        let mut added = Vec::new();
        for (slot, cipher) in &self.keys {
            if slot.contains("://") {
                continue;
            }
            let target = self
                .configs
                .iter()
                .rev()
                .find(|p| p.provider_id == *slot)
                .map(|p| p.base_url.clone())
                .filter(|u| !u.trim().is_empty())
                .or_else(|| providers::find(slot).map(|p| p.default_base_url.clone()))
                .filter(|u| !u.trim().is_empty())
                .map(|u| normalize_base(&u));
            let Some(url) = target else { continue };
            if !self.keys.contains_key(&url) {
                added.push((url, cipher.clone()));
            }
            moved.push(slot.clone());
        }
        for slot in &moved {
            self.keys.remove(slot);
        }
        for (url, cipher) in added {
            self.keys.insert(url, cipher);
        }
    }

    /// 迁移按 base_url 存储的 key 到各配置的 key_cipher
    fn migrate_url_keys_to_configs(&mut self) {
        for c in &mut self.configs {
            if c.key_cipher.is_some() {
                continue;
            }
            let url = if !c.base_url.trim().is_empty() {
                c.base_url.clone()
            } else {
                providers::find(&c.provider_id)
                    .map(|p| p.default_base_url.clone())
                    .unwrap_or_default()
            };
            if url.trim().is_empty() {
                continue;
            }
            if let Some(cipher) = self.keys.get(&normalize_base(&url)) {
                c.key_cipher = Some(cipher.clone());
            }
        }
    }

    /// 电脑操作回到功能开关（2026-12-05 插件瘦身）：旧停用名单里的 computer
    /// 迁回 features.computer=false 并从名单移除；否则「停用了却找不到开关再打开」。
    fn migrate_computer_plugin_to_feature(&mut self) {
        if let Some(pos) = self.disabled_plugins.iter().position(|d| d == "computer") {
            self.features.computer = false;
            self.disabled_plugins.remove(pos);
        }
    }

    /// 退役内置插件（2026-12-05）：这些名字不再以插件形式存在，从停用名单清掉。
    /// browser/css_tool/roles/galaxy 无开关常驻，强制为开；self_mod/cancel_on_disconnect
    /// 的真实状态在 features 里（插件开关当时同步写过），这里只清名单不动值。
    fn migrate_retired_plugins(&mut self) {
        const RETIRED: &[&str] = &[
            "browser",
            "css-ui",
            "disconnect-cancel",
            "nebula",
            "roles",
            "selfmod",
            "trace",
            "board",
            "usage",
            "plugin-maker",
        ];
        self.disabled_plugins
            .retain(|d| !RETIRED.contains(&d.as_str()));
        self.features.roles = true;
        self.features.css_tool = true;
        self.features.galaxy = true;
    }

    /// 子代理「派发前询问」档下线：旧设置里的 `subagent_mode=ask`
    /// 一次性归回「跟随主渠道」（缺省/None），等下次保存自然落盘。
    fn migrate_subagent_ask_mode(&mut self) {
        if let Some(r) = self.roles.as_mut()
            && r.subagent_mode.as_deref() == Some("ask")
        {
            r.subagent_mode = None;
        }
    }

    /// 确保 configs 非空且有激活项；缺名的补「配置 N」。
    pub fn ensure_active_config(&mut self) {
        if self.configs.is_empty() {
            self.configs.push(Config {
                id: new_config_id(),
                name: "配置 1".to_string(),
                provider_id: "deepseek".to_string(),
                base_url: String::new(),
                model: "deepseek-chat".to_string(),
                models: Vec::new(),
                key_cipher: None,
                context_length: None,
                max_output_tokens: None,
                temperature: None,
                top_p: None,
                thinking: None,
                thinking_style: None,
                protocol: None,
                auto_suffix: true,
                capabilities: ModelCapabilities::default(),
                capabilities_user_set: false,
                model_params: Default::default(),
            });
        }
        self.assign_missing_names();
        if self
            .active_config_id
            .as_ref()
            .is_none_or(|id| !self.configs.iter().any(|c| &c.id == id))
        {
            self.active_config_id = self.configs.first().map(|c| c.id.clone());
        }
    }

    /// 给没有名字的配置按序号补名（配置 1、配置 2…跳过已占用序号）。
    fn assign_missing_names(&mut self) {
        let mut n = 1;
        let mut i = 0;
        while i < self.configs.len() {
            if self.configs[i].name.trim().is_empty() {
                while self.configs.iter().any(|o| o.name == format!("配置 {n}")) {
                    n += 1;
                }
                self.configs[i].name = format!("配置 {n}");
            }
            i += 1;
        }
    }

    /// 下一个可用「配置 N」序号。
    fn next_name_seq(&self) -> u32 {
        let mut n = 1;
        while self.configs.iter().any(|c| c.name == format!("配置 {n}")) {
            n += 1;
        }
        n
    }

    /// 改当前激活配置的名字（空名回退自动编号）。
    pub fn set_active_name(&mut self, name: &str) {
        let name = name.trim().to_string();
        let Some(id) = self.active_config_id.clone() else {
            return;
        };
        if let Some(c) = self.configs.iter_mut().find(|c| c.id == id) {
            c.name = name;
        }
        self.assign_missing_names();
    }

    /// 当前激活配置。
    pub fn active(&self) -> Option<&Config> {
        let id = self.active_config_id.as_deref()?;
        self.configs.iter().find(|c| c.id == id)
    }

    /// 当前激活配置的可变引用。
    pub fn active_mut(&mut self) -> Option<&mut Config> {
        let id = self.active_config_id.clone()?;
        self.configs.iter_mut().find(|c| c.id == id)
    }

    /// 保证返回一个可用配置引用
    pub fn active_or_default(&self) -> &Config {
        self.active()
            .or_else(|| self.configs.first())
            .expect("Settings 必须保证至少有一套配置")
    }

    /// 切换激活配置。返回是否成功。
    pub fn activate(&mut self, id: &str) -> bool {
        if self.configs.iter().any(|c| c.id == id) {
            self.active_config_id = Some(id.to_string());
            true
        } else {
            false
        }
    }

    /// 新建一套配置并激活：固定 `provider_id: "deepseek"`、`base_url: ""`，模型与 key 一律从零。
    pub fn new_config(&mut self) -> String {
        // 新建配置一律空白起步——不再继承当前配置的 provider/
        // base_url（真机实测「新建时 base url 自动填上之前选中的那个，正常应该是空的」）。
        // 两个长度参数预填合理默认（定下的数值），老配置不受影响。
        let id = new_config_id();
        let name = format!("配置 {}", self.next_name_seq());
        self.configs.push(Config {
            id: id.clone(),
            name,
            provider_id: "deepseek".to_string(),
            base_url: String::new(),
            model: String::new(),
            models: Vec::new(),
            key_cipher: None,
            context_length: Some(1_000_000),
            max_output_tokens: Some(126_000),
            temperature: None,
            top_p: None,
            thinking: None,
            thinking_style: None,
            protocol: None,
            auto_suffix: true,
            capabilities: ModelCapabilities::default(),
            capabilities_user_set: false,
            model_params: Default::default(),
        });
        self.active_config_id = Some(id.clone());
        id
    }

    /// 删除一套配置；删的是激活项则自动切到剩余第一套。
    pub fn delete_config(&mut self, id: &str) -> bool {
        let before = self.configs.len();
        self.configs.retain(|c| c.id != id);
        if self.configs.len() == before {
            return false;
        }
        if self.active_config_id.as_deref() == Some(id) {
            self.active_config_id = self.configs.first().map(|c| c.id.clone());
            self.ensure_active_config();
        }
        true
    }

    // —— 便捷委托方法（供 main.rs 与业务调用） ——

    pub fn provider_id(&self) -> String {
        self.active()
            .map(|c| c.provider_id.clone())
            .unwrap_or_else(|| "deepseek".to_string())
    }

    pub fn effective_base_url(&self) -> String {
        self.active_or_default().effective_base_url()
    }

    pub fn effective_model(&self) -> String {
        self.active_or_default().effective_model()
    }

    pub fn config_key(&self, c: &Config) -> Option<String> {
        c.decrypted_key()
    }

    pub fn get_key(&self) -> Option<String> {
        self.active().and_then(|c| c.decrypted_key())
    }

    pub fn set_key(&mut self, key: &str) -> anyhow::Result<()> {
        self.ensure_active_config();
        if let Some(c) = self.active_mut() {
            c.set_key(key)?;
        }
        self.save()
    }

    pub fn clear_key(&mut self) -> anyhow::Result<()> {
        if let Some(c) = self.active_mut() {
            c.clear_key();
        }
        self.save()
    }

    /// DPAPI 解密（密文 base64）。
    pub(crate) fn decrypt(cipher_b64: &str) -> Option<String> {
        #[cfg(windows)]
        {
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(cipher_b64)
                .ok()?;
            let input = CRYPT_INTEGER_BLOB {
                cbData: bytes.len() as u32,
                pbData: bytes.as_ptr() as *mut u8,
            };
            let entropy = CRYPT_INTEGER_BLOB {
                cbData: ENTROPY.len() as u32,
                pbData: ENTROPY.as_ptr() as *mut u8,
            };
            let mut output = CRYPT_INTEGER_BLOB {
                cbData: 0,
                pbData: std::ptr::null_mut(),
            };
            let ok = unsafe {
                CryptUnprotectData(
                    &input,
                    std::ptr::null_mut(),
                    &entropy,
                    std::ptr::null(),
                    std::ptr::null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut output,
                )
            };
            if ok == 0 || output.pbData.is_null() {
                return None;
            }
            let plain =
                unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize) }
                    .to_vec();
            unsafe { LocalFree(output.pbData as *mut _) };
            String::from_utf8(plain).ok()
        }
        #[cfg(not(windows))]
        {
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(cipher_b64)
                .ok()?;
            String::from_utf8(bytes).ok()
        }
    }

    /// DPAPI 加密成 base64（非 Windows 下退化为 base64；headless 推荐走环境变量）。
    pub(crate) fn protect(key: &str) -> anyhow::Result<String> {
        #[cfg(windows)]
        {
            let data = key.as_bytes();
            let input = CRYPT_INTEGER_BLOB {
                cbData: data.len() as u32,
                pbData: data.as_ptr() as *mut u8,
            };
            let entropy = CRYPT_INTEGER_BLOB {
                cbData: ENTROPY.len() as u32,
                pbData: ENTROPY.as_ptr() as *mut u8,
            };
            let mut output = CRYPT_INTEGER_BLOB {
                cbData: 0,
                pbData: std::ptr::null_mut(),
            };
            let ok = unsafe {
                CryptProtectData(
                    &input,
                    std::ptr::null_mut(),
                    &entropy,
                    std::ptr::null(),
                    std::ptr::null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut output,
                )
            };
            if ok == 0 || output.pbData.is_null() {
                return Err(anyhow!("DPAPI 加密 key 失败"));
            }
            let cipher =
                unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize) }
                    .to_vec();
            unsafe { LocalFree(output.pbData as *mut _) };
            Ok(base64::engine::general_purpose::STANDARD.encode(cipher))
        }
        #[cfg(not(windows))]
        {
            Ok(base64::engine::general_purpose::STANDARD.encode(key.as_bytes()))
        }
    }
}

/// settings.json 文本 → 规范化 Settings（纯函数，无 IO 无落盘）。
///
/// `load`（启动/首次读）与**外部改动重载**（agent 或用户拿文件工具直接改了
/// settings.json）共用这一把尺子——两边迁移语义必须完全一致，否则「同一份文件，
/// 重启后是一种状态、热加载后是另一种」比不热加载更难查。历史迁移链：
/// 旧字段名 → 老版无 configs 挽救 → key 三级归位 → ensure_active_config
/// （信任键合并已随验签机制移除）。解析失败返回 Err（调用方各自处理：load 备份
/// 坏文件，重载保持内存现状）。
///
/// 全史格式考古结论（2026-10-22，自 09-02 起 47 个提交逐代对账）：
/// - v0（09-02）：顶层 provider_id/base_url/model/models/key_cipher 五字段，无
///   configs——走下方挽救路径，顶层 key 直接挂到挽救出的配置（2026-10-22 垫片改：
///   原先绕三跳靠 providers.json 默认 base_url 兜底，预设 id 收敛删除的场合 key
///   会卡死在过渡槽静默丢失；三跳链保留给 v1/v2 时代带 configs 的顶层 key）。
/// - profiles 时代（09-02）：profiles/active_profile_id → migrate_legacy_field_names。
/// - configs 时代（09-02 起）：key 从顶层共享逐级收紧到配置独占（v1/v2/v2.4）。
/// - Config.thinking_budget（09-03 一天窗口，P8.2 加入、同日 P8.4 照抄 OpenClaw
///   删除）：**有意不迁**——数值语义已被档位化 thinking + thinking_style 形态
///   取代，无迁移目标；serde 忽略未知字段，读旧文件静默丢弃该键。
/// - trusted_plugins 与 mcp_servers[].confirmed/risk：随验签/每服务审批档机制
///   移除，旧键 serde 自然忽略，不迁。
/// - mcp_servers[].transport：09-14 时代只有 stdio 无此键；serde default="stdio"。
///
/// 未来字段改名只改 migrate_legacy_field_names（旧名→新名一行），勿另开入口。
pub(crate) fn settings_from_text(text: &str) -> Result<Settings, serde_json::Error> {
    let mut s = parse_settings(text)?;
    // 若旧版完全没有 configs 数组，从顶层字段挽救一套配置
    if s.configs.is_empty()
        && let Ok(legacy) = serde_json::from_str::<LegacyTopLevelFields>(text)
    {
        let provider_id = legacy.provider_id.unwrap_or_else(|| "deepseek".to_string());
        let base_url = legacy.base_url.unwrap_or_default();
        let model = legacy.model.unwrap_or_else(|| "deepseek-chat".to_string());
        let models = legacy.models.unwrap_or_default();
        let cap = ModelCapabilities::default();
        // v0 顶层 key 直接挂到挽救出的这套配置——它本来就属于这套配置，不必绕
        // providers 预设兜底的 provider→url→config 三跳（那条路在预设 id 被收敛
        // 删除的场合会把 key 卡死在过渡槽里静默丢失）；三跳链留给 v1/v2 时代
        // 带 configs 的顶层 key（见下方两段）。
        let key_cipher = s.key_cipher.take();
        s.configs.push(Config {
            id: new_config_id(),
            name: "配置 1".to_string(),
            provider_id,
            base_url,
            model,
            models,
            key_cipher,
            context_length: legacy.context_length,
            max_output_tokens: legacy.max_output_tokens,
            temperature: legacy.temperature,
            top_p: legacy.top_p,
            thinking: legacy.thinking,
            thinking_style: legacy.thinking_style,
            // 旧档迁移：v0 时代没有协议锁定概念，一律回到端点探测
            protocol: None,
            auto_suffix: true,
            capabilities: cap,
            capabilities_user_set: false,
            model_params: Default::default(),
        });
    }

    // v1 -> v2：key_cipher 挂到当前 provider 作用域
    if s.keys.is_empty()
        && let Some(cipher) = s.key_cipher.take()
    {
        let pid = s
            .configs
            .first()
            .map(|c| c.provider_id.clone())
            .unwrap_or_else(|| "deepseek".to_string());
        s.keys.insert(pid, cipher);
    }
    // v2 -> v2.2：provider 作用域 key 归位到 base_url 作用域
    s.migrate_provider_keys_to_urls();
    // v2.3 -> v2.4：key 从按 base_url 共享改为按配置独占
    s.migrate_url_keys_to_configs();
    // 2026-12-05：电脑操作闸回到 features.computer（插件瘦身），旧停用名单迁回
    s.migrate_computer_plugin_to_feature();
    s.migrate_retired_plugins();
    // 2026-11-07：子代理「派发前询问」档下线，旧 ask 设置归回跟随主渠道
    s.migrate_subagent_ask_mode();
    // 还原 DPAPI 加密落盘的 MCP 敏感字段（兼容旧版明文配置）
    s.decrypt_mcp_secrets();
    // 确保存在有效激活配置
    s.ensure_active_config();
    Ok(s)
}

const MCP_DPAPI_PREFIX: &str = "dpapi:";

fn encrypt_mcp_secret(raw: &str) -> String {
    if raw.is_empty() || raw.starts_with(MCP_DPAPI_PREFIX) {
        return raw.to_string();
    }
    match Settings::protect(raw) {
        Ok(cipher) => format!("{MCP_DPAPI_PREFIX}{cipher}"),
        Err(_) => raw.to_string(),
    }
}

fn decrypt_mcp_secret(stored: &str) -> String {
    if let Some(cipher) = stored.strip_prefix(MCP_DPAPI_PREFIX) {
        match Settings::decrypt(cipher) {
            Some(plain) => plain,
            None => {
                crate::observability::debug("[settings] MCP DPAPI 解密失败（保留原密文以防覆盖）");
                stored.to_string()
            }
        }
    } else {
        stored.to_string()
    }
}

fn new_config_id() -> String {
    format!("cfg-{}", uuid::Uuid::new_v4().simple())
}

/// 把坏掉的 settings.json 改名成 `settings.json.corrupt-<epoch>` 留档。
/// 返回 true = 已成功挪走（调用方可以安全落盘新文件）；false = 挪不动（被占用/
/// 只读），此时**必须放弃落盘**，否则会把用户盘上那份原文件整份覆盖掉。
fn backup_corrupt(path: &std::path::Path) -> bool {
    let bak = path.with_extension(format!(
        "json.corrupt-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    ));
    match std::fs::rename(path, &bak) {
        Ok(()) => {
            crate::observability::console_err(&format!(
                "[settings] 坏文件已备份到 {}，将重建默认设置",
                bak.display()
            ));
            true
        }
        Err(e) => {
            crate::observability::console_err(&format!(
                "[settings] 坏文件改名失败（{e}），本次不落盘——盘上的 settings.json 原样保留: {}",
                path.display()
            ));
            false
        }
    }
}

/// settings.json 解析唯一入口：先过一遍旧字段名迁移（纯函数），再按类型反序列化。
/// serde alias 垫片退役——旧字段名兼容只走这一条路（load 与单测共用）。
fn parse_settings(text: &str) -> Result<Settings, serde_json::Error> {
    let mut v: serde_json::Value = serde_json::from_str(text)?;
    migrate_legacy_field_names(&mut v);
    match serde_json::from_value(v.clone()) {
        Ok(s) => Ok(s),
        Err(first) => {
            // 类型漂移救援（2026-11-02 审计）：一个字段写成字符串/null 不该让整份配置
            // 回退默认（渠道/key/MCP/定时全「消失」）。对已知的数值/布尔字段做一次
            // 保守纠型；纠完还反序列化不了才走原来的「备份 + 默认」。
            let mut fixed = v;
            let mut changed = false;
            coerce_known_scalars(&mut fixed, &mut changed);
            if !changed {
                return Err(first);
            }
            match serde_json::from_value(fixed) {
                Ok(s) => {
                    crate::observability::try_event(
                        crate::observability::EventType::Error,
                        serde_json::json!({ "kind": "settings.type_coerced", "note": "检测到字段类型漂移，已按已知字段纠型；原文件已留 .bak" }),
                    );
                    Ok(s)
                }
                Err(_) => Err(first),
            }
        }
    }
}

/// 「本该是数字/布尔却写成字符串/null」的已知字段名（保守清单：只收语义明确的键，
/// `thinking` 这类合法字符串字段绝不在内）。
const NUMERIC_SETTING_KEYS: [&str; 16] = [
    "compact_percent",
    "ask_timeout_secs",
    "context_length",
    "max_output_tokens",
    "max_tokens",
    "temperature",
    "top_p",
    "budget_tokens",
    "max_steps",
    "timeout_ms",
    "memory_mb",
    "active_processes",
    "cpu_percent",
    "spend_cap_usd",
    "port",
    "max_concurrent",
];
const BOOL_SETTING_KEYS: [&str; 10] = [
    "enabled",
    "stream",
    "vision",
    "video",
    "audio",
    "checkpoint_enabled",
    "pinned",
    "archived",
    "allow_unsandboxed",
    "ask_wait_forever",
];

fn numeric_from_value(v: &serde_json::Value) -> Option<serde_json::Value> {
    match v {
        serde_json::Value::Number(_) => Some(v.clone()),
        serde_json::Value::String(s) => {
            let t = s.trim();
            if let Ok(i) = t.parse::<i64>() {
                Some(serde_json::json!(i))
            } else {
                t.parse::<f64>()
                    .ok()
                    .and_then(serde_json::Number::from_f64)
                    .map(serde_json::Value::Number)
            }
        }
        _ => None,
    }
}

fn bool_from_value(v: &serde_json::Value) -> Option<serde_json::Value> {
    match v {
        serde_json::Value::Bool(_) => Some(v.clone()),
        serde_json::Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "on" => Some(serde_json::json!(true)),
            "false" | "0" | "no" | "off" => Some(serde_json::json!(false)),
            _ => None,
        },
        serde_json::Value::Number(n) => match n.as_i64() {
            Some(0) => Some(serde_json::json!(false)),
            Some(1) => Some(serde_json::json!(true)),
            _ => None,
        },
        _ => None,
    }
}

/// 递归纠型（纯函数）。`null`/救不回来的形态直接删键 → serde default 生效，
/// 不拿 0/false 硬顶（0 在不少字段里有「不限」的语义）。
///
/// `in_roles`：roles 子树的键全是字符串/数组（roles.vision/video/audio 是配置名
/// 引用，不是能力布尔）——跳过 NUMERIC/BOOL 纠型，否则类型救援会把多模态角色值
/// 当「非布尔的 vision 键」删掉（2026-11-10 审查 P2）。
fn coerce_known_scalars(v: &mut serde_json::Value, changed: &mut bool) {
    coerce_impl(v, changed, false)
}

fn coerce_impl(v: &mut serde_json::Value, changed: &mut bool, in_roles: bool) {
    match v {
        serde_json::Value::Object(map) => {
            for k in map.keys().cloned().collect::<Vec<_>>() {
                let cur = map.get(&k).cloned().unwrap_or(serde_json::Value::Null);
                if !in_roles && NUMERIC_SETTING_KEYS.contains(&k.as_str()) {
                    if cur.is_null() {
                        map.remove(&k);
                        *changed = true;
                        continue;
                    }
                    if !cur.is_number() {
                        match numeric_from_value(&cur) {
                            Some(n) => {
                                map.insert(k.clone(), n);
                            }
                            None => {
                                map.remove(&k);
                            }
                        }
                        *changed = true;
                    }
                } else if !in_roles && BOOL_SETTING_KEYS.contains(&k.as_str()) {
                    if cur.is_null() {
                        map.remove(&k);
                        *changed = true;
                        continue;
                    }
                    if !cur.is_boolean() {
                        match bool_from_value(&cur) {
                            Some(b) => {
                                map.insert(k.clone(), b);
                            }
                            None => {
                                map.remove(&k);
                            }
                        }
                        *changed = true;
                    }
                }
                if let Some(child) = map.get_mut(&k) {
                    coerce_impl(child, changed, in_roles || k == "roles");
                }
            }
        }
        serde_json::Value::Array(a) => {
            for x in a {
                coerce_impl(x, changed, in_roles);
            }
        }
        _ => {}
    }
}

/// 配置面收敛：settings.json 旧字段名一次迁净（新旧并存以新名为准，旧键删除）。
/// 纯函数，load 与单测共用；未来改名只在此追加一行。
fn migrate_legacy_field_names(v: &mut serde_json::Value) {
    let Some(obj) = v.as_object_mut() else { return };
    for (old, new) in [
        ("active_profile_id", "active_config_id"),
        ("profiles", "configs"),
        ("disabled_extensions", "disabled_plugins"),
    ] {
        if let Some(val) = obj.remove(old)
            && !obj.contains_key(new)
        {
            obj.insert(new.to_string(), val);
        }
    }
}

#[cfg(test)]
mod tests;
