use super::*;

/// //从配置项 + 供应商预设组装请求参数（采样/思考/端点探测线索/工具开关）。
/// 参数按 `model` 取：模型级覆盖 > 配置级（同一渠道不同模型各自调参）。
pub(crate) fn build_chat_params(
    c: &crate::config::settings::Config,
    preset: Option<&gateway::providers::ProviderPreset>,
    model: &str,
) -> gateway::ChatParams {
    let mut p = match preset {
        Some(p) => gateway::ChatParams::from_preset(p),
        None => gateway::ChatParams::default(),
    };
    let prm = c.params_for(model);
    let caps = prm
        .capabilities
        .clone()
        .unwrap_or_else(|| c.capabilities.clone());
    p.max_tokens = prm.max_output_tokens;
    p.temperature = prm.temperature;
    p.top_p = prm.top_p;
    p.thinking = prm.thinking.clone();
    p.base_url = Some(c.effective_base_url());
    // A3：能力标记「工具调用」闭环
    p.tools_enabled = caps.tools;
    // 图片/音视频解析能力：用于发送前能力降级与 40 MiB 媒体总预算核算
    p.vision = caps.vision;
    p.audio = caps.audio;
    p.video = caps.video;
    p.capabilities_configured = true;
    // 提示缓存保留档（[cost] cache_retention，进程级单值）：决定 cache_control 断点 /
    // prompt_cache_key / 长保留 TTL 发不发。角色/降级/摘要渠道与主渠道同一档
    p.cache_retention = gateway::cache_retention();
    // 传输协议锁定（配置 protocol 字段）：锁定后端点探测让位——Anthropic 兼容端点
    // 不必依赖「/anthropic 路径段」这类命名习惯（2026-11-11）
    p.protocol = Some(c.effective_protocol());
    p.suffix_auto = c.auto_suffix;
    apply_thinking_style(&mut p, prm.thinking_style.as_deref());
    p
}

/// 思考参数形态覆盖——中转/自定义渠道端点探测认不出时显式指定（设置面板控件）。
/// B4 思考形态解析顺序（固化）：`Config.thinking_style` 显式覆盖 >
/// 端点探测（compat.rs：官方域名→native 供应商规范 / 本地→local / 其余→openai 兜底）>
/// providers.json 预设 `thinking_format` 兜底（预设值在 compat::resolve 内作为探测输入，
/// 当前仅豆包 zai/混元 qwen 带值且与探测结果一致）。
/// 词表（none/openai/deepseek/zai/qwen/qwen-chat-template）只增不改名；
/// 新形态入词表必须附真实渠道冒烟记录。none=不发任何思考参数。
pub(crate) fn apply_thinking_style(p: &mut gateway::ChatParams, style: Option<&str>) {
    use gateway::compat::ThinkingFormat as TF;
    match style {
        Some("none") => p.thinking_format = Some(TF::None),
        // 旧词表别名（设置残留）：thinking_object=GLM 式对象 → zai；
        // reasoning_effort=档位 → openai；enable_thinking（_budget）=布尔 → qwen
        Some("thinking_object") => p.thinking_format = Some(TF::Zai),
        Some("reasoning_effort") => p.thinking_format = Some(TF::Openai),
        Some("enable_thinking" | "enable_thinking_budget") => p.thinking_format = Some(TF::Qwen),
        Some(v) => p.thinking_format = TF::parse(v),
        None => {} // auto/未知：跟端点探测
    }
}

/// 角色值拆解：`配置名`/`配置id`，也认 `配置::模型`（2026-11-01 功能桥接按渠道
/// 的多模型清单展开）。返回 (配置引用, 模型覆盖)。配置段是否存在由调用方判——解析
/// 不到就退回把整串当配置名，老值行为不变。
pub(crate) fn split_role_value(name: &str) -> (&str, Option<&str>) {
    match name.rsplit_once("::") {
        Some((c, m)) if !c.trim().is_empty() && !m.trim().is_empty() => (c.trim(), Some(m.trim())),
        _ => (name, None),
    }
}

