# pre-release-check.ps1 - 发版前本地全量质量门（与 .github/workflows/ci.yml 100% 对齐）
#
# 用法：
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\pre-release-check.ps1
#
# 任一步失败即非零退出，避免推上公开仓后才被 CI 拦下。

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

function Step($m) { Write-Host "`n=== [pre-release] $m ===" -ForegroundColor Cyan }
function RunChecked($label, [scriptblock]$fn) {
  Step $label
  & $fn
  if ($LASTEXITCODE -ne 0) {
    Write-Host "[pre-release] FAIL: $label (exit=$LASTEXITCODE)" -ForegroundColor Red
    exit $LASTEXITCODE
  }
}

RunChecked '1/10 版本号一致性校验' { powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check-versions.ps1 }
RunChecked '2/10 Rust 格式检查 (rustfmt)' { cargo fmt --all -- --check }
RunChecked '3/10 Rust clippy (-D warnings)' { cmd /c scripts\run-clippy.bat --all-targets -- -D warnings }
RunChecked '4/10 Rust 全量单测' { cmd /c scripts\run-tests.bat }
RunChecked '5/10 端到端冒烟 (e2e_smoke)' { node scripts/e2e_smoke.mjs }
RunChecked '6/10 确定性 eval 回放 (eval_replay)' { node scripts/eval_replay.mjs }
RunChecked '7/10 前端 check + test + build' {
  Push-Location (Join-Path $root 'web')
  try {
    npm run check
    if ($LASTEXITCODE -ne 0) { return }
    npm test
    if ($LASTEXITCODE -ne 0) { return }
    npm run build
  } finally {
    Pop-Location
  }
}
RunChecked '8/10 前端静态检查 (fetch / md_css)' {
  node scripts/check_fetch_json.mjs
  if ($LASTEXITCODE -ne 0) { return }
  node scripts/check_md_css.mjs
}
RunChecked '9/10 供应链审计 (主 crate，先刷新库)' {
  cargo deny fetch advisories
  if ($LASTEXITCODE -ne 0) { return }
  cargo deny check
}
RunChecked '10/10 供应链审计 (desktop 壳)' {
  Push-Location (Join-Path $root 'desktop')
  try {
    cargo deny --config ../deny.toml check
  } finally {
    Pop-Location
  }
}

Write-Host "`n=== [pre-release] ALL CHECKS PASSED ===" -ForegroundColor Green
