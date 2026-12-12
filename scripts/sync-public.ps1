# sync-public.ps1 - assemble the public mirror tree from the current HEAD and the
# existing public-only files, then advance the local branch public/main.
#
# What the public tree is (see docs/发布流程.md):
#   - everything in HEAD EXCEPT: .zcode/, .zcodeignore, AGENTS.md, HANDOFF.md,
#     docs/public-README.md, and every doc other than api.md / jsonl-schema.md /
#     plugin-contract-v1.md
#   - site/ is published (pages, css/js, referenced demo assets), but
#     site/assets/img/materials/ and unreferenced ui-* / feat-* / shot-* old shots are excluded
#   - README.md replaced by docs/public-README.md
#   - docs/assets/* kept from the existing public tree (they are public-only files)
#
# It never pushes: pushing needs explicit user consent. Use -Push only after the user
# agreed, or run `git push public public/main:main` yourself.
#
# Usage:
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\sync-public.ps1 -DryRun
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\sync-public.ps1 -Message "release: v1.9.3 mirror"
#   ... -Push    # only with explicit consent

param(
  [string]$Message = "",
  [switch]$DryRun,
  [switch]$Push
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
$oldIndex = $env:GIT_INDEX_FILE
$idx = Join-Path $env:TEMP ("pawch-public-index-" + [guid]::NewGuid().ToString('N'))
try {
  if (-not $Message) {
    $head = Get-Content 'Cargo.toml' -TotalCount 6
    $ver = ($head | Select-String -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
    $Message = "release: v$ver mirror"
  }
  $oldTip = (& git rev-parse public/main).Trim()
  Write-Host "[public] base $oldTip"

  $env:GIT_INDEX_FILE = $idx
  & git read-tree public/main
  if ($LASTEXITCODE -ne 0) { throw 'git read-tree failed' }

  $all = @(& git ls-tree -r --name-only HEAD)
  $keepDocs = @('docs/api.md', 'docs/jsonl-schema.md', 'docs/plugin-contract-v1.md')
  $excludeFiles = @('.zcodeignore', 'AGENTS.md', 'HANDOFF.md', 'docs/public-README.md')
  # Publish site source, but keep internal materials and unreferenced old shots out.
  $siteExclude = @(
    'site/assets/img/materials/',
    'site/assets/img/ui-',
    'site/assets/img/feat-',
    'site/assets/img/shot-',
    'site/assets/img/favicon.svg'
  )
  # Parse docs/assets/* images actually referenced by public-README.md.
  $readmeText = (& git show 'HEAD:docs/public-README.md') -join "`n"
  $readmeAssets = New-Object 'System.Collections.Generic.HashSet[string]'
  foreach ($m in [regex]::Matches($readmeText, 'docs/assets/[A-Za-z0-9._-]+')) {
    [void]$readmeAssets.Add($m.Value)
  }
  $publish = New-Object 'System.Collections.Generic.HashSet[string]'
  foreach ($p in $all) {
    if ($p.StartsWith('.zcode/')) { continue }
    if ($excludeFiles -contains $p) { continue }
    if ($p.StartsWith('site/')) {
      $dropSite = $false
      foreach ($ex in $siteExclude) {
        if ($p.StartsWith($ex)) { $dropSite = $true; break }
      }
      if ($dropSite) { continue }
    }
    if ($p.StartsWith('docs/')) {
      if ($p.StartsWith('docs/assets/')) {
        if (-not $readmeAssets.Contains($p)) { continue }
      } elseif ($keepDocs -notcontains $p) {
        continue
      }
    }
    [void]$publish.Add($p)
  }

  foreach ($p in $publish) {
    $line = @(& git ls-tree HEAD -- $p)
    if (-not $line -or -not $line[0]) { continue }
    $cols = ($line[0] -split "`t")[0] -split '\s+'
    $mode = $cols[0]; $hash = $cols[2]
    & git update-index --add --cacheinfo "$mode,$hash,$p"
    if ($LASTEXITCODE -ne 0) { throw "update-index failed: $p" }
  }

  $readme = (& git rev-parse 'HEAD:docs/public-README.md').Trim()
  & git update-index --add --cacheinfo "100644,$readme,README.md"
  if ($LASTEXITCODE -ne 0) { throw 'README.md update failed' }

  # Keep public-only files, prune everything else the public tree had.
  $keep = New-Object 'System.Collections.Generic.HashSet[string]'
  foreach ($p in $publish) { [void]$keep.Add($p) }
  [void]$keep.Add('README.md')
  # Keep only docs/assets/* images actually referenced by public-README.md.
  foreach ($a in @(& git ls-tree -r --name-only public/main docs/assets)) {
    if ($a -and $readmeAssets.Contains($a)) { [void]$keep.Add($a) }
  }
  foreach ($p in @(& git ls-files)) {
    if (-not $keep.Contains($p)) { & git update-index --force-remove -- $p }
  }

  $tree = (& git write-tree).Trim()
  Write-Host "[public] tree $tree"
  if ($DryRun) {
    Write-Host '[public] dry run, diff vs current public/main:'
    & git diff --stat $oldTip $tree
    $leaks = @(& git ls-tree -r --name-only $tree | Where-Object {
        $_ -like 'site/assets/img/materials/*' -or
        $_ -like 'site/assets/img/ui-*' -or
        $_ -like 'site/assets/img/feat-*' -or
        $_ -like 'site/assets/img/shot-*'
      })
    if ($leaks.Count -gt 0) {
      Write-Host '[public] ERROR: internal site assets leaked into the tree'
      $leaks | ForEach-Object { Write-Host "  $_" }
      exit 1
    }
    if (@(& git ls-tree -r --name-only $tree | Where-Object { $_ -like 'site/*' }).Count -eq 0) {
      Write-Host '[public] ERROR: site/ missing from the tree'
      exit 1
    }
    Write-Host '[public] dry run ok (no commit written)'
    exit 0
  }

  $commit = (& git commit-tree $tree -p $oldTip -m $Message).Trim()
  & git update-ref refs/heads/public/main $commit
  if ($LASTEXITCODE -ne 0) { throw 'update-ref failed' }
  Write-Host "[public] public/main -> $commit"
  & git log -1 --format='%h %ad %s' --date=format:'%m-%d %H:%M' public/main | Write-Host

  if ($Push) {
    & git push public public/main:main
    if ($LASTEXITCODE -ne 0) { throw 'git push public failed' }
    Write-Host '[public] pushed to public/main'
  } else {
    Write-Host '[public] not pushed (needs explicit user consent; rerun with -Push or use git push)'
  }
}
finally {
  $env:GIT_INDEX_FILE = $oldIndex
  Remove-Item $idx -Force -ErrorAction SilentlyContinue
  Pop-Location
}