/// /把配置名（或配置 id）解析成一条可用渠道。解析失败（名字不存在/地址为空）返回 None。
/// B3 角色解析顺序（固化）：settings.roles.<role> > config.toml [roles] > 回落主渠道；
/// 角色值按「配置名或配置 id」解析（本函数），解析失败回落主渠道并 Notice。
///
/// 2026-11-01：还认「配置::模型」形式——功能桥接的下拉现在按每个渠道的多模型清单
/// （设置-模型配置里的逗号列表）展开，同一个渠道换不同模型很常见。配置段解析不到时
/// 退回把整串当配置名，老值（纯 id/名字）行为不变。
pub(crate) fn find_channel(s: &Settings, name: &str) -> Option<gateway::Channel> {
    let find_cfg = |n: &str| s.configs.iter().find(|c| c.name == n || c.id == n);
    let (cfg_ref, model_part) = split_role_value(name);
    let (c, model_override) = match find_cfg(cfg_ref) {
        Some(c) => (c, model_part.map(str::to_string)),
        // 「配置::模型」的配置段解析不到：整串可能就是配置名本身（含 ::），再试一次
        None => (find_cfg(name)?, None),
    };
    let base_url = c.effective_base_url();
    if base_url.is_empty() {
        return None;
    }
    let model = model_override.unwrap_or_else(|| c.effective_model());
    let preset = gateway::providers::find(&c.provider_id);
    let params = build_chat_params(c, preset, &model);
    // B2 key 回落链：DPAPI key > DEEPSEEK_API_KEY 环境变量。
    // 角色/降级渠道与主渠道同一把尺子——没单独存 key 的配置靠环境变量兜底
    // （补：此前只有主渠道走这条链，budget/summary/title 渠道会「未设置 key」）
    let key = resolve_key(s, c);
    Some(gateway::Channel::new(&base_url, &model, &key, params))
}

/// B2 key 回落链的角色/降级渠道版：本配置 DPAPI key 优先，缺失回落环境变量。
pub(crate) fn resolve_key(s: &Settings, c: &crate::config::settings::Config) -> String {
    s.config_key(c)
        .or_else(|| std::env::var("DEEPSEEK_API_KEY").ok())
        .unwrap_or_default()
}

/// 审批档位归一化（四档 + 旧档名映射）。返回（生效档, 降级提示）。
/// /api/chat 与无头会话共用——档位语义只有这一处解释。
pub(crate) fn normalize_mode(
    cfg: &crate::config::AgentConfig,
    requested: &str,
) -> (String, Option<String>) {
    let norm = |m: &str| -> String {
        match m.trim() {
            "suggest" => "read-only".into(),
            "auto-edit" | "full-auto" => "auto".into(),
            "local" | "full-access" => "full-access".into(),
            other @ ("read-only" | "sandbox" | "auto") => other.to_string(),
            _ => "auto".into(),
        }
    };
    let mut mode = if requested.trim().is_empty() {
        norm(&cfg.default_approval)
    } else {
        norm(requested)
    };
    // full-access 需 config 总开关，没开就降级为 auto 并提示（档位与实际权限保持一致）
    if mode == "full-access" && !cfg.allow_unsandboxed {
        mode = "auto".into();
        return (
            mode,
            Some(
                "完全访问（脱沙箱）未开启：在 config.toml [agent] allow_unsandboxed = true 后重启服务生效，本次已回退为自动档"
                    .to_string(),
            ),
        );
    }
    (mode, None)
}

