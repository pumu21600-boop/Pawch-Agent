# Pawch Agent × Harbor / FrontierHarness 接入说明

`pawch_agent.py` 把 Linux 无头二进制 `pawch-headless` 接入 [Harbor](https://harborframework.com/) / [FrontierHarness](https://frontierharness.org/)。

## 前置条件（WSL2 Ubuntu 内）

1. **已编好 `pawch-headless` Linux 二进制**（默认位置 `~/.cache/pawch-linux-target/release/headless`）：
   ```bash
   RUSTUP_TOOLCHAIN=stable-x86_64-unknown-linux-gnu \
   CARGO_TARGET_DIR="$HOME/.cache/pawch-linux-target" \
   cargo build --release --bin headless
   ```
   > 正式入榜或跨发行版 Docker 镜像部署时，推荐后续改打 `x86_64-unknown-linux-musl` 静态单二进制（零 glibc 依赖）。

2. **选择隔离环境（二选一）**：
   - **Runta 云端沙箱（官方推荐）**：
     ```bash
     # 装 Runta CLI 后交互式登录（仅需一次）
     runta login
     export RUNTA_CONFIG=~/.config/runta/config.toml
     ```
   - **本地 Docker**：安装 Docker Desktop for Windows，并在 Settings → Resources → WSL Integration 中勾选 `Ubuntu`。

> 适配器默认把 Linux 二进制先压缩再上传（probe 沙箱可用工具后选 `xz` ~7.7 MB / `gzip` ~11 MB / `python3 lzma`，原始 27 MB），并把 agent setup 超时预算从默认 360s 提到 900s，避免 Runta 上传偶发超时。

## 单题 Smoke Test（`-l 1`）

```bash
export DEEPSEEK_API_KEY="你的 Key"
export PAWCH_API_BASE="https://api.deepseek.com/v1"
export PAWCH_MODEL="deepseek-flash"
export PYTHONPATH="$(pwd)"   # Harbor CLI 不自动加 cwd，需要指向仓库根

harbor run \
  -d frontier-harness-eval/frontier-harness-eval-lite@v1.0.0 \
  --agent evals.harbor.pawch_agent:PawchHarborAgent \
  -m deepseek/deepseek-flash \
  -e runta \
  -l 1 \
  --override-storage-mb 32768
```

## 25 题全量（待跑）

前置：`RUNTA_TOKEN`（或 `RUNTA_CONFIG=~/.config/runta/config.toml`）与 `DEEPSEEK_API_KEY`（或 `PAWCH_API_KEY`）已导出，`~/.cache/pawch-linux-target/release/headless` 已是最新 Linux release 构建。

```bash
# 只预检：解析 25 道题、校验配置（不下载任务、不创建沙箱、不调用模型）
bash evals/harbor/run-lite.sh --dry-run

# 正式跑 25 题（默认并发 3、失败重试 1 次；job 结果落在 ~/pawch-harbor-jobs/jobs/）
bash evals/harbor/run-lite.sh
```

可用环境变量：`PAWCH_API_BASE`（OpenAI 兼容端点）、`PAWCH_MODEL`（模型名，同时用于 Harbor `-m`）、`PAWCH_ATTEMPTS`（每题尝试次数，官方榜单口径 4；默认 1）、`PAWCH_EVAL_JOBS_DIR`（job 输出目录，默认 `~/pawch-harbor-jobs/jobs`）、`PAWCH_CONCURRENCY`（并发数，默认 3；100 trials 建议 8–10，视配额/内存）、`PAWCH_BIN`（覆盖二进制路径）、`PAWCH_NO_COMPACT`（默认 1，关闭 81k 自动压缩）、`PAWCH_MAX_STEPS`（默认 200）、`PAWCH_TIMEOUT_SECS`（`run-lite.sh` 里默认 3600s，对齐最长任务预算）。

正式榜单提交请走官方 DeepSeek 端点（`PAWCH_API_BASE=https://api.deepseek.com/v1`、`PAWCH_MODEL=deepseek-v4.1-flash-1214`、`PAWCH_ATTEMPTS=4`）并保留公开 job/dashboard 链接；MaaS 等其他渠道只用于低成本排查。

## 查看结果与轨迹

```bash
harbor view jobs
```

每道题的完整报告与 JSONL 事件流会自动回传到 trial logs 目录下的 `pawch-result.json` 与 `pawch-trace.jsonl`。
