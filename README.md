<div align="center">

<img src="web/public/pawch-icon.svg" width="130" alt="Pawch Agent 图标" />

# Pawch Agent

**一个运行在 Windows 本机的桌面级 AI Agent —— 自定义模型接入，数据本地留存，任务闭环执行**

[![Release](https://img.shields.io/github/v/release/pumu21600-boop/Pawch-Agent?style=flat-square&label=Release&color=4f8be6)](https://github.com/pumu21600-boop/Pawch-Agent/releases)
[![CI](https://img.shields.io/github/actions/workflow/status/pumu21600-boop/Pawch-Agent/ci.yml?style=flat-square&label=CI)](https://github.com/pumu21600-boop/Pawch-Agent/actions/workflows/ci.yml)
[![License](https://img.shields.io/github/license/pumu21600-boop/Pawch-Agent?style=flat-square&label=License&color=9c6ade)](LICENSE)
[![Platform](https://img.shields.io/badge/Platform-Windows-0078d6?style=flat-square&logo=windows11)](https://github.com/pumu21600-boop/Pawch-Agent/releases)
[![Backend](https://img.shields.io/badge/Backend-Rust%20%2B%20axum-dea584?style=flat-square&logo=rust)](https://www.rust-lang.org/)
[![Frontend](https://img.shields.io/badge/Frontend-Svelte%20%2B%20Tauri-ff3e00?style=flat-square&logo=svelte)](https://tauri.app/)
[![Website](https://img.shields.io/badge/Website-pawchagent.top-0078d6?style=flat-square&logo=googlechrome&logoColor=white)](https://pawchagent.top)

[下载安装包](https://github.com/pumu21600-boop/Pawch-Agent/releases) · [基准评测](#基准评测) · [快速开始](#快速开始) · [核心能力](#核心能力) · [扩展生态](#扩展生态) · [安全模型](#安全模型)

</div>

---

## 这是什么

**Pawch Agent 是一个装在 Windows 本机的桌面级 Agent**：Rust（axum）服务 + Svelte 前端 + Tauri 桌面壳。会话、记忆、日志、用量台账全落本机；模型接你自己的渠道，Key 经 DPAPI 加密，不进日志、不进沙箱。

> 轻量化常驻：Rust 后端与桌面壳私有内存合计约 20 MB，含 WebView2 整套活动约 230~450 MB，托盘后台自动切换 WebView2 低内存模式并配合会话/预览 LRU 缓存上限。

---

## 基准评测

在 [**FrontierHarness Arena**](https://github.com/frontier-harness-eval/arena)（`DeepSeek-V4.1-Flash-1214` · `Lite v1.0.0` · 25 题 × 4 轮 = 100 次）中，**Pawch Agent 2.7.0** 完成 100/100 有效判分并已通过人工审核合入榜单（`flags: 0`）。

| 准确率 | 单题均费（非高峰） | 单题均时（`agent_exec`） | 缓存命中率 |
| :---: | :---: | :---: | :---: |
| **92.0%**（92/100 · Pass@4 **100%** · 19/25 满分） | **$0.0112**（总计 $1.1152 / ¥7.43） | **247.5s** | **97.22%**（30.5M / 31.4M） |

同模型榜单对比（2026-12-23 快照）：

| Harness | 准确率 | 单题均费 | 单题均时 | 缓存命中率 |
| --- | ---: | ---: | ---: | ---: |
| Tunc CLI | 97.0% | $0.0184 | 254.5s | 96.20% |
| **Pawch Agent 2.7.0** | **92.0%** | **$0.0112** | **247.5s** | **97.22%** |
| angelX | 91.0% | $0.0162 | 233.1s | 97.58% |
| hya | 89.0% | $0.0095 | 491.2s | 94.81% |
| CodeGraff\* | 88.0% | $0.0290\* | 357.9s | 97.62% |

> \* CodeGraff 为 1×25 单轮且按高峰定价（等价非高峰 $0.0145）。Pawch Agent 2.7.0 有 1 次超时试次（`rstan-to-pystan__wARbcqM`，判分通过）未返回末帧 token，官方页面省略了费用列，此处按完整台账与官方非高峰单价汇总。
> 复核入口：[Harbor Dashboard（100/100 公开）](https://hub.harborframework.com/jobs/b2a0447a-0af6-4f24-b524-b0e922762c36) · [Arena 审核记录 #114](https://github.com/frontier-harness-eval/arena/issues/114) · [Arena 仓库](https://github.com/frontier-harness-eval/arena)

---

## 核心能力

### 执行与上下文

- 模型接入支持 OpenAI / Anthropic / Responses / **GoogleGemini** 原生协议，支持**多 Key 密钥池**快速切换与粘性缓存
- 单轮并行工具默认 **8 路并发上限**（子代理派发豁免），同路径写操作自动排队防冲突；冲突时模型会收到原因并重新决策
- 支持**会话级隔离**：工作区、终端、右侧边栏面板、浏览器标签页与记忆按对话独立，另提供输入栏 **Worktree 隔离分支**开关（支持一键合并回主分支、保留分支或丢弃）；从任意用户消息分叉会话时自动包含该轮完整模型回答与工具记录
- 每次模型回复下方展示可展开的**本任务改动列表**，点击文件直达右侧红绿 diff 预览
- 内置工作区代码与符号索引工具 **`code_index`**（本地 SQLite + 中英文 FTS5 + 多语言符号表，后台自动预热、损坏自动重建，毫秒级检索大仓库文件、符号与全文）
- 文件读取默认带行号并支持按行切片，`edit_file` 支持原子批量替换、容错匹配与改动行预览；写入配置与脚本后自动做语法快检，改动源码未验证收尾自动拦截一次
- `shell` 工具支持原生 PowerShell `-EncodedCommand` 通道，减少引号、中文路径与多行脚本转义报错
- Anthropic 协议下自动拆分 `system` 稳定底座与易变尾段双缓存断点，减少记忆变动导致的缓存失效
- 上下文接近上限时在任务收尾整卷压缩，摘要与完整历史都落盘，不打断进行中的任务
- 「停止」只停当前轮，会话其余部分不动；报错重试次数支持在设置中自定义（0–20 次）

### 界面与设置

- 深色、浅色、跟随系统，壁纸与不透明度随手调；界面微调能直接选中单个元素并写回规则
- 设置 → 通用：界面语言（简体中文 / English）、报错重试次数、浏览器空闲回收、子代理运行数量上限（默认 10）与运行超时时间（0 即表示无超时限制）、允许 Pawch 调整自身界面和设置、允许操控电脑、自动压缩与阈值
- 右侧时间线面板采用**调用树**展示每轮主任务、子代理分支与工具耗时，支持多条任务同时展开；审计日志补齐任务与调用链标识，支持查询完整调用树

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

- 子任务派给独立子代理：单独会话跑完整轮、不污染左侧会话列表，派发数量不限制、超出运行数量上限自动排队并由事件即时唤醒（空位释放或取消零延迟响应）；点击底部胶囊可在右侧边栏实时流式查看过程与中断，花费记进父任务账
- 定时任务到点自动唤醒跑一轮，完成记录可回看

### 台账

- 每次模型调用都会记账：token 分输入 / 缓存 / 输出三路，请求、失败、延迟分位全落账
- 费用记账即冻结，之后改价不追溯历史账；全局花费上限到线即拒新请求，主对话与辅助调用同一道闸

---

## 扩展生态

扩展方式三样：**Skill / MCP / 插件**。

| 扩展方式 | 一句话 |
|---|---|
| **Skill** | 一个 `SKILL.md` 就是一个技能；平时只把名字和一句话描述放进上下文，需要时再读全文；支持粘贴 GitHub 链接自动扫描去重并勾选整夹导入 |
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

![工作状态预览](docs/assets/ui-chat-v6.png)

![记忆库星图](docs/assets/ui-galaxy-v5.jpg)

![使用统计](docs/assets/ui-usage-v7.png)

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

- CI（windows-latest）四条作业：clippy `-D warnings`、全量 Rust 测试、前端单测 + 构建 + 静态门禁、cargo-deny 供应链审计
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
skills/       内置技能（docx / xlsx / pptx / pdf / git-commit / github / browser-use / builtin-capabilities）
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