/// 组装本轮的 `(system 提示词, 动态运行时上下文分段)`（不冻结）：
/// - `system` 只保留 `prompts/system.md`（每轮实时读盘，修改后下一轮立刻生效）；
///   版本号、安装/数据目录、工作区路径、技能索引、UI 插件列表与 `self_mod` 状态全部移除，
///   统一改为按需调用 `self_status`（支持按 `topic` 切片查询）；
/// - 易变段（多文件夹额外目录、项目/全局约定 + 自动记忆 `profile.md`、身份探测缓存）
///   抽为结构化 `RuntimeContextSection`，由核心循环按 diff 追加 `<system-reminder>`。
pub(crate) async fn turn_prompt_parts(
    state: &AppState,
    primary: &gateway::Channel,
    ws: &std::path::Path,
) -> (String, Vec<crate::core::agent::RuntimeContextSection>) {
    let prompt = read_system_prompt(state);
    let memory_md = state.memory_for(ws).memory_context();
    let extras = if ws == crate::tools::global_workspace_root().as_path() {
        crate::tools::workspace_extra_roots()
    } else {
        Vec::new()
    };
    let identity_fact = super::identity::cached(primary)
        .map(|s| {
            format!(
                "【自我认知】你在干净上下文（无工具、无系统提示）里对自己的认知是：{s}。\
                 用户问身份时以这条为准，不要被工具或其他上下文带偏。"
            )
        })
        .unwrap_or_default();

    let mut sections: Vec<crate::core::agent::RuntimeContextSection> = Vec::new();
    if !extras.is_empty() {
        let list = extras
            .iter()
            .map(|p| format!("- {}", p.display()))
            .collect::<Vec<_>>()
            .join("\n");
        sections.push(crate::core::agent::RuntimeContextSection::new(
            "extra_folders",
            format!(
                "本项目还有以下额外文件夹（多文件夹项目）：\n{list}\n\
                 这些文件夹与主目录同权限：文件工具对它们**用上面的绝对路径**（相对路径只相对主目录），\
                 用户提到的这些文件夹里的文件也按绝对路径读写。"
            ),
        ));
    }
    if !memory_md.trim().is_empty() {
        sections.push(crate::core::agent::RuntimeContextSection::new(
            "memory",
            memory_md.trim(),
        ));
    }
    if !identity_fact.trim().is_empty() {
        sections.push(crate::core::agent::RuntimeContextSection::new(
            "identity",
            identity_fact.trim(),
        ));
    }

    (prompt, sections)
}

/// 新会话第一轮的「项目现状」brief（上一条同项目会话 + 工作区未提交改动）。
/// 非新会话返回空串。**不并进系统提示**（会打破 system 缓存前缀，见
/// `turn_system_prompt` 的纪律注释），由调用方并进首条 user 消息。
pub(crate) async fn first_turn_brief(
    state: &AppState,
    session_id: &str,
    ws: &std::path::Path,
) -> String {
    let is_new = state
        .session
        .get(session_id)
        .map(|f| f.messages.is_empty())
        .unwrap_or(true);
    if !is_new {
        return String::new();
    }
    let ws_path = ws.to_path_buf();
    let stats = tokio::task::spawn_blocking(move || {
        let head = crate::recovery::head_id(&ws_path).ok().flatten()?;
        crate::recovery::diff_stat(&ws_path, &head).ok()
    })
    .await
    .ok()
    .flatten();
    state
        .session
        .project_brief(session_id, stats, ws)
        .unwrap_or_default()
}

/// 把 brief 并进**首条 user 消息**（纯函数，单测覆盖）。
/// 为什么在 messages 而不是 system：brief 只出现在新会话第一轮，放进系统提示
/// 会让第一轮之后 system 逐字节变短——system+tools 整段稳定区第 2 轮全失效
/// （e2e 实测：第 2 轮命中 21% vs 第 3 轮起 99%；真实 Anthropic 语义下更狠，
/// 三个断点全部 miss、整单重写）。并进首条 user 消息后 system 从第一轮起就
/// 逐字节稳定，brief 随 messages 区走（区小，且本就带尾部断点）。
pub(crate) fn inject_brief_into_first_user(messages: &mut [Value], brief: &str) {
    if brief.trim().is_empty() {
        return;
    }
    let Some(first) = messages.iter_mut().find(|m| {
        m.get("role").and_then(Value::as_str) == Some("user")
            && m.get("model_only").and_then(Value::as_bool) != Some(true)
    }) else {
        return;
    };
    match &mut first["content"] {
        Value::String(s) => *s = format!("{s}\n\n{brief}"),
        // 数组形态（多模态）：追加一个 text part（不动图片/音频等原生 part）；
        // 它成为末块也无妨——text 块可缓存，断点照打
        Value::Array(parts) => parts.push(json!({ "type": "text", "text": brief })),
        _ => {}
    }
}

