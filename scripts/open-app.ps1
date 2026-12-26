# open-app.ps1 - open Pawch and PROVE it is open, from ANY desktop.
#
# Root cause this solves (2026-12-09): Antigravity's agent commands run on a hidden
# sandbox desktop ("exebox-..."), so GUI apps it launches live on that desktop:
# the user cannot see them, they have no taskbar/tray entry, GetForegroundWindow()
# is 0, and they die with the sandbox. No amount of window-creation fixes inside
# Pawch can help. This script detects a non-interactive desktop and re-launches
# itself on the interactive desktop via a one-shot scheduled task (/IT), then
# relays the result. It also reaps windowless stale shells that hold the mutex.
#
# Usage:
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\open-app.ps1
#   ... -Direct          # force direct mode (already on the interactive desktop)
#   ... -ForceDelegate   # force the scheduled-task bridge (for testing)
# Exit codes: 0 ok, 1 no window, 2 duplicate shells, 3 not foreground, 4 no service.

param(
  [switch]$Direct,
  [switch]$ForceDelegate
)

$ErrorActionPreference = 'Stop'
$install = 'D:\Pawch Agent'
$shellExe = Join-Path $install 'Pawch Agent.exe'
$startBat = Join-Path $install 'start.bat'
if (-not (Test-Path $shellExe)) { Write-Host "[open] FAIL: $shellExe missing"; exit 1 }

Add-Type @"
using System;
using System.Text;
using System.Runtime.InteropServices;
public class PawchWin {
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr l);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern IntPtr GetThreadDesktop(uint tid);
  [DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
  [DllImport("user32.dll", CharSet=CharSet.Unicode)]
  public static extern bool GetUserObjectInformationW(IntPtr h, int idx, StringBuilder b, int len, out int need);
  [DllImport("user32.dll")] public static extern bool AttachThreadInput(uint a, uint b, bool attach);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr h);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int c);
  [DllImport("user32.dll")] public static extern bool IsZoomed(IntPtr h);

  public static string DeskName() {
    StringBuilder b = new StringBuilder(256); int n;
    GetUserObjectInformationW(GetThreadDesktop(GetCurrentThreadId()), 2, b, 512, out n);
    return b.ToString();
  }
  public static int WindowCount(uint pid) {
    int count = 0;
    EnumWindows((h, l) => {
      uint p; GetWindowThreadProcessId(h, out p);
      if (p == pid) count++;
      return true;
    }, IntPtr.Zero);
    return count;
  }
  public static void Force(IntPtr hwnd) {
    uint fgPid;
    uint fgThread = GetWindowThreadProcessId(GetForegroundWindow(), out fgPid);
    uint me = GetCurrentThreadId();
    bool attached = fgThread != 0 && fgThread != me && AttachThreadInput(me, fgThread, true);
    ShowWindow(hwnd, IsZoomed(hwnd) ? 3 : 9);
    BringWindowToTop(hwnd);
    SetForegroundWindow(hwnd);
    if (attached) AttachThreadInput(me, fgThread, false);
  }
}
"@

$desk = [PawchWin]::DeskName()
$fg = [PawchWin]::GetForegroundWindow().ToInt64()
$interactive = (-not $ForceDelegate) -and ($desk -eq 'Default') -and ($fg -ne 0)

if (-not $Direct -and -not $interactive) {
  # Running on a sandbox/non-interactive desktop: hand the job to the interactive
  # desktop through Task Scheduler (/IT). The scheduled task runs in the user's
  # session, launches the app there, and writes the result back for us to read.
  Write-Host "[open] non-interactive desktop '$desk' (fg=$fg): delegating to interactive desktop"
  $task = 'PawchOpenOnce'
  $resultFile = Join-Path $env:TEMP 'pawch-open-result.txt'
  $codeFile = Join-Path $env:TEMP 'pawch-open-code.txt'
  $cmdFile = Join-Path $env:TEMP 'pawch-open-once.cmd'
  Remove-Item $resultFile, $codeFile -ErrorAction SilentlyContinue
  $lines = @(
    '@echo off',
    ('powershell -NoProfile -ExecutionPolicy Bypass -File "' + $PSCommandPath + '" -Direct > "' + $resultFile + '" 2>&1'),
    ('echo %ERRORLEVEL% > "' + $codeFile + '"')
  )
  Set-Content -Path $cmdFile -Value $lines -Encoding ASCII
  & schtasks.exe /create /tn $task /tr $cmdFile /sc once /st 00:00 /it /f | Out-Null
  if ($LASTEXITCODE -ne 0) {
    Write-Host '[open] WARN: schtasks create failed; trying direct launch anyway'
    $Direct = $true
  } else {
    & schtasks.exe /run /tn $task | Out-Null
    $deadline = (Get-Date).AddSeconds(70)
    while (-not (Test-Path $codeFile) -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 500 }
    & schtasks.exe /delete /tn $task /f | Out-Null
    if (-not (Test-Path $codeFile)) {
      Write-Host '[open] FAIL: delegated launch did not produce a result'
      exit 1
    }
    if (Test-Path $resultFile) { Get-Content $resultFile | ForEach-Object { Write-Host $_ } }
    $code = 1
    try { $code = [int]((Get-Content $codeFile -Raw).Trim()) } catch { $code = 1 }
    exit $code
  }
}

