#!/usr/bin/env bash
# 待跑 FrontierHarness Lite 全量 25 题（Runta 云端沙箱 + deepseek-flash）。
# 用法（WSL2 Ubuntu 内，在仓库任意位置执行）：
#   export RUNTA_TOKEN=...            # 或 RUNTA_CONFIG=~/.config/runta/config.toml
#   export DEEPSEEK_API_KEY=...
#   export PAWCH_ATTEMPTS=4           # 4 attempts/题（官方榜单口径；默认 1）
#   bash evals/harbor/run-lite.sh
# 只做配置/任务清单预检、不执行：
#   bash evals/harbor/run-lite.sh --dry-run
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
JOBS_DIR="${PAWCH_EVAL_JOBS_DIR:-$HOME/pawch-harbor-jobs/jobs}"
LOCAL_BIN="${PAWCH_BIN:-$HOME/.cache/pawch-linux-target/release/headless}"
# Harbor 侧展示/解析用的模型名；实际请求模型由 PAWCH_MODEL 传给 headless（缺省 deepseek-flash）。
HARBOR_MODEL="${HARBOR_MODEL:-deepseek/${PAWCH_MODEL:-deepseek-flash}}"

if [ ! -f "$LOCAL_BIN" ]; then
  echo "error: pawch-headless binary not found at $LOCAL_BIN (set PAWCH_BIN or build it first)" >&2
  exit 2
fi

DRY_RUN=0
for arg in "$@"; do
  if [ "$arg" = "--dry-run" ]; then
    DRY_RUN=1
  fi
done

if [ "$DRY_RUN" -eq 1 ]; then
  if [ -z "${RUNTA_TOKEN:-}" ] && [ -z "${RUNTA_CONFIG:-}" ]; then
    export RUNTA_CONFIG=/tmp/runta-dry-run.toml
  fi
else
  if [ -z "${RUNTA_TOKEN:-}" ] && [ -z "${RUNTA_CONFIG:-}" ]; then
    echo "error: set RUNTA_TOKEN or RUNTA_CONFIG before running" >&2
    exit 2
  fi
  if [ -z "${DEEPSEEK_API_KEY:-}" ] && [ -z "${PAWCH_API_KEY:-}" ] && [ -z "${OPENAI_API_KEY:-}" ]; then
    echo "error: set DEEPSEEK_API_KEY or PAWCH_API_KEY before running" >&2
    exit 2
  fi
fi

mkdir -p "$JOBS_DIR"
export PYTHONPATH="$REPO_ROOT${PYTHONPATH:+:$PYTHONPATH}"
# 25 题里最长任务允许 3600s；给足内部超时，短任务仍由 Harbor 的任务超时兜底。
export PAWCH_TIMEOUT_SECS="${PAWCH_TIMEOUT_SECS:-3600}"
# 默认关闭自动压缩（避免长上下文模型在 81k 提前压缩打断缓存），步数上限放宽到 200（由 Harbor 墙钟超时兜底）。
export PAWCH_NO_COMPACT="${PAWCH_NO_COMPACT:-1}"
export PAWCH_MAX_STEPS="${PAWCH_MAX_STEPS:-200}"
# 默认启用主模型原生识图（read_file 读图片直接传给主模型；不调用第二个模型）。
export PAWCH_VISION="${PAWCH_VISION:-1}"

exec harbor run \
  -d frontier-harness-eval/frontier-harness-eval-lite@v1.0.0 \
  --agent evals.harbor.pawch_agent:PawchHarborAgent \
  -m "$HARBOR_MODEL" \
  -e runta \
  -l 25 \
  -k "${PAWCH_ATTEMPTS:-1}" \
  -n "${PAWCH_CONCURRENCY:-4}" \
  -r "${PAWCH_RETRIES:-2}" \
  --override-storage-mb 32768 \
  -o "$JOBS_DIR" \
  "$@"