/// 落盘前把 brief 从首条 user 消息里剥掉（`inject_brief_into_first_user` 的逆操作）。
///
/// brief 只该出现在**发给模型的请求**里：模型要靠它接手项目现状，但用户气泡里
/// 显示的必须是用户的原话——brief 拼进消息后随 Snapshot 落进会话文件，用户过会
/// 重开对话就看见自己的提问后面拖着一截系统注入（2026-10-26 真机实测「提示词
/// 消息自己变了」）。运行中的轮次上下文不动（保缓存前缀），只在持久化边界剥离。
///
/// **必须逐字节可逆**（2026-11-30）：brief 已随会话文件持久化，下一轮从这个剥过
/// 的消息重新注入同一段——剥多剥少一个字节（例如把用户原文的结尾空白 trim 掉），
/// 重放出来就不是上一轮发出去的那条消息，第一条 user 起整段缓存前缀作废。
/// 所以优先按注入形态精确剥：字符串形态注入的是 `"\n\n"+brief`；数组形态是独立
/// text part（媒体流水线合并后变成 `"\n"+brief` 结尾）。只有都匹配不上（异常形态）
/// 才退回按标记截断，宁可少保一点原文也不让 brief 漏进会话文件。
pub(crate) fn strip_brief_from_first_user(messages: &mut [Value], brief: &str) {
    const MARKER: &str = "【项目现状 · 新对话接手】";
    if brief.trim().is_empty() {
        return;
    }
    let Some(first) = messages.iter_mut().find(|m| {
        m.get("role").and_then(Value::as_str) == Some("user")
            && m.get("model_only").and_then(Value::as_bool) != Some(true)
    }) else {
        return;
    };
    // 精确后缀剥离：返回剥掉后的原文；匹配不上返回 None
    let strip_suffix = |s: &str| -> Option<String> {
        // 依次尝试注入时可能带的分隔符：字符串形态是 "\n\n"+brief；数组被媒体
        // 流水线 join 后是 "\n"+brief；老形态/直接拼接是 brief 本身
        for sep in ["\n\n", "\n", ""] {
            let injected = format!("{sep}{brief}");
            if s.ends_with(&injected) {
                return Some(s[..s.len() - injected.len()].to_string());
            }
        }
        None
    };
    let fallback =
        |s: &str| -> Option<String> { s.find(MARKER).map(|pos| s[..pos].trim_end().to_string()) };
    match first.get_mut("content") {
        Some(Value::String(s)) => {
            if let Some(rest) = strip_suffix(s).or_else(|| fallback(s)) {
                *s = rest;
            }
        }
        Some(Value::Array(parts)) => {
            // 独立注入的 brief part：整块撤掉；合并进正文末尾的：精确截掉后缀
            if let Some(i) = parts.iter().rposition(|p| {
                p.get("type").and_then(Value::as_str) == Some("text")
                    && p.get("text").and_then(Value::as_str) == Some(brief)
            }) {
                parts.remove(i);
            } else if let Some(part) = parts.iter_mut().rev().find(|p| {
                p.get("type").and_then(Value::as_str) == Some("text")
                    && p.get("text")
                        .and_then(Value::as_str)
                        .is_some_and(|t| strip_suffix(t).is_some())
            }) {
                let txt = part
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if let Some(rest) = strip_suffix(&txt) {
                    part["text"] = Value::String(rest);
                }
            } else {
                // 异常形态兜底：按标记截断（数组里所有 text part 都扫一遍）
                for part in parts.iter_mut() {
                    if part.get("type").and_then(Value::as_str) != Some("text") {
                        continue;
                    }
                    if let Some(txt) = part.get("text").and_then(Value::as_str)
                        && let Some(rest) = fallback(txt)
                    {
                        part["text"] = Value::String(rest);
                    }
                }
            }
            // 纯 brief part（数组形态注入的那块）截断后成空串：整个撤掉
            parts.retain(|p| {
                !(p.get("type").and_then(Value::as_str) == Some("text")
                    && p.get("text")
                        .and_then(Value::as_str)
                        .is_some_and(str::is_empty))
            });
        }
        _ => {}
    }
}

