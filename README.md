<div align="center">

<img src="web/public/pawch-icon.svg" width="130" alt="Pawch Agent 图标" />

# Pawch Agent

**一个运行在 Windows 本机的桌面级 AI Agent —— 自定义模型接入，数据本地留存，任务闭环执行**

[![Release](https://img.shields.io/github/v/release/pumu21600-boop/Pawch-Agent?style=flat-square&label=Release&color=4f8be6)](https://github.com/pumu21600-boop/Pawch-Agent/releases)
[![CI](https://img.shields.io/github/actions/workflow/status/pumu21600-boop/Pawch-Agent/ci.yml?style=flat-square&label=CI)](https://github.com/pumu21600-boop/Pawch-Agent/actions/workflows/ci.yml)
[![License](https://img.shields.io/github/license/pumu21600-boop/Pawch-Agent?style=flat-square&label=License&color=9c6ade)](LICENSE)
[![Platform](https://img.shields.io/badge/Platform-Windows%20%7C%20Linux%20CLI-0078d6?style=flat-square&logo=windows11)](https://github.com/pumu21600-boop/Pawch-Agent/releases)
[![Backend](https://img.shields.io/badge/Backend-Rust%20%2B%20axum-dea584?style=flat-square&logo=rust)](https://www.rust-lang.org/)
[![Frontend](https://img.shields.io/badge/Frontend-Svelte%20%2B%20Tauri-ff3e00?style=flat-square&logo=svelte)](https://tauri.app/)
[![Website](https://img.shields.io/badge/Website-pawchagent.top-0078d6?style=flat-square&logo=googlechrome&logoColor=white)](https://pawchagent.top)

[下载安装包](https://github.com/pumu21600-boop/Pawch-Agent/releases) · [基准评测](#基准评测) · [快速开始](#快速开始) · [核心能力](#核心能力) · [扩展生态](#扩展生态) · [安全模型](#安全模型)

</div>

---

## 这是什么

**Pawch Agent 是一个装在 Windows 本机的桌面级 Agent**：Rust（axum）服务 + Svelte 前端 + Tauri 桌面壳。会话、记忆、日志、用量台账全落本机；模型接你自己的渠道，Key 经 DPAPI 加密，不进日志、不进沙箱。

> 轻量化常驻：Rust 后端与桌面壳私有内存合计约 20 MB，含 WebView2 整套活动约 230~450 MB；托盘后台、长任务结束、切换会话与卸载 HTML 预览后自动触发 WebView2 内存回收，配合会话/预览 LRU 缓存上限保持低占用。

---

## 基准评测

在 [**FrontierHarness Arena**](https://github.com/frontier-harness-eval/arena)（`DeepSeek-V4.1-Flash-1214` · `Lite v1.0.0` · 25 题 × 4 轮 = 100 次）中，**Pawch Agent 2.7.0** 完成 100/100 有效判分并已通过人工审核合入榜单（`flags: 0`）。

| 准确率 | 单题均费（非高峰） | 单题均时（`agent_exec`） | 缓存命中率 |
| :---: | :---: | :---: | :---: |
| **92.0%**（92/100 · Pass@4 **100%** · 19/25 满分） | **$0.0112**（总计 $1.1152 / ¥7.43） | **247.5s** | **97.22%**（30.5M / 31.4M） |

> 注：有 1 次超时试次（`rstan-to-pystan__wARbcqM`，判分通过）未返回末帧 token，官方页面省略了费用列，此处按完整台账与官方非高峰单价汇总。
> 复核入口：[Harbor Dashboard（100/100 公开）](https://hub.harborframework.com/jobs/b2a0447a-0af6-4f24-b524-b0e922762c36) · [Arena 审核记录 #114](https://github.com/frontier-harness-eval/arena/issues/114) · [Arena 仓库](https://github.com/frontier-harness-eval/arena)

---

## 核心能力

### 执行与上下文

- 模型接入支持 OpenAI / Anthropic / Responses / **GoogleGemini** 原生协议
- 单轮并行工具默认 **8 路并发上限**（子代理派发豁免），同路径写操作自动排队防冲突；冲突时模型会收到原因并重新决策
- 支持**会话级隔离**：工作区、终端、右侧边栏面板、浏览器标签页与记忆按对话独立，另提供输入栏 **Worktree 隔离分支**开关（支持一键合并回主分支、保留分支或丢弃）；从任意用户消息分叉会话时自动包含该轮完整模型回答与工具记录
- 每次模型回复下方展示可展开的**本任务改动列表**，点击文件直达右侧红绿 diff 预览
- 内置工具整合为 **18 个**（含统一代码检索 **`index`**、文件读取分页、命令与 Git、配置管理 `manage`、按主题切片的只读账本 `self_status` 等），并可在**设置 → 工具**中自由启停任意内置工具与外部 MCP/WASM 工具
- 精简上下文注入：动态环境信息改为通过 `self_status` 按需查询；支持 **40 MiB 媒体总预算**、流式断线重连 `resync_required` 与日志自动脱敏（`sk-xxx`/`Bearer` 等替换为 `[Redacted]`）
- 文件读取默认带行号并支持按行切片与分页，`edit_file` 支持原子批量替换、容错匹配与改动行预览；写入配置与脚本后自动做语法快检，改动源码未验证收尾自动拦截一次
- `shell` 工具支持原生 PowerShell `-EncodedCommand` 通道，减少引号、中文路径与多行脚本转义报错；支持后台任务（`background`）与常驻服务（`is_daemon`），完成后自动唤醒继续处理，底部状态条可查看日志与中断（配合 `task` 工具管理）
- Anthropic 协议下自动拆分 `system` 稳定底座与易变尾段双缓存断点，减少记忆变动导致的缓存失效
- 上下文达到配置百分比阈值时在回答过程中（轮中）自动触发压缩（不再以模型最大输出扣减，超时放宽至 600s），摘要跟随模型输出上限并带结构校验
- 「停止」只停当前轮，会话其余部分不动；报错重试次数支持在设置中自定义（0–20 次）

### 界面与设置

- 深色、浅色、跟随系统，壁纸与不透明度随手调；界面微调能直接选中单个元素并写回规则
- 对话区支持无边框动态交互式 HTML 内嵌预览（沙盒隔离、放行常用静态 CDN、实时同步深浅主题并持久化高度）
- 设置 → 通用：界面语言（简体中文 / English）、报错重试次数、浏览器空闲回收、子代理运行数量上限（默认 10）与运行超时时间（0 即表示无超时限制）、自动压缩与阈值；工具权限（含电脑操控、界面操控及 MCP/WASM 总开关）统一收敛在 **设置 → 工具**
- 右侧时间线面板采用两行任务头与玻璃质感**调用树瀑布流**，支持多条任务同时展开；使用统计面板按**主对话 / 媒体理解 / 压缩 / 子代理**四类拆解；回答详情统计改为整轮累加口径

### 内置浏览器

- 右侧浏览器面板是真实网页：可以直接点、滚、填表，也能打开 DevTools；agent 的 browser 工具操作的是同一个页面
- 浏览器操作优先按页面元素定位，必要时用坐标；每次操作改了什么，过程里都看得见
- 在普通浏览器里打开应用时，面板以实时画面呈现，操作照常可用

### 记忆与存储

- 会话列表元数据、记忆库向量与**任务账本**（主对话、子代理与工具生命周期状态）落盘到本地 SQLite（`pawch.db`），重启后子代理历史与调用树完整留存
- 记忆库是一张 2D 星图：会话压成向量落进星图，语义与词法混合排序，点星看详情
- 全局约定与项目记忆两层存放，`AGENTS.md` 按项目与会话隔离并每轮自动注入

### 文档

- docx / xlsx / pptx / pdf 能读也能保真改，产出仍是原生文件格式，不是转成纯文本再转回去
- 老格式（.doc / .xls / .ppt）装了 LibreOffice 时自动转换

### 子代理与定时

- 子代理支持**完全异步运行与自动唤醒**（启动即返回 ID、停止父任务不连带杀子代理、并发完成自动合批），并支持可选 **`worktree` 隔离分支**（结束时无改动自动清理，有改动自动提交并返回分支名与改动摘要）
- 定时任务到点自动唤醒跑一轮，完成记录可回看

### 台账

- 每次模型调用都会记账：token 分输入 / 缓存 / 输出三路，请求、失败、延迟分位全落账
- 价格表支持按渠道 + 模型配置单价，保存或删除价格行即时落盘并自动重算历史台账费用；全局花费上限到线即拒新请求，主对话与辅助调用同一道闸

---

## 扩展生态

扩展方式三样：**Skill / MCP / 插件**。

| 扩展方式 | 一句话 |
|---|---|
| **Skill** | 一个 `SKILL.md` 就是一个技能；按需通过 `self_status` / `manage` 查询与读取，不常驻占用上下文；支持粘贴 GitHub 链接自动扫描去重并勾选整夹导入 |
| **MCP** | stdio / Streamable HTTP / SSE 三种连接方式，支持 OAuth 授权；支持粘贴通用 MCP JSON 实时预览一键导入 |
| **插件** | 一个目录 + 一份 manifest.json；面板、WASM 工具和随包技能都能带上 |

插件不用手写：**设置 → 插件 → 新建插件**，说清要做什么就会生成目录、manifest 和页面骨架。

---

## 安全模型

| 审批档位 | 读 | 写 | 执行（shell / git） |
|---|---|---|---|
| `read-only` | 自动 | 需确认 | 需确认 |
| `auto`（默认） | 自动 | 工作区内自动（越界/敏感需确认） | 常规自动（高危需确认） |
| `full-access` | 自动 | 自动 | 自动 |

- 执行沙箱：命令在受限的本地环境里运行，任务结束或中断时连同子进程一起结束；密钥不会进入命令的运行环境
- 检查点：风险操作前自动记录一次检查点，撤销只回退本任务改过的文件，绝不整树 reset
- 审批卡片：带风险徽章与判定依据，120 秒不批视为拒绝，可按会话放行同类操作
- 服务只接受本机回环请求，程序化访问凭本地令牌（首启生成、仅当前用户可读）

> 审批和沙箱拦的是误操作，不是刻意攻击：默认沙箱不隔离网络，脚本里藏的恶意行为也拦不住。按「它真的能操作我的电脑」来配档位。

---

## 界面预览

![工作状态预览](docs/assets/ui-chat-v7.jpg)

![记忆库星图](docs/assets/ui-galaxy-v5.jpg)

![使用统计](docs/assets/ui-usage-v8.jpg)

---

## 快速开始

### 方式一：安装包（推荐）

从 [**Releases**](https://github.com/pumu21600-boop/Pawch-Agent/releases) 下载 `Pawch-Agent-Setup-<版本>.exe`，双击安装，无需管理员权限（需要 Windows 10 / 11）。Windows 11 自带 WebView2；Windows 10 绝大多数设备已有，极少数缺失时先装 Microsoft Edge WebView2 Runtime。数据默认落 `%USERPROFILE%\.pawch-agent`，工作区在 `<数据目录>\workspace`。

### 方式二：源码构建

```powershell
git clone https://github.com/pumu21600-boop/Pawch-Agent.git
cd Pawch-Agent\web ; npm install ; npm run build   # 前端产物 web/dist，服务直接托管
cd .. ; cargo build --release                      # 或 cargo run 起开发实例
powershell -File scripts\build-installer.ps1       # 要出安装包再跑这步
```

需要 Windows + VS 2022 C++ 工具链 + Rust（MSVC）+ Node。

### 无头模式（程序化集成）

```powershell
pawch-agent.exe run "总结 docs 目录里今天改过的文件" --json
```

跑完整轮、打印最终回答，退出码 0 = 完成。定时任务、子代理、脚本集成都走这条通道。

另提供跨平台独立无头 CLI `pawch-headless`（`src/bin/headless.rs`，支持 Linux / Docker / CI，兼容任意 OpenAI 端点及 Anthropic / Responses / GoogleGemini 协议）：

```bash
cargo build --release --bin headless
./target/release/headless --workspace . --prompt "修复失败测试" --api-base https://api.openai.com/v1 --model <model> --api-key-env OPENAI_API_KEY
```

---

## 接入模型

设置 → 模型配置：渠道 / 模型 / 角色三层解耦，改动即存即生效。

| 你有什么 | 怎么接 |
|---|---|
| DeepSeek / StepFun / GLM | 内置预设，选供应商、填 Key、拉模型列表 |
| 中转站 / 自建网关 | 选 OpenAI 兼容或 Anthropic 协议，填 Base URL + Key |
| Ollama / vLLM 等本地端点 | 走 OpenAI 兼容协议，Base URL 指到本地端口 |

- 四种协议（OpenAI 兼容 / Anthropic / Responses / GoogleGemini）自动适配，工具调用与思考回放走同一套处理
- 模型能力标记（工具 / 视觉 / 音频 / 视频）手动勾选优先于按名推导

---

## 质量门禁

- CI（windows-latest）六条作业：Rust（clippy `-D warnings` + 全量测试 + e2e + eval 回放）、前端（lint/check/单测/构建/静态门禁）、无头 UI 冒烟、cargo-deny 供应链审计、桌面壳与安装器门禁
- 其中一条静态门禁专抓「fetch 之后忘接 `.json()`」——这类问题会让界面静默显示空值
- eval：12 个任务跑真实执行循环，临时工作区隔离，断言引擎出报告；本地等价入口 `scripts\run-tests.bat` / `scripts\run-clippy.bat`

---

## 项目结构

```text
src/          Rust 服务（axum）：执行循环、工具、模型接入、会话、记忆、插件、沙箱
web/          Svelte 前端：聊天界面、设置、记忆星图、右侧面板
desktop/      Tauri 桌面壳：窗口、托盘、内置浏览器
installer/    单文件 Windows 安装器
plugins/      随包插件（安卓模拟器）
skills/       内置技能（docx / xlsx / pptx / pdf / git-commit / github / browser-use）
prompts/      系统提示词
scripts/      构建、打包、门禁脚本
tests/        集成测试
evals/        评测任务
docs/         HTTP/SSE 接口、日志格式、插件契约
```

---

## 文档与参与

- [HTTP/SSE 接口](docs/api.md) —— 全部端点、方法与参数
- [会话与日志格式](docs/jsonl-schema.md) —— JSONL 事件 schema
- [插件契约 v1](docs/plugin-contract-v1.md) —— manifest 字段与插件 API
- [更新日志](CHANGELOG.md)

发现问题欢迎提 [Issue](https://github.com/pumu21600-boop/Pawch-Agent/issues)，最好附上 `logs/agent.jsonl` 的相关行（注意先脱敏）。

---

## License

[MIT](LICENSE)
