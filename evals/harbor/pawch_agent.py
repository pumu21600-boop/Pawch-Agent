"""Harbor adapter for Pawch Agent (`pawch-headless`).

Usage (with Harbor CLI):
  harbor run \
    -d frontier-harness-eval/frontier-harness-eval-lite@v1.0.0 \
    --agent evals.harbor.pawch_agent:PawchHarborAgent \
    -m deepseek/deepseek-flash \
    -e runta \
    -l 1 \
    --override-storage-mb 32768

Environment variables passed into the sandbox:
  - PAWCH_BIN: local path to compiled Linux `headless` binary (optional; uploaded into /usr/local/bin/pawch-headless)
  - PAWCH_API_BASE: OpenAI-compatible base URL (default: https://api.deepseek.com/v1)
  - PAWCH_API_KEY / DEEPSEEK_API_KEY / OPENAI_API_KEY: API key
  - PAWCH_MODEL: model override (falls back to Harbor model_name)
  - PAWCH_PROFILE: tool profile (`coding` default, or `full`)
"""

from __future__ import annotations

import asyncio
import gzip
import hashlib
import json
import lzma
import os
import shlex
import shutil
import tempfile
from pathlib import Path

from harbor.agents.installed.base import BaseInstalledAgent, with_prompt_template
from harbor.environments.base import BaseEnvironment
from harbor.models.agent.context import AgentContext

REMOTE_BIN = "/usr/local/bin/pawch-headless"
REMOTE_RESULT = "/tmp/pawch-result.json"
REMOTE_TRACE = "/tmp/pawch-trace.jsonl"
REMOTE_PROMPT = "/tmp/pawch-instruction.txt"
DEFAULT_LOCAL_BIN = Path.home() / ".cache" / "pawch-linux-target" / "release" / "headless"
COMPRESSION_PROBE = (
    "(command -v xz >/dev/null 2>&1 && echo xz) || "
    "(python3 -c 'import lzma' >/dev/null 2>&1 && echo pylzma) || "
    "(command -v gzip >/dev/null 2>&1 && echo gzip) || "
    "echo raw"
)

_UPLOAD_SEMAPHORES: dict[int, asyncio.Semaphore] = {}


def _get_upload_semaphore() -> asyncio.Semaphore:
    """Limit concurrent binary uploads to avoid saturating host uplink."""
    loop_id = id(asyncio.get_running_loop())
    sem = _UPLOAD_SEMAPHORES.get(loop_id)
    if sem is None:
        limit = max(1, int(os.environ.get("PAWCH_UPLOAD_CONCURRENCY", "2")))
        sem = asyncio.Semaphore(limit)
        _UPLOAD_SEMAPHORES[loop_id] = sem
    return sem


def _parse_compression(stdout: str | None) -> str:
    """Pick the best decompressor available inside the sandbox."""
    for line in reversed((stdout or "").splitlines()):
        choice = line.strip().lower()
        if choice in {"xz", "gzip", "pylzma", "raw"}:
            return choice
    return "raw"


def _compress_binary(local_bin: Path, fmt: str) -> Path:
    """Compress `local_bin` once into a cache shared by concurrent trials."""
    if fmt == "raw":
        return local_bin
    stat = local_bin.stat()
    key = hashlib.sha256(
        f"{local_bin.resolve()}|{stat.st_size}|{stat.st_mtime_ns}|{fmt}".encode()
    ).hexdigest()[:16]
    suffix = ".xz" if fmt in {"xz", "pylzma"} else ".gz"
    cache_dir = Path(tempfile.gettempdir()) / "pawch-harbor-cache"
    cache_dir.mkdir(parents=True, exist_ok=True)
    target = cache_dir / f"pawch-headless-{key}{suffix}"
    if target.is_file() and target.stat().st_size > 0:
        return target
    tmp = target.with_name(f"{target.name}.{os.getpid()}.tmp")
    try:
        if fmt in {"xz", "pylzma"}:
            with local_bin.open("rb") as src, lzma.open(
                tmp, "wb", format=lzma.FORMAT_XZ, preset=6
            ) as dst:
                shutil.copyfileobj(src, dst)
        else:
            with local_bin.open("rb") as src, gzip.open(
                tmp, "wb", compresslevel=6
            ) as dst:
                shutil.copyfileobj(src, dst)
        os.replace(tmp, target)
    finally:
        if tmp.exists():
            tmp.unlink()
    return target