/// 一轮对话的渠道组装结果（主渠道 + 角色渠道 + 降级链 + 预算降级）。
pub(crate) struct TurnChannels {
    pub(crate) primary: gateway::Channel,
    pub(crate) summary: Option<gateway::Channel>,
    /// 预算降级渠道（[roles] budget；超 token 预算后剩余步骤改走它）
    pub(crate) downgrade: Option<gateway::Channel>,
    /// 视觉转写渠道（roles.vision；没配或专家没勾「图片解析」= None）。
    /// 主模型没勾图片解析时，computer 截图先交给它转文字（2026-11-02 截图投递统一）。
    pub(crate) vision: Option<gateway::Channel>,
    /// 角色渠道解析失败等提示（转发给调用方展示，不静默）
    pub(crate) notices: Vec<String>,
}

/// 组装一轮对话的全部渠道。请求级覆盖优先（页面当前选择即时生效，不等保存）。
/// /api/chat 与无头会话共用——角色解析顺序（B3）与 key 回落链（B2）只有这一处实现。
pub(crate) fn assemble_turn_channels(
    state: &AppState,
    s: &Settings,
    active_cfg: &crate::config::settings::Config,
    req_model: &str,
    req_base_url: &str,
    req_api_key: &str,
) -> TurnChannels {
    let base_url = if !req_base_url.is_empty() {
        req_base_url.to_string()
    } else {
        active_cfg.effective_base_url()
    };
    let model = if !req_model.is_empty() {
        req_model.to_string()
    } else {
        active_cfg.effective_model()
    };
    // B2 key 回落链（固化）：请求显式 key > 激活配置 DPAPI key > DEEPSEEK_API_KEY 环境变量
    let api_key = if !req_api_key.is_empty() {
        req_api_key.to_string()
    } else {
        s.config_key(active_cfg)
            .or_else(|| std::env::var("DEEPSEEK_API_KEY").ok())
            .unwrap_or_default()
    };
    let mut params = build_chat_params(
        active_cfg,
        gateway::providers::find(&active_cfg.provider_id),
        &model,
    );
    params.base_url = Some(base_url.clone());
    let primary = gateway::Channel::new(&base_url, &model, &api_key, params);
    // / 角色映射：优先 settings.roles，未设回落 config.toml [roles]；
    // features.roles=false（插件页「功能桥接」关）= 整条路由链跳过，全部走主渠道/默认退化
    let roles = if s.features.roles {
        s.roles.as_ref()
    } else {
        None
    };
    let cfg_roles = if s.features.roles {
        Some(&state.roles_cfg)
    } else {
        None
    };
    let summary_name = roles
        .and_then(|r| r.summary.as_deref())
        .or_else(|| cfg_roles.and_then(|c| c.summary.as_deref()));
    let summary = summary_name.and_then(|n| find_channel(s, n));
    let mut notices = Vec::new();
    if let Some(n) = summary_name
        && summary.is_none()
    {
        notices.push(format!(
            "角色「会话摘要」配置的渠道「{n}」解析失败（配置名不存在或地址为空），已回落主渠道代跑"
        ));
    }
    // 预算降级渠道
    let budget_name = roles
        .and_then(|r| r.budget.as_deref())
        .or_else(|| cfg_roles.and_then(|c| c.budget.as_deref()));
    let downgrade = budget_name.and_then(|n| find_channel(s, n));
    if let Some(n) = budget_name
        && downgrade.is_none()
    {
        notices.push(format!(
            "角色「预算降级」配置的渠道「{n}」解析失败（配置名不存在或地址为空），超预算后维持主渠道"
        ));
    }
    // 视觉转写渠道（截图投递用，2026-11-02）：和附件转接同一道能力闸——专家配置
    // 没勾「图片解析」就当没配（不按模型名猜能力），免得把图发给看不了图的端点。
    // 只认 settings.roles.vision（config.toml 的 [roles] 没有多模态角色，附件转接同）。
    // 主模型自己就能看图时不解析——省得白推一条「专家没勾能力」的提示。
    let vision_name = if active_cfg.caps_for(&model).vision {
        None
    } else {
        roles.and_then(|r| r.vision.as_deref())
    };
    let vision = vision_name.and_then(|n| {
        let cfg_ref = split_role_value(n).0;
        match s.configs.iter().find(|c| c.id == cfg_ref || c.name == cfg_ref) {
            // 配置被删/改坏：不再静默压平成文字（2026-11-10 审查）
            None => {
                notices.push(format!(
                    "角色「视觉理解」配置「{n}」解析失败（配置名不存在或地址为空），截图改按落盘指路"
                ));
                None
            }
            Some(expert) if !expert.capabilities.vision => {
                notices.push(format!(
                    "角色「视觉理解」配置「{n}」没勾「图片解析」，截图不会转成文字（改按落盘指路）"
                ));
                None
            }
            Some(_) => find_channel(s, n),
        }
    });
    // 思考参数自适应降级登记：该端点此前 400 拒收过思考字段（剥参重试成功）。
    // 同进程内只在首次提醒一次（2026-11-05：原来每轮都发，多个对话里反复出现同一条通知）
    if state
        .gateway
        .take_thinking_degraded_notice(&base_url, &model)
    {
        notices.push("该端点此前拒绝了思考参数，已自动关闭思考下发（对话正常进行）".to_string());
    }
    // 标题不再在这里生成：会话落盘时用首条用户消息前 10 字（2026-11-06）。
    TurnChannels {
        primary,
        summary,
        downgrade,
        vision,
        notices,
    }
}

