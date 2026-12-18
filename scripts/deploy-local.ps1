# deploy-local.ps1 - build everything, deploy to the local install, rebuild the
# installer, restart, and verify. One command replaces the manual chain that
# agents kept half-doing (build but no deploy / deploy but no package).
#
# Usage:
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\deploy-local.ps1
#   ... -SkipInstaller     # quick iteration: skip the Setup rebuild
#   ... -SkipFrontend      # only Rust/shell changed
#   ... -SkipRust          # only frontend/shell changed
#   ... -SkipShell         # only frontend/service changed (keeps current shell)
#   ... -NoRestart         # deploy only, do not start/verify (rarely correct)
#
# What it does, in order:
#   1. stop shell, stop service
#   2. npm run build in web/ and mirror web\dist to D:\Pawch Agent\web\dist
#   3. scripts\build-release.bat and copy pawch-agent.exe
#   4. scripts\build-desktop.bat and copy "Pawch Agent.exe"
#   5. scripts\build-installer.ps1 and copy Setup to dist\Pawch-Agent-Setup-<ver>.exe
#   6. scripts\open-app.ps1 (single instance + foreground + service check)
# Any failing step exits non-zero; never reports success on a partial deploy.

param(
  [switch]$SkipFrontend,
  [switch]$SkipRust,
  [switch]$SkipShell,
  [switch]$SkipInstaller,
  [switch]$NoRestart,
  [switch]$UiOnly # 纯 UI 迭代：只构建前端 + 镜像 + reload 壳页面（秒级），不重建 Rust/壳/安装包
)

if ($UiOnly) {
  $SkipRust = $true
  $SkipShell = $true
  $SkipInstaller = $true
}

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$install = 'D:\Pawch Agent'
if (-not (Test-Path (Join-Path $install 'pawch-agent.exe'))) {
  Write-Host "[deploy] FAIL: install dir missing: $install"
  exit 1
}
$target = $env:PAWCH_TARGET_DIR
if (-not $target) { $target = if (Test-Path 'D:\pawch-build') { 'D:\pawch-build\target' } else { Join-Path $repo 'target' } }
$cargoHead = Get-Content (Join-Path $root 'Cargo.toml') -TotalCount 6
$ver = ($cargoHead | Select-String -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value

function Step($m) { Write-Host "[deploy] $m" -ForegroundColor Cyan }
function Die($m) { Write-Host "[deploy] FAIL: $m" -ForegroundColor Red; exit 1 }

Step "install=$install version=$ver target=$target"

if (-not $SkipShell) {
  Step 'stop shell'
  Get-Process 'Pawch Agent' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
  Start-Sleep -Seconds 2
}
if (-not $SkipRust) {
  Step 'stop service'
  & (Join-Path $install 'pawch-agent.exe') stop 2>$null | Out-Null
  Start-Sleep -Seconds 3
}

if (-not $SkipFrontend) {
  Step 'build frontend'
  Push-Location (Join-Path $root 'web')
  & npm run build
  $rc = $LASTEXITCODE
  Pop-Location
  if ($rc -ne 0) { Die 'frontend build failed' }
  Step 'mirror web/dist -> install'
  & robocopy (Join-Path $root 'web\dist') (Join-Path $install 'web\dist') /MIR /NFL /NDL /NJH /NJS /NP | Out-Null
  if ($LASTEXITCODE -ge 8) { Die 'robocopy web/dist failed' }
  $a = (Get-FileHash (Join-Path $root 'web\dist\index.html')).Hash
  $b = (Get-FileHash (Join-Path $install 'web\dist\index.html')).Hash
  if ($a -ne $b) { Die 'installed index.html does not match web/dist' }
  Step "frontend verified ($a)"
  # Frontend-only deploy (-SkipShell) keeps the old page in memory; reload it so the
  # running window actually shows the new build.
  if (Get-Process 'Pawch Agent' -ErrorAction SilentlyContinue) {
    Step 'reload running shell page'
    & node (Join-Path $root 'scripts\reload-shell.mjs')
    if ($LASTEXITCODE -ne 0) { Write-Host '[deploy] WARN: shell reload failed (will be restarted by open-app if needed)' }
  }
}

if (-not $SkipRust) {
  Step 'build service'
  & cmd.exe /c ('"' + (Join-Path $root 'scripts\build-release.bat') + '"')
  if ($LASTEXITCODE -ne 0) { Die 'service build failed' }
  Step 'copy service exe'
  Copy-Item (Join-Path $target 'release\pawch-agent.exe') (Join-Path $install 'pawch-agent.exe') -Force
}

if (-not $SkipShell) {
  Step 'build shell'
  & cmd.exe /c ('"' + (Join-Path $root 'scripts\build-desktop.bat') + '"')
  if ($LASTEXITCODE -ne 0) { Die 'shell build failed' }
  Step 'copy shell exe'
  Copy-Item (Join-Path $target 'release\Pawch Agent.exe') (Join-Path $install 'Pawch Agent.exe') -Force
}

if (-not $SkipInstaller) {
  Step 'rebuild installer'
  & powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $root 'scripts\build-installer.ps1')
  if ($LASTEXITCODE -ne 0) { Die 'installer build failed' }
  $setupSrc = Join-Path $root 'dist-installer\Pawch Agent Setup\Pawch Agent Setup.exe'
  if (-not (Test-Path $setupSrc)) { Die 'Setup.exe missing after build' }
  $setupDst = Join-Path $root ("dist\Pawch-Agent-Setup-$ver.exe")
  Copy-Item $setupSrc $setupDst -Force
  $mb = [math]::Round((Get-Item $setupDst).Length / 1MB, 1)
  $sha = (Get-FileHash $setupDst -Algorithm SHA256).Hash.ToLower()
  Step "installer -> $setupDst ($mb MB, sha256=$sha)"
}

if (-not $NoRestart) {
  Step 'start and verify app'
  & powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $root 'scripts\open-app.ps1')
  if ($LASTEXITCODE -ne 0) { Die 'app did not open/verify' }
}

Step 'done'
exit 0