def _decompress_command(fmt: str, remote_upload: str) -> str:
    quoted = shlex.quote(remote_upload)
    if fmt == "xz":
        return f"xz -dc {quoted}"
    if fmt == "gzip":
        return f"gzip -dc {quoted}"
    script = (
        "import lzma,shutil,sys; "
        "shutil.copyfileobj(lzma.open(sys.argv[1],'rb'), sys.stdout.buffer)"
    )
    return f"python3 -c {shlex.quote(script)} {quoted}"


class PawchHarborAgent(BaseInstalledAgent):
    # Runta 上传 27 MB 原始二进制偶发超过默认 360s 超时；adapter 压缩后上传
    # （xz ~7.7 MB / gzip ~11 MB），并把 setup 预算提到 900s。
    DEFAULT_SETUP_TIMEOUT_SEC = 900.0

    @staticmethod
    def name() -> str:
        return "pawch-agent"

    def version(self) -> str | None:
        return "2.7.0"

    async def install(self, environment: BaseEnvironment) -> None:
        """Upload the compiled Linux `pawch-headless` binary into the sandbox."""
        local_bin = Path(os.environ.get("PAWCH_BIN", str(DEFAULT_LOCAL_BIN)))
        if not local_bin.is_file():
            raise FileNotFoundError(
                f"pawch-headless binary not found at {local_bin}. "
                "Build it first or set PAWCH_BIN=/path/to/headless"
            )
        probe = await self.exec_as_root(environment, command=COMPRESSION_PROBE)
        fmt = _parse_compression(getattr(probe, "stdout", None))
        if fmt == "raw":
            async with _get_upload_semaphore():
                await environment.upload_file(source_path=local_bin, target_path=REMOTE_BIN)
            await self.exec_as_root(
                environment, command=f"chmod +x {shlex.quote(REMOTE_BIN)}"
            )
            return

        compressed = _compress_binary(local_bin, fmt)
        suffix = ".xz" if fmt in {"xz", "pylzma"} else ".gz"
        remote_upload = f"/tmp/pawch-headless-upload{suffix}"
        self.logger.info(
            "Uploading compressed pawch-headless (%s, %d -> %d bytes)",
            fmt,
            local_bin.stat().st_size,
            compressed.stat().st_size,
        )
        async with _get_upload_semaphore():
            await environment.upload_file(source_path=compressed, target_path=remote_upload)
        decomp = _decompress_command(fmt, remote_upload)
        await self.exec_as_root(
            environment,
            command=(
                f"{decomp} > {shlex.quote(REMOTE_BIN)} && "
                f"chmod +x {shlex.quote(REMOTE_BIN)} && "
                f"rm -f {shlex.quote(remote_upload)}"
            ),
        )

    @with_prompt_template
    async def run(
        self,
        instruction: str,
        environment: BaseEnvironment,
        context: AgentContext,
    ) -> None:
        api_base = os.environ.get("PAWCH_API_BASE", "https://api.deepseek.com/v1")
        model = os.environ.get("PAWCH_MODEL") or (
            self.model_name.split("/", 1)[-1] if self.model_name else "deepseek-flash"
        )
        profile = os.environ.get("PAWCH_PROFILE", "coding")
        max_steps = os.environ.get("PAWCH_MAX_STEPS", "80")
        timeout_secs = os.environ.get("PAWCH_TIMEOUT_SECS", "1800")

        api_key = (
            os.environ.get("PAWCH_API_KEY")
            or os.environ.get("DEEPSEEK_API_KEY")
            or os.environ.get("OPENAI_API_KEY")
            or ""
        )
        if not api_key:
            raise RuntimeError(
                "Missing API key: set PAWCH_API_KEY, DEEPSEEK_API_KEY, or OPENAI_API_KEY"
            )

        workspace = os.environ.get("PAWCH_WORKSPACE", "/testbed")
        no_compact = os.environ.get("PAWCH_NO_COMPACT", "").strip().lower() in {
            "1",
            "true",
            "yes",
        }
        compact_flag = " --no-compact" if no_compact else ""
        vision = os.environ.get("PAWCH_VISION", "").strip().lower() in {
            "1",
            "true",
            "yes",
        }
        vision_flag = " --vision" if vision else ""
        verify_pass = os.environ.get("PAWCH_VERIFY_PASS", "").strip().lower() in {
            "1",
            "true",
            "yes",
        }
        verify_flag = " --verify-pass" if verify_pass else ""
        provider = os.environ.get("PAWCH_PROVIDER", "").strip()
        provider_flag = f" --provider {shlex.quote(provider)}" if provider else ""
        thinking = os.environ.get("PAWCH_THINKING", "").strip()
        thinking_flag = f" --thinking {shlex.quote(thinking)}" if thinking else ""

        # 任务提示词走文件上传，不用 --prompt 放进命令行：避免 task 文本（如
        # "server.py"）出现在 headless 进程 cmdline 里，被 agent 自己的
        # `pkill -f server` 之类宽泛匹配误杀（2026-12-20 kv-store-grpc 曾无 trace
        # 地 exit 143，疑似此因）。
        prompt_path: Path | None = None
        try:
            fd, tmp_name = tempfile.mkstemp(prefix="pawch-instruction-", suffix=".txt")
            with os.fdopen(fd, "w", encoding="utf-8") as fh:
                fh.write(instruction)
            prompt_path = Path(tmp_name)
            os.chmod(prompt_path, 0o644)
            await environment.upload_file(
                source_path=prompt_path, target_path=REMOTE_PROMPT
            )
            cmd = (
                f"if [ ! -d {shlex.quote(workspace)} ]; then workspace=$(pwd); else workspace={shlex.quote(workspace)}; fi; "
                f"{shlex.quote(REMOTE_BIN)} "
                f"--workspace \"$workspace\" "
                f"--model {shlex.quote(model)} "
                f"--api-base {shlex.quote(api_base)} "
                f"--api-key-env PAWCH_API_KEY "
                f"--profile {shlex.quote(profile)} "
                f"--max-steps {shlex.quote(max_steps)} "
                f"--timeout-secs {shlex.quote(timeout_secs)} "
                f"--prompt-file {shlex.quote(REMOTE_PROMPT)} "
                f"--json-out {shlex.quote(REMOTE_RESULT)} "
                f"--trace-out {shlex.quote(REMOTE_TRACE)}"
                f"{compact_flag}"
                f"{vision_flag}"
                f"{verify_flag}"
                f"{provider_flag}"
                f"{thinking_flag}"
            )
            await self.exec_as_agent(
                environment, command=cmd, env={"PAWCH_API_KEY": api_key}
            )
        finally:
            if prompt_path is not None:
                try:
                    prompt_path.unlink()
                except OSError:
                    pass
            # 即使 agent 非零退出/超时/被杀，也把已完成部分的 result/trace 拉回来，
            # 否则异常题没有轨迹可诊断。
            await self._collect_outputs(environment, context)

    async def _collect_outputs(
        self, environment: BaseEnvironment, context: AgentContext
    ) -> None:
        """Pull JSON report & trace back into Harbor's trial log dir if available."""
        logs_dir = getattr(self, "logs_dir", None)
        if not logs_dir:
            return
        logs_path = Path(logs_dir)
        logs_path.mkdir(parents=True, exist_ok=True)
        for remote, local_name in (
            (REMOTE_RESULT, "pawch-result.json"),
            (REMOTE_TRACE, "pawch-trace.jsonl"),
        ):
            try:
                await environment.download_file(
                    source_path=remote, target_path=logs_path / local_name
                )
            except Exception:
                pass

        result_file = logs_path / "pawch-result.json"
        if result_file.is_file():
            try:
                data = json.loads(result_file.read_text(encoding="utf-8"))
                usage = data.get("usage", {})
                if hasattr(context, "n_input_tokens"):
                    context.n_input_tokens = usage.get("input_tokens")
                if hasattr(context, "n_output_tokens"):
                    context.n_output_tokens = usage.get("output_tokens")
                if hasattr(context, "n_cache_tokens"):
                    context.n_cache_tokens = usage.get("cache_read_tokens")
            except Exception:
                pass
