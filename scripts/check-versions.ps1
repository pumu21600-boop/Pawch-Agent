<#
.SYNOPSIS
  校验仓库版本号一致性：根 Cargo.toml、desktop/Cargo.toml、desktop/tauri.conf.json，
  以及可选的 Git Tag（如 -ExpectedTag v2.4.0）。
#>
param(
  [string]$ExpectedTag = ""
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot

function Read-CargoVersion([string]$path) {
  $inPkg = $false
  foreach ($line in Get-Content -LiteralPath $path -Encoding UTF8) {
    if ($line -match '^\s*\[([^\]]+)\]\s*$') {
      $inPkg = ($Matches[1].Trim() -eq 'package')
      continue
    }
    if ($inPkg -and $line -match '^\s*version\s*=\s*"([^"]+)"') {
      return $Matches[1].Trim()
    }
  }
  throw "未在 $path 的 [package] 中找到 version"
}

$rootVer    = Read-CargoVersion (Join-Path $root 'Cargo.toml')
$desktopVer = Read-CargoVersion (Join-Path $root 'desktop\Cargo.toml')
$tauriJson  = Get-Content -LiteralPath (Join-Path $root 'desktop\tauri.conf.json') -Raw -Encoding UTF8 | ConvertFrom-Json
$tauriVer   = [string]$tauriJson.version

$entries = @(
  @{ Name = 'Cargo.toml';              Version = $rootVer },
  @{ Name = 'desktop/Cargo.toml';      Version = $desktopVer },
  @{ Name = 'desktop/tauri.conf.json'; Version = $tauriVer }
)

if ($ExpectedTag) {
  $tagVer = $ExpectedTag.Trim() -replace '^v', ''
  $entries += @{ Name = "tag ($ExpectedTag)"; Version = $tagVer }
}

$expected = $entries[0].Version
$mismatch = @($entries | Where-Object { $_.Version -ne $expected })

foreach ($e in $entries) {
  Write-Host ("  {0,-26} = {1}" -f $e.Name, $e.Version)
}

if ($mismatch.Count -gt 0) {
  Write-Error "版本号不一致！请统一同步为 $expected 后再继续。"
  exit 1
}

Write-Host "[check-versions] OK ($expected)"