/// 检查模型是否具备指定模态的输入能力：只认用户手动勾选的能力标记，
/// 不再按模型名智能推导（聚合渠道上名字与真实能力对不上）。
/// 此前 accept_modality 的按名推导兜底已删：专家配置解析失败时按「未勾选」处理，
/// A5：媒体附件落在 <workspace>/.attachments/，若工作区是 git 仓库且
/// .gitignore 未含该目录，自动追加一行 `.attachments/`（只追加，绝不重写用户文件），
/// 防止用户 `git add .` 把二进制附件提交进历史。
pub(crate) fn ensure_attachments_ignored(ws: &std::path::Path) {
    if !ws.join(".git").exists() {
        return;
    }
    let gi = ws.join(".gitignore");
    let existing = std::fs::read_to_string(&gi).unwrap_or_default();
    if existing.lines().any(|l| l.trim() == ".attachments/") {
        return;
    }
    let mut add = String::new();
    // 用户文件可能不带结尾换行：直接追加会粘成一行，先补一个换行
    if !existing.is_empty() && !existing.ends_with('\n') {
        add.push('\n');
    }
    add.push_str(".attachments/\n");
    let ok = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(&gi)
        .and_then(|mut f| std::io::Write::write_all(&mut f, add.as_bytes()))
        .is_ok();
    if ok {
        // try_event：这条路径会在单测里被直接调用，logger 未初始化时不该 panic
        observability::try_event(
            EventType::State,
            json!({ "kind": "attachments.gitignored", "path": gi.display().to_string() }),
        );
    }
}

#[cfg(test)]
mod brief_injection_tests {
    use super::*;

    #[test]
    fn empty_brief_is_noop() {
        let mut msgs = json!([{"role":"user","content":"问"}])
            .as_array()
            .cloned()
            .unwrap();
        inject_brief_into_first_user(&mut msgs, "");
        inject_brief_into_first_user(&mut msgs, "   \n  ");
        assert_eq!(msgs[0]["content"], json!("问"), "空 brief 不许碰消息");
    }

    #[test]
    fn string_content_appends_brief() {
        let mut msgs = json!([{"role":"user","content":"问"}])
            .as_array()
            .cloned()
            .unwrap();
        inject_brief_into_first_user(&mut msgs, "【项目现状】git 干净");
        assert_eq!(msgs[0]["content"], json!("问\n\n【项目现状】git 干净"));
    }