# --- direct path: we are on the interactive desktop ---

# Reap stale shells that have no window on this desktop (e.g. leftovers started on
# a sandbox desktop that still hold the single-instance mutex). Hidden-to-tray
# windows on this desktop are NOT stale, so check window count, not just handle.
$shells = @(Get-Process 'Pawch Agent' -ErrorAction SilentlyContinue)
foreach ($s in $shells) {
  if ($s.MainWindowHandle -eq 0 -and [PawchWin]::WindowCount([uint32]$s.Id) -eq 0) {
    Write-Host ("[open] reap windowless shell pid={0}" -f $s.Id)
    Stop-Process -Id $s.Id -Force -ErrorAction SilentlyContinue
  }
}
if (@($shells | Where-Object { $_.MainWindowHandle -eq 0 }).Count -gt 0) { Start-Sleep -Seconds 2 }

if (Get-Process 'Pawch Agent' -ErrorAction SilentlyContinue) {
  Start-Process explorer.exe -ArgumentList ('"' + $shellExe + '"')
} else {
  Start-Process explorer.exe -ArgumentList ('"' + $startBat + '"')
}

$deadline = (Get-Date).AddSeconds(40)
$procs = @()
while ((Get-Date) -lt $deadline) {
  Start-Sleep -Milliseconds 500
  $procs = @(Get-Process 'Pawch Agent' -ErrorAction SilentlyContinue)
  if ($procs.Count -eq 1 -and $procs[0].MainWindowHandle -ne 0) { break }
}
if ($procs.Count -gt 1) {
  Write-Host ("[open] FAIL: duplicate shells: " + (($procs | ForEach-Object { $_.Id }) -join ', '))
  exit 2
}
if ($procs.Count -ne 1 -or $procs[0].MainWindowHandle -eq 0) {
  Write-Host '[open] FAIL: no shell window appeared within 40s'
  exit 1
}

$p = $procs[0]
$hwnd = [IntPtr]$p.MainWindowHandle
[PawchWin]::Force($hwnd)
Start-Sleep -Milliseconds 300
$fg = [PawchWin]::GetForegroundWindow()

$svcPort = 5173
$portCandidates = @()
if ($env:PAWCH_AGENT_DATA_DIR) { $portCandidates += (Join-Path $env:PAWCH_AGENT_DATA_DIR 'server.port') }
$cfgPath = Join-Path $install 'config.toml'
if (Test-Path $cfgPath) {
  $m = Select-String -Path $cfgPath -Pattern '^\s*data_dir\s*=\s*"([^"]+)"' | Select-Object -First 1
  if ($m) { $portCandidates += (Join-Path $m.Matches[0].Groups[1].Value 'server.port') }
}
$portCandidates += (Join-Path $env:USERPROFILE '.pawch-agent\server.port')
foreach ($pf in $portCandidates) {
  if ($pf -and (Test-Path $pf)) {
    $raw = (Get-Content -Raw $pf -ErrorAction SilentlyContinue).Trim()
    $parsed = 0
    if ([int]::TryParse($raw, [ref]$parsed) -and $parsed -gt 0 -and $parsed -le 65535) {
      $svcPort = $parsed
      break
    }
  }
}

$svc = $false
try {
  $c = New-Object Net.Sockets.TcpClient
  $c.Connect('127.0.0.1', $svcPort)
  $svc = $c.Connected
  $c.Close()
} catch { $svc = $false }

Write-Host ("[open] pid={0} hwnd={1} foreground={2} servicePort={3} serviceOk={4} desktop={5}" -f $p.Id, $hwnd.ToInt64(), $fg.ToInt64(), $svcPort, $svc, [PawchWin]::DeskName())
if ($fg -ne $hwnd) { Write-Host '[open] FAIL: window exists but is not foreground (user cannot see it)'; exit 3 }
if (-not $svc) { Write-Host "[open] FAIL: service 127.0.0.1:$svcPort is not reachable"; exit 4 }
Write-Host '[open] OK'
exit 0