    #[test]
    fn array_content_appends_text_part() {
        // 多模态数组形态：追加 text part，图片/音频等原生 part 一个不动
        let mut msgs = json!([{"role":"user","content":[
            {"type":"text","text":"看图"},
            {"type":"image_url","image_url":{"url":"https://example.com/cat.jpg"}}
        ]}])
        .as_array()
        .cloned()
        .unwrap();
        inject_brief_into_first_user(&mut msgs, "【项目现状】有改动");
        let parts = msgs[0]["content"].as_array().unwrap();
        assert_eq!(parts.len(), 3);
        assert_eq!(parts[1]["type"], json!("image_url"), "原生 part 不许被动");
        assert_eq!(parts[2], json!({"type":"text","text":"【项目现状】有改动"}));
    }

    #[test]
    fn only_first_user_message_touched() {
        // 只并进**首条** user：后面的历史消息一个字不许改
        let mut msgs = json!([
            {"role":"system","content":"系统"},
            {"role":"user","content":"第一问"},
            {"role":"assistant","content":"第一答"},
            {"role":"user","content":"第二问"}
        ])
        .as_array()
        .cloned()
        .unwrap();
        inject_brief_into_first_user(&mut msgs, "B");
        assert_eq!(msgs[1]["content"], json!("第一问\n\nB"));
        assert_eq!(msgs[2]["content"], json!("第一答"));
        assert_eq!(msgs[3]["content"], json!("第二问"), "后续 user 消息不沾");
    }

    #[test]
    fn no_user_message_is_noop() {
        // 全是 assistant/system（异常历史）：不崩、不动
        let mut msgs = json!([{"role":"assistant","content":"答"}])
            .as_array()
            .cloned()
            .unwrap();
        inject_brief_into_first_user(&mut msgs, "B");
        assert_eq!(msgs[0]["content"], json!("答"));
    }

    #[test]
    fn null_content_message_is_skipped_gracefully() {
        // content 是 null（异常形态）：不该 panic，落到 _ 分支原样不动
        let mut msgs = json!([{"role":"user","content":null}])
            .as_array()
            .cloned()
            .unwrap();
        inject_brief_into_first_user(&mut msgs, "B");
        assert_eq!(msgs[0]["content"], json!(null));
    }

    const BRIEF: &str =
        "\n\n【项目现状 · 新对话接手】\n项目目录：C:\\x（x）\n- 上一条会话：「旧」（10-03）\n";

    #[test]
    fn strip_restores_original_string() {
        // 注入再剥离 = 原文一个字不差（落盘内容对用户可见，必须可逆）
        let mut msgs = json!([{"role":"user","content":"你是什么模型"}])
            .as_array()
            .cloned()
            .unwrap();
        inject_brief_into_first_user(&mut msgs, BRIEF);
        strip_brief_from_first_user(&mut msgs, BRIEF);
        assert_eq!(msgs[0]["content"], json!("你是什么模型"));
    }

    #[test]
    fn strip_keeps_user_trailing_whitespace_byte_exact() {
        // 用户原文带结尾空白：剥离必须原样还原——brief 会随会话文件持久化，
        // 下一轮重放同一段；差一个字节，第一条 user 起整段缓存前缀就作废
        let mut msgs = json!([{"role":"user","content":"第一问 \n"}])
            .as_array()
            .cloned()
            .unwrap();
        inject_brief_into_first_user(&mut msgs, BRIEF);
        strip_brief_from_first_user(&mut msgs, BRIEF);
        assert_eq!(msgs[0]["content"], json!("第一问 \n"));
    }

    #[test]
    fn injected_bytes_replay_identically_after_strip() {
        // 第一轮：原文+brief 发出去；落盘剥掉；第二轮从存储重放 → 必须逐字节一致
        let mut msgs = json!([{"role":"user","content":"第一问"}])
            .as_array()
            .cloned()
            .unwrap();
        inject_brief_into_first_user(&mut msgs, BRIEF);
        let sent = msgs[0]["content"].clone();
        strip_brief_from_first_user(&mut msgs, BRIEF);
        inject_brief_into_first_user(&mut msgs, BRIEF);
        assert_eq!(msgs[0]["content"], sent, "重放必须等于第一次发出去的请求");
    }

    #[test]
    fn strip_drops_pure_brief_part_in_array() {
        // 数组形态注入的纯 brief part：剥离后整块撤掉，原生 part 不动
        let mut msgs = json!([{"role":"user","content":[
            {"type":"text","text":"看图"},
            {"type":"image_url","image_url":{"url":"https://example.com/cat.jpg"}}
        ]}])
        .as_array()
        .cloned()
        .unwrap();
        inject_brief_into_first_user(&mut msgs, BRIEF);
        strip_brief_from_first_user(&mut msgs, BRIEF);
        let parts = msgs[0]["content"].as_array().unwrap();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0]["text"], json!("看图"));
        assert_eq!(parts[1]["type"], json!("image_url"));
    }

    #[test]
    fn strip_trims_brief_merged_into_text_part() {
        // 附件流水线把 brief 并进 text part 字符串的形态：截回用户原话
        let merged = format!("你是什么模型{}", BRIEF);
        let mut msgs = json!([{"role":"user","content":[
            {"type":"text","text":merged},
            {"type":"image_url","image_url":{"url":"https://example.com/cat.jpg"}}
        ]}])
        .as_array()
        .cloned()
        .unwrap();
        strip_brief_from_first_user(&mut msgs, BRIEF);
        let parts = msgs[0]["content"].as_array().unwrap();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0]["text"], json!("你是什么模型"));
    }

    #[test]
    fn strip_only_touches_first_user_message() {
        let mut msgs = json!([
            {"role":"user","content":format!("第一问{}", BRIEF)},
            {"role":"assistant","content":"答"},
            {"role":"user","content":format!("第二问{}", BRIEF)}
        ])
        .as_array()
        .cloned()
        .unwrap();
        strip_brief_from_first_user(&mut msgs, BRIEF);
        assert_eq!(msgs[0]["content"], json!("第一问"));
        assert_eq!(
            msgs[2]["content"],
            json!(format!("第二问{}", BRIEF)),
            "后续 user 消息不沾"
        );
    }

    #[test]
    fn strip_without_marker_is_noop() {
        let mut msgs = json!([{"role":"user","content":"普通提问"}])
            .as_array()
            .cloned()
            .unwrap();
        strip_brief_from_first_user(&mut msgs, BRIEF);
        assert_eq!(msgs[0]["content"], json!("普通提问"));
    }
}

#[cfg(test)]
mod role_value_tests {
    //! 2026-11-01：功能桥接的角色值可以带模型（`配置::模型`），老值行为不变。
    use super::*;
    use crate::config::settings::{Config, ModelCapabilities, Settings};

    fn cfg(id: &str, name: &str, model: &str, models: &[&str]) -> Config {
        Config {
            id: id.to_string(),
            name: name.to_string(),
            provider_id: "deepseek".to_string(),
            base_url: "https://example.invalid/v1".to_string(),
            model: model.to_string(),
            models: models.iter().map(|s| s.to_string()).collect(),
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
        }
    }

    #[test]
    fn role_value_can_pin_a_model() {
        let mut s = Settings::default();
        s.configs.push(cfg("c1", "主力", "m-a", &["m-a", "m-b"]));

        // 拆解：老值原样，带模型的剥出模型段；空模型段不算覆盖
        assert_eq!(split_role_value("c1"), ("c1", None));
        assert_eq!(split_role_value("主力"), ("主力", None));
        assert_eq!(split_role_value("c1::m-b"), ("c1", Some("m-b")));
        assert_eq!(split_role_value("主力::m-b"), ("主力", Some("m-b")));
        assert_eq!(split_role_value("c1::"), ("c1::", None), "空模型段不覆盖");

        // 解析成渠道：带模型时覆盖配置里当前选的那个
        assert_eq!(find_channel(&s, "c1").unwrap().model, "m-a");
        assert_eq!(find_channel(&s, "c1::m-b").unwrap().model, "m-b");
        assert_eq!(find_channel(&s, "主力::m-b").unwrap().model, "m-b");
        // 配置不存在 → None（不 panic、不误判）
        assert!(find_channel(&s, "不存在::m-b").is_none());
    }
}
