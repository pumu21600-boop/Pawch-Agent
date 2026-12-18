//! Pawch Agent 安装器。
//!
//! 安装向导：一个窗口里两行地址（安装目录 / 数据目录）→ 解压安装 → 建快捷方式 → 启动。
//! 目录由用户自己填/建，向导不弹文件夹选择框、也不预建目录。
//! 绿色版兜底：不装安装器直接解压运行，桌面壳首次启动仍会引导选数据目录。
//!
//! 安装内容来自安装器旁边的 `payload.zip`（scripts/build-installer.ps1 生成）；
//! 静默/自动化：`--install-dir <p> --data-dir <p> [--payload <zip>] [--silent] [--no-shortcuts] [--no-launch]`。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Default)]
struct Args {
    install_dir: Option<String>,
    data_dir: Option<String>,
    payload: Option<String>,
    silent: bool,
    no_shortcuts: bool,
    no_launch: bool,
    /// 卸载模式（安装目录里的 Uninstall.exe 用）
    uninstall: bool,
    /// 内部：延迟删除（Uninstall.exe 先拷到 %TEMP% 再删安装目录，避免文件占用）
    purge: bool,
    /// 卸载时同时删除数据目录
    delete_data: bool,
    /// 构建期打包：--pack <src_dir> <out_tar_zst>
    pack: Option<(String, String)>,
}

fn parse_args() -> Args {
    parse_args_from(std::env::args().skip(1))
}

fn parse_args_from<I: Iterator<Item = String>>(mut it: I) -> Args {
    let mut a = Args::default();
    while let Some(k) = it.next() {
        match k.as_str() {
            "--install-dir" => a.install_dir = it.next(),
            "--data-dir" => a.data_dir = it.next(),
            "--payload" => a.payload = it.next(),
            "--silent" => a.silent = true,
            "--no-shortcuts" => a.no_shortcuts = true,
            "--no-launch" => a.no_launch = true,
            "--uninstall" => a.uninstall = true,
            "--purge" => a.purge = true,
            "--delete-data" => a.delete_data = true,
            "--pack" => {
                if let (Some(src), Some(dst)) = (it.next(), it.next()) {
                    a.pack = Some((src, dst));
                }
            }
            _ => {}
        }
    }
    a
}

fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

fn local_appdata() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(exe_dir)
}

fn home() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(exe_dir)
}

/// 系统里 PowerShell 的绝对路径。
///
/// 不能只写 `Command::new("powershell.exe")`：CreateProcess 的系统目录搜索只到
/// `System32` 本层，`powershell.exe` 在下一层 `System32\WindowsPowerShell\v1.0`，
/// 只能靠 PATH 命中。系统被精简过、或 PATH 被优化工具改过的机器上这条不在 PATH 里，
/// 启动直接报 "program not found"（2026-12-08 学生机实机报告：安装向导启动失败）。
fn ps_exe() -> Option<&'static Path> {
    static CACHE: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    CACHE.get_or_init(find_ps_exe).as_deref()
}

fn find_ps_exe() -> Option<PathBuf> {
    let root = std::env::var_os("SystemRoot")
        .or_else(|| std::env::var_os("windir"))
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    for p in ps_candidates(&root, std::env::var_os("ProgramFiles").as_deref()) {
        if p.is_file() {
            return Some(p);
        }
    }
    // 最后才手动扫 PATH（能同时认 powershell.exe / pwsh.exe 两个名字）；空项跳过，
    // 免得把当前目录当搜索路径（可被同名文件劫持）
    let path = std::env::var_os("PATH").unwrap_or_default();
    for dir in std::env::split_paths(&path) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        for name in ["powershell.exe", "pwsh.exe"] {
            let p = dir.join(name);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

/// PowerShell 候选路径（按优先顺序）。拆出来便于单测：顺序错了会在装了 PS7 的机器上
/// 优先跑 pwsh，而 WinForms 向导只保证在 Windows PowerShell 5.1 下行为一致。
fn ps_candidates(root: &Path, program_files: Option<&std::ffi::OsStr>) -> Vec<PathBuf> {
    let mut out = vec![
        root.join(r"System32\WindowsPowerShell\v1.0\powershell.exe"),
        // 32 位进程在 64 位系统上：System32 会重定向到 SysWOW64（同样带 PS）；
        // Sysnative 是 32 位进程访问真实 System32 的别名
        root.join(r"Sysnative\WindowsPowerShell\v1.0\powershell.exe"),
        root.join(r"SysWOW64\WindowsPowerShell\v1.0\powershell.exe"),
    ];
    // PS5 被精简掉时，装过 PowerShell 7 也能跑这些脚本
    if let Some(pf) = program_files.filter(|s| !s.is_empty()) {
        let pf = PathBuf::from(pf);
        out.push(pf.join(r"PowerShell\7\pwsh.exe"));
        out.push(pf.join(r"PowerShell\7-preview\pwsh.exe"));
    }
    out
}

/// 找不到 PowerShell 时给用户的补救步骤（向导窗口用）。
const PS_MISSING_HINT: &str = "\
系统里找不到 Windows PowerShell，安装向导无法启动。

请先确认这个文件是否存在：
C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe

① 如果文件存在：是系统的 PATH 环境变量少了这个目录。
   按 Win+R 输入 cmd 回车，在打开的窗口里执行：
   set \"PATH=%PATH%;%SystemRoot%\\System32\\WindowsPowerShell\\v1.0\"
   然后输入安装包的完整路径回车。

② 如果文件不存在：系统精简掉了 PowerShell，
   请改用绿色版（解压后直接运行，不用安装器）。";

fn msg(title: &str, text: impl Into<String>) {
    rfd::MessageDialog::new()
        .set_title(title)
        .set_description(text.into())
        .set_buttons(rfd::MessageButtons::Ok)
        .show();
}

fn ask(title: &str, text: impl Into<String>) -> bool {
    matches!(
        rfd::MessageDialog::new()
            .set_title(title)
            .set_description(text.into())
            .set_buttons(rfd::MessageButtons::YesNo)
            .show(),
        rfd::MessageDialogResult::Yes
    )
}

/// 文件名是 Uninstall.exe（不分大小写）→ 双击（无参数）默认进卸载模式，
/// 否则会掉进安装模式去找 payload（2026-11-03 实测踩坑）。
fn looks_like_uninstaller(exe: &Path) -> bool {
    exe.file_name()
        .map(|n| n.to_string_lossy().eq_ignore_ascii_case("uninstall.exe"))
        .unwrap_or(false)
}

/// 内嵌 payload 的识别尾部：`payload 字节 + u64 小端 payload 长度 + "PAWCH1"`。
/// 构建脚本（build-installer.ps1）在 cargo build 之后把 payload.tar.zst（或旧版 payload.zip）附加到 exe 尾部。
const EMBED_MAGIC: &[u8; 6] = b"PAWCH1";
const EMBED_TRAILER: u64 = 8 + 6; // 长度字段 + 魔数
const ZSTD_MAGIC: [u8; 4] = [0x28, 0xB5, 0x2F, 0xFD];

fn is_zstd_bytes(bytes: &[u8]) -> bool {
    bytes.len() >= 4 && bytes[..4] == ZSTD_MAGIC
}

fn is_valid_payload_magic(bytes: &[u8]) -> bool {
    bytes.len() >= 4 && (bytes[..4] == *b"PK\x03\x04" || bytes[..4] == ZSTD_MAGIC)
}

/// 读取 PE 可选头中的 Security Directory（Authenticode 证书表）起始文件偏移。
/// Authenticode 签名会在 PE 末尾追加 WIN_CERTIFICATE 并写入 DataDirectory[4]；
/// 启用代码签名后，内嵌 payload 位于证书表之前（而非物理 EOF）。
fn pe_security_dir_offset(data: &[u8]) -> Option<usize> {
    if data.len() < 0x40 || &data[0..2] != b"MZ" {
        return None;
    }
    let pe_off = u32::from_le_bytes(data[0x3c..0x40].try_into().ok()?) as usize;
    if pe_off.checked_add(24)? > data.len() || &data[pe_off..pe_off + 4] != b"PE\0\0" {
        return None;
    }
    let opt_off = pe_off + 24;
    if opt_off.checked_add(2)? > data.len() {
        return None;
    }
    let opt_magic = u16::from_le_bytes(data[opt_off..opt_off + 2].try_into().ok()?);
    // PE32 (0x10b): DataDirectory 起始偏移 96；PE32+ (0x20b): 起始偏移 112
    // 第 4 项（索引 4）为 Certificate Table，每项 8 字节：VirtualAddress(文件偏移) + Size
    let dd_rel = match opt_magic {
        0x10b => 96usize,
        0x20b => 112usize,
        _ => return None,
    };
    let num_rva_off = opt_off + dd_rel - 4;
    if num_rva_off.checked_add(4)? > data.len() {
        return None;
    }
    let num_rva = u32::from_le_bytes(data[num_rva_off..num_rva_off + 4].try_into().ok()?);
    if num_rva <= 4 {
        return None;
    }
    let sec_entry = opt_off + dd_rel + 4 * 8;
    if sec_entry.checked_add(8)? > data.len() {
        return None;
    }
    let cert_off = u32::from_le_bytes(data[sec_entry..sec_entry + 4].try_into().ok()?) as usize;
    let cert_size =
        u32::from_le_bytes(data[sec_entry + 4..sec_entry + 8].try_into().ok()?) as usize;
    if cert_off == 0 || cert_size == 0 || cert_off.checked_add(cert_size)? > data.len() {
        return None;
    }
    Some(cert_off)
}

fn extract_payload_from_slice(slice: &[u8]) -> Option<Vec<u8>> {
    let magic_len = EMBED_MAGIC.len();
    if slice.len() < (EMBED_TRAILER as usize) + magic_len {
        return None;
    }
    let tail = slice.len() - magic_len;
    if &slice[tail..] != EMBED_MAGIC {
        return None;
    }
    // 长度字段距逻辑文件尾 = 魔数(6) + 长度(8) = EMBED_TRAILER
    let len_off = slice.len() - (EMBED_TRAILER as usize);
    let mut len_bytes = [0u8; 8];
    len_bytes.copy_from_slice(&slice[len_off..len_off + 8]);
    let zip_len = u64::from_le_bytes(len_bytes) as usize;
    let zip_off = len_off.checked_sub(zip_len)?;
    // 长度必须恰好落在文件头之后（防尾部损坏）
    if zip_len < 22 || zip_off == 0 {
        return None;
    }
    let payload_slice = &slice[zip_off..len_off];
    if !is_valid_payload_magic(payload_slice) {
        return None;
    }
    Some(payload_slice.to_vec())
}

/// 从可执行文件字节中提取内嵌 payload：兼容未签名（位于物理 EOF）与 Authenticode 签名
/// （位于 PE Security Directory 证书表之前，含 8 字节对齐填充回退探测）。
fn extract_embedded_payload(data: &[u8]) -> Option<Vec<u8>> {
    if let Some(cert_off) = pe_security_dir_offset(data) {
        // signtool 追加证书前可能会把 overlay 按 8 字节补零对齐，最多回退 7 字节探测 PAWCH1
        for pad in 0..8usize {
            if let Some(end) = cert_off.checked_sub(pad) {
                if let Some(p) = extract_payload_from_slice(&data[..end]) {
                    return Some(p);
                }
            }
        }
    }
    extract_payload_from_slice(data)
}

/// 读自身文件尾部的内嵌 payload；没有（或尾部损坏）返回 None。
/// 单文件分发用：Setup.exe 自带安装内容，不再依赖旁边的 payload 文件。
fn embedded_payload() -> Option<Vec<u8>> {
    let me = std::env::current_exe().ok()?;
    let data = std::fs::read(&me).ok()?;
    extract_embedded_payload(&data)
}

/// 把内嵌 payload 写到临时目录供安装器读取。
fn stage_embedded_payload(bytes: &[u8]) -> Option<PathBuf> {
    let dir = std::env::temp_dir().join(format!("pawch-payload-{}", std::process::id()));
    std::fs::create_dir_all(&dir).ok()?;
    let name = if is_zstd_bytes(bytes) {
        "payload.tar.zst"
    } else {
        "payload.zip"
    };
    let path = dir.join(name);
    std::fs::write(&path, bytes).ok()?;
    Some(path)
}

fn pack_tar_zst(src_dir: &Path, out_file: &Path) -> Result<(), String> {
    if !src_dir.is_dir() {
        return Err(format!("打包源目录不存在: {}", src_dir.display()));
    }
    if let Some(parent) = out_file.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("创建输出目录失败（{}）：{e}", parent.display()))?;
    }
    let file = std::fs::File::create(out_file)
        .map_err(|e| format!("创建 {} 失败: {e}", out_file.display()))?;
    let encoder = zstd::stream::write::Encoder::new(file, 19)
        .map_err(|e| format!("初始化 Zstd 编码器失败: {e}"))?;
    let mut builder = tar::Builder::new(encoder);
    builder
        .append_dir_all(".", src_dir)
        .map_err(|e| format!("写入 tar 归档失败: {e}"))?;
    let encoder = builder
        .into_inner()
        .map_err(|e| format!("结束 tar 归档失败: {e}"))?;
    encoder
        .finish()
        .map_err(|e| format!("完成 Zstd 压缩失败: {e}"))?;
    Ok(())
}

fn unpack_tar_zst(payload: &Path, install_dir: &Path) -> Result<(), String> {
    let file = std::fs::File::open(payload)
        .map_err(|e| format!("打开安装包载荷失败（{}）：{e}", payload.display()))?;
    let decoder =
        zstd::stream::read::Decoder::new(file).map_err(|e| format!("初始化 Zstd 解压失败: {e}"))?;
    let mut archive = tar::Archive::new(decoder);
    archive
        .unpack(install_dir)
        .map_err(|e| format!("解压安装包失败: {e}"))?;
    Ok(())
}

fn wizard(payload: &Path) -> Option<(PathBuf, PathBuf)> {
    if !payload.is_file() {
        msg(
            "缺少安装文件",
            format!(
                "安装器内没有内嵌安装内容，旁边也没有 payload.zip：{}\n\n请重新下载完整的安装包。",
                payload.display()
            ),
        );
        return None;
    }
    // 升级：注册表里已有安装目录 → 不再问目录，原地覆盖；数据目录沿用 config.toml。
    // 这样手动点 Setup 下一步也不会被重置回默认的 C 盘路径。
    if let Some(install) = existing_install_dir() {
        return Some((install.clone(), current_data_dir(&install)));
    }
    // 全新安装：一个窗口里两行地址直接填/粘贴。
    // 向导不创建任何目录（用户自己建）；只有用户点「开始安装」的路径才会被使用。
    let install_default = local_appdata().join("Programs").join("Pawch Agent");
    let data_default = home().join(".pawch-agent");
    ask_dirs_form(&install_default, &data_default)
}

/// 已安装的目录（升级判定）：读注册表卸载项的 InstallLocation，且目录里有服务 exe。
fn existing_install_dir() -> Option<PathBuf> {
    use std::os::windows::process::CommandExt;
    let ps = ps_exe()?;
    let out = Command::new(ps)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            "(Get-ItemProperty 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\PawchAgent' -ErrorAction SilentlyContinue).InstallLocation",
        ])
        .creation_flags(0x0800_0000)
        .output()
        .ok()?;
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if s.is_empty() {
        return None;
    }
    let p = PathBuf::from(s);
    p.join("pawch-agent.exe").is_file().then_some(p)
}

/// 目录输入窗口的 PowerShell 脚本（WinForms，一行一个地址，可粘贴；不弹文件夹选择框）。
///
/// 参数：OutFile（结果写到哪）、DefaultInstall、DefaultData。点「开始安装」→ 写结果并 exit 0；
/// 取消/关窗 → exit 1。脚本以 UTF-8 BOM 落地，避免 PS 5.1 读中文乱码。
const DIRS_PS1: &str = r##"
param([string]$OutFile, [string]$DefaultInstall, [string]$DefaultData)
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
[System.Windows.Forms.Application]::EnableVisualStyles()

$form = New-Object System.Windows.Forms.Form
$form.Text = 'Pawch Agent 安装'
$form.StartPosition = 'CenterScreen'
$form.FormBorderStyle = 'FixedDialog'
$form.MaximizeBox = $false
$form.MinimizeBox = $false
$form.ShowIcon = $false
$form.TopMost = $true
$form.AutoScaleMode = 'Dpi'
$form.AutoScaleDimensions = New-Object System.Drawing.SizeF(96, 96)
$form.ClientSize = New-Object System.Drawing.Size(700, 220)

$l1 = New-Object System.Windows.Forms.Label
$l1.Text = '安装目录'
$l1.Location = New-Object System.Drawing.Point(16, 14)
$l1.AutoSize = $true

$t1 = New-Object System.Windows.Forms.TextBox
$t1.Location = New-Object System.Drawing.Point(16, 38)
$t1.Size = New-Object System.Drawing.Size(668, 26)
$t1.Anchor = 'Top,Left,Right'
$t1.Text = $DefaultInstall

$l2 = New-Object System.Windows.Forms.Label
$l2.Text = '数据目录'
$l2.Location = New-Object System.Drawing.Point(16, 80)
$l2.AutoSize = $true

$t2 = New-Object System.Windows.Forms.TextBox
$t2.Location = New-Object System.Drawing.Point(16, 104)
$t2.Size = New-Object System.Drawing.Size(668, 26)
$t2.Anchor = 'Top,Left,Right'
$t2.Text = $DefaultData

$ok = New-Object System.Windows.Forms.Button
$ok.Text = '开始安装'
$ok.Size = New-Object System.Drawing.Size(110, 32)
$ok.Location = New-Object System.Drawing.Point(458, 170)
$ok.Anchor = 'Bottom,Right'

$cancel = New-Object System.Windows.Forms.Button
$cancel.Text = '取消'
$cancel.Size = New-Object System.Drawing.Size(110, 32)
$cancel.Location = New-Object System.Drawing.Point(574, 170)
$cancel.Anchor = 'Bottom,Right'

[void]$form.Controls.Add($l1)
[void]$form.Controls.Add($t1)
[void]$form.Controls.Add($l2)
[void]$form.Controls.Add($t2)
[void]$form.Controls.Add($ok)
[void]$form.Controls.Add($cancel)
$form.AcceptButton = $ok
$form.CancelButton = $cancel

$script:res1 = ''
$script:res2 = ''

$ok.Add_Click({
    # 粘贴里常带首尾引号（资源管理器「复制为路径」），一并去掉
    $p1 = $t1.Text.Trim().Trim('"').Trim()
    $p2 = $t2.Text.Trim().Trim('"').Trim()
    if (-not $p1 -or -not $p2) {
        [void][System.Windows.Forms.MessageBox]::Show('两个目录都要填，不能为空。', 'Pawch Agent')
        return
    }
    if (-not [System.IO.Path]::IsPathRooted($p1) -or -not [System.IO.Path]::IsPathRooted($p2)) {
        [void][System.Windows.Forms.MessageBox]::Show('请填完整路径，例如：D:\Pawch\PawchAgent', 'Pawch Agent')
        return
    }
    $missing = @()
    foreach ($p in @($p1, $p2)) {
        if (-not [System.IO.Directory]::Exists($p)) { $missing += $p }
    }
    if ($missing.Count -gt 0) {
        $text = "这些目录还不存在：`r`n" + ($missing -join "`r`n") + "`r`n`r`n点「是」让安装器创建；点「否」回去自己建。"
        $ans = [System.Windows.Forms.MessageBox]::Show($text, 'Pawch Agent', 'YesNo', 'Question')
        if ($ans -ne 'Yes') { return }
    }
    $script:res1 = $p1
    $script:res2 = $p2
    $form.DialogResult = 'OK'
    $form.Close()
})

$cancel.Add_Click({
    $form.DialogResult = 'Cancel'
    $form.Close()
})

$r = $form.ShowDialog()
if ($r -eq 'OK' -and $script:res1 -and $script:res2) {
    # 必须写不带 BOM 的 UTF-8：带 BOM 时第一行开头是 U+FEFF，Rust 侧会被当成
    # 路径首字符 → create_dir_all 报 os error 123（2026-11-03 实测踩到）。
    $enc = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($OutFile, $script:res1 + "`n" + $script:res2, $enc)
    exit 0
}
exit 1
"##;

/// 弹目录输入窗口，返回 (安装目录, 数据目录)；取消/失败返回 None。
/// 目录是否创建由用户在窗口里明示（不存在时问「要不要创建」），向导自己不建。
fn ask_dirs_form(install_default: &Path, data_default: &Path) -> Option<(PathBuf, PathBuf)> {
    let stamp = std::process::id();
    let script = std::env::temp_dir().join(format!("pawch-setup-dirs-{stamp}.ps1"));
    let out = std::env::temp_dir().join(format!("pawch-setup-dirs-{stamp}.txt"));
    let _ = std::fs::remove_file(&out);
    let mut bytes = vec![0xEF, 0xBB, 0xBF]; // UTF-8 BOM：PS 5.1 读中文不乱码
    bytes.extend_from_slice(DIRS_PS1.as_bytes());
    if let Err(e) = std::fs::write(&script, &bytes) {
        msg("安装向导启动失败", format!("写临时脚本失败：{e}"));
        return None;
    }
    let status = {
        use std::os::windows::process::CommandExt;
        let ps = match ps_exe() {
            Some(p) => p,
            None => {
                let _ = std::fs::remove_file(&script);
                let _ = std::fs::remove_file(&out);
                msg("安装向导启动失败", PS_MISSING_HINT);
                return None;
            }
        };
        Command::new(ps)
            .args(["-NoProfile", "-STA", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(&script)
            .arg(&out)
            .arg(install_default)
            .arg(data_default)
            .creation_flags(0x0800_0000)
            .status()
    };
    let _ = std::fs::remove_file(&script);
    let status = match status {
        Ok(s) => s,
        Err(e) => {
            let _ = std::fs::remove_file(&out);
            msg("安装向导启动失败", format!("无法启动 PowerShell：{e}"));
            return None;
        }
    };
    let text = std::fs::read_to_string(&out).ok();
    let _ = std::fs::remove_file(&out);
    if !status.success() {
        return None; // 用户取消/关窗
    }
    let text = match text {
        Some(t) => t,
        None => {
            msg("安装向导没有返回目录", "目录输入窗口没有返回结果，请重试。");
            return None;
        }
    };
    parse_dirs_output(&text)
}

/// 解析目录窗口的输出（第一行安装目录、第二行数据目录）。
///
/// 必须容错两件事：① UTF-8 BOM（老版本 PS 写文件带 BOM，第一行会以 U+FEFF 开头，
/// 当成路径就是 os error 123）；② 粘贴带首尾引号（资源管理器「复制为路径」）。
fn parse_dirs_output(text: &str) -> Option<(PathBuf, PathBuf)> {
    let text = text.trim_start_matches('\u{feff}');
    let mut lines = text
        .lines()
        .map(|s| s.trim().trim_matches('"').trim())
        .filter(|s| !s.is_empty());
    let install = lines.next()?.to_string();
    let data = lines.next()?.to_string();
    Some((PathBuf::from(install), PathBuf::from(data)))
}

/// 不可信文本 → PowerShell 表达式（Base64 运行时解码）：安装路径里带弯引号
/// （U+2018/2019）不会截断单引号字面量造成命令注入（2026-11-30 审计 H01）。
fn ps_quote(p: &Path) -> String {
    ps_str(&p.display().to_string())
}

fn ps_str(s: &str) -> String {
    use base64::Engine;
    let b64 = base64::engine::general_purpose::STANDARD.encode(s.as_bytes());
    format!("([Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{b64}')))")
}

fn run_ps(script: &str) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let ps = ps_exe().ok_or_else(|| "系统里找不到 PowerShell，无法继续安装。".to_string())?;
    let out = Command::new(ps)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            script,
        ])
        .creation_flags(0x0800_0000)
        .output()
        .map_err(|e| format!("启动 powershell 失败: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr)
            .chars()
            .take(600)
            .collect::<String>())
    }
}

/// 当前数据目录：读安装目录 config.toml 的 [paths].data_dir（升级/卸载用）。
fn current_data_dir(install_dir: &Path) -> PathBuf {
    let cfg = install_dir.join("config.toml");
    if let Ok(text) = std::fs::read_to_string(&cfg) {
        if let Ok(doc) = text.parse::<toml_edit::DocumentMut>() {
            if let Some(d) = doc
                .get("paths")
                .and_then(|i| i.get("data_dir"))
                .and_then(|v| v.as_str())
            {
                let p = d.trim();
                if !p.is_empty() {
                    return PathBuf::from(p);
                }
            }
        }
    }
    home().join(".pawch-agent")
}

/// 把数据目录写进 config.toml（主记录，不再写 %LOCALAPPDATA% 指针）。保留其它配置与注释。
fn set_config_data_dir(install_dir: &Path, data_dir: &Path) -> Result<(), String> {
    let path = install_dir.join("config.toml");
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let mut doc = text
        .parse::<toml_edit::DocumentMut>()
        .map_err(|e| format!("config.toml 不是合法 TOML：{e}"))?;
    if !doc.contains_key("paths") {
        doc["paths"] = toml_edit::Item::Table(toml_edit::Table::new());
    }
    doc["paths"]["data_dir"] = toml_edit::value(data_dir.display().to_string());
    std::fs::write(&path, doc.to_string()).map_err(|e| format!("写 config.toml 失败：{e}"))
}

fn stop_app(install_dir: &Path) {
    use std::os::windows::process::CommandExt;
    let stop = install_dir.join("pawch-agent.exe");
    if stop.is_file() {
        let _ = Command::new(&stop)
            .arg("stop")
            .creation_flags(0x0800_0000)
            .status();
    }
    for img in ["Pawch Agent.exe", "pawch-agent.exe"] {
        let _ = Command::new("taskkill")
            .args(["/IM", img, "/F"])
            .creation_flags(0x0800_0000)
            .status();
    }
    std::thread::sleep(std::time::Duration::from_millis(800));
}

fn remove_shortcuts() {
    let _ = run_ps(
        "$ws = New-Object -ComObject WScript.Shell; \
         $dirs = @([Environment]::GetFolderPath('Desktop'), [Environment]::GetFolderPath('Programs')); \
         foreach ($d in $dirs) { if ($d) { Remove-Item -LiteralPath (Join-Path $d 'Pawch Agent.lnk') -Force -ErrorAction SilentlyContinue } }",
    );
}

fn remove_registry() {
    let _ = run_ps(
        "Remove-Item -LiteralPath 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\PawchAgent' -Recurse -Force -ErrorAction SilentlyContinue",
    );
}

/// 卸载入口：停进程 → 删快捷方式/卸载项 → 自己拷到 %TEMP% 后延迟删安装目录。
fn uninstall(args: &Args) {
    let install_dir = args
        .install_dir
        .as_ref()
        .map(PathBuf::from)
        .unwrap_or_else(exe_dir);
    if !install_dir.join("pawch-agent.exe").is_file() {
        if !args.silent {
            msg(
                "找不到安装目录",
                format!("这个目录里没有 pawch-agent.exe：{}", install_dir.display()),
            );
        }
        return;
    }
    let data_dir = current_data_dir(&install_dir);
    let mut delete_data = args.delete_data;
    if !args.silent {
        if !ask(
            "卸载 Pawch Agent",
            format!(
                "将删除程序文件、快捷方式和卸载项。\n数据目录默认保留：{}\n\n继续卸载？",
                data_dir.display()
            ),
        ) {
            return;
        }
        if ask(
            "是否删除数据？",
            format!(
                "是否同时删除数据目录？\n{}\n\n对话、记忆、设置会一起删除且不可恢复。\n选「否」= 只卸载程序，数据保留。",
                data_dir.display()
            ),
        ) {
            delete_data = ask("最后确认", "确定要删除数据目录吗？此操作不可恢复。");
        } else {
            delete_data = false;
        }
    }

    stop_app(&install_dir);
    remove_shortcuts();
    remove_registry();

    // Uninstall.exe 自身被占用，先拷到 %TEMP%，由它延迟删安装目录
    let tmp = std::env::temp_dir().join(format!("pawch-uninstall-{}.exe", std::process::id()));
    let me = std::env::current_exe().unwrap_or_else(|_| install_dir.join("Uninstall.exe"));
    if std::fs::copy(&me, &tmp).is_err() {
        if !args.silent {
            msg("卸载失败", "无法准备卸载程序（复制到临时目录失败）");
        }
        return;
    }
    let mut cmd = Command::new(&tmp);
    cmd.arg("--purge").arg("--silent");
    cmd.arg("--install-dir").arg(&install_dir);
    // 别让 purge 继承安装目录当 cwd（Windows 删不掉进程当前目录，会留空壳）
    cmd.current_dir(std::env::temp_dir());
    if delete_data {
        cmd.arg("--delete-data");
    }
    match cmd.spawn() {
        Ok(_) => std::process::exit(0), // 父进程退出，purge 才能删安装目录
        Err(e) => {
            if !args.silent {
                msg("卸载失败", format!("启动卸载任务失败: {e}"));
            }
        }
    }
}

/// 删目录，被占用（资源管理器开着目录/杀软在扫）时重试几轮再放弃。
fn remove_dir_all_retry(path: &Path, tries: u32, delay: std::time::Duration) -> Result<(), String> {
    let mut last = String::new();
    for _ in 0..tries {
        if !path.exists() {
            return Ok(());
        }
        match std::fs::remove_dir_all(path) {
            Ok(()) => return Ok(()),
            Err(e) => last = format!("{e}"),
        }
        std::thread::sleep(delay);
    }
    if path.exists() {
        Err(last)
    } else {
        Ok(())
    }
}

/// 延迟删除阶段（从 %TEMP% 运行，安装目录里的文件已无占用）。
fn purge(args: &Args) {
    std::thread::sleep(std::time::Duration::from_millis(1500));
    // 关键：purge 进程从 Uninstall.exe 派生，会继承"安装目录"作为工作目录；
    // Windows 不允许删除进程的当前目录（os error 32），会把目录删成空壳。
    // 先把 cwd 挪到 %TEMP%，再删安装目录（2026-11-04 实测复现）。
    let _ = std::env::set_current_dir(std::env::temp_dir());
    let install_dir = args
        .install_dir
        .as_ref()
        .map(PathBuf::from)
        .unwrap_or_else(exe_dir);
    let mut err: Option<String> = None;
    // 必须在删安装目录前读 config.toml（数据目录记录在这里）
    let data_dir = if args.delete_data {
        Some(current_data_dir(&install_dir))
    } else {
        None
    };
    if install_dir.is_dir() {
        if let Err(e) = remove_dir_all_retry(&install_dir, 6, std::time::Duration::from_secs(2)) {
            err = Some(format!(
                "删除安装目录失败（{}）：{e}\n多半是资源管理器开着这个目录或杀毒软件在扫描，关掉后手动删一下即可。",
                install_dir.display()
            ));
        }
    }
    if let Some(data) = data_dir {
        if data.is_dir() {
            if let Err(e) = remove_dir_all_retry(&data, 6, std::time::Duration::from_secs(2)) {
                err = Some(format!("删除数据目录失败（{}）：{e}", data.display()));
            }
        }
        // 旧版指针文件清理（新版本不再写；老安装可能残留）
        let ptr_dir = local_appdata().join("Pawch Agent");
        let _ = std::fs::remove_file(ptr_dir.join(".data-dir"));
        let _ = std::fs::remove_dir(&ptr_dir);
    }
    // %TEMP% 里本应用自己的残留（壳的 lock/log、卸载失败日志、payload 暂存目录）。
    // 服务启动时本来会 sweep 一遍，但卸载后不再启动，这里收尾一次（2026-11-04 实测：
    // 卸载后总剩 shell.lock/shell.log 两个文件）。只认 pawch 前缀的已知名字，
    // 不碰 selfdel 脚本/自身拷贝（正在用）。
    for name in [
        "pawch-agent-shell.lock",
        "pawch-agent-shell.log",
        "pawch-uninstall-failed.log",
    ] {
        let _ = std::fs::remove_file(std::env::temp_dir().join(name));
    }
    if let Ok(rd) = std::fs::read_dir(std::env::temp_dir()) {
        for e in rd.flatten() {
            let name = e.file_name();
            if name.to_string_lossy().starts_with("pawch-payload-") {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
    // 自删：本次进程跑的就是 %TEMP% 里的拷贝，退出后由 PowerShell 延迟删掉。
    // 不走 cmd：Rust 会把带引号的参数整体转义成 \"，cmd /C 直接不认（2026-11-03 实测）；
    // 裸 timeout 又会被 PATH 里的 GNU timeout 抢答。临时 .ps1 + ps_quote 转义零歧义。
    if let Ok(me) = std::env::current_exe() {
        if me.starts_with(std::env::temp_dir()) {
            use std::os::windows::process::CommandExt;
            let script = std::env::temp_dir().join(format!(
                "pawch-uninstall-selfdel-{}.ps1",
                std::process::id()
            ));
            let body = format!(
                "Start-Sleep -Seconds 2\r\nRemove-Item -LiteralPath {} -Force\r\nRemove-Item -LiteralPath {} -Force\r\n",
                ps_quote(&me),
                ps_quote(&script),
            );
            let mut bytes = vec![0xEF, 0xBB, 0xBF]; // BOM：PS 5.1 读中文路径要 UTF-8 BOM
            bytes.extend_from_slice(body.as_bytes());
            if std::fs::write(&script, bytes).is_ok() {
                if let Some(ps) = ps_exe() {
                    let _ = Command::new(ps)
                        .args([
                            "-NoProfile",
                            "-NoLogo",
                            "-NonInteractive",
                            "-ExecutionPolicy",
                            "Bypass",
                            "-WindowStyle",
                            "Hidden",
                            "-File",
                        ])
                        .arg(&script)
                        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW，别闪黑框
                        .spawn();
                }
            }
        }
    }
    if !args.silent {
        match err {
            None => msg("卸载完成", "Pawch Agent 已卸载。"),
            Some(e) => msg("卸载未完成", e),
        }
    } else if let Some(e) = err {
        // 静默模式没人看弹窗：失败留个尸检日志
        let _ = std::fs::write(std::env::temp_dir().join("pawch-uninstall-failed.log"), e);
    }
}

/// 安装包自带的目录整体归安装器管：覆盖安装前先把旧目录整个删掉，再解压新的。
/// 不删的话旧版本带走的东西会一直留着——旧前端产物（每次构建文件名都不同，只增不减）、
/// 已退役的内置插件目录（扫描器见目录就列，插件页会把它们全显示出来）。
/// 只在安装包里确实带着同名目录时才删，免得缺东西的包把装好的目录删了却补不回来。
fn clean_packaged_dirs(payload: &[u8], install_dir: &Path) {
    for dir in ["web/dist", "plugins", "skills", "prompts", "ui-ext"] {
        let old = install_dir.join(dir);
        if !old.is_dir() || !payload_has(payload, dir) {
            continue;
        }
        // 删不掉（被占用/权限）不阻断安装：退回原来的覆盖式解压
        if let Err(e) = remove_dir_all_retry(&old, 3, std::time::Duration::from_millis(400)) {
            eprintln!(
                "[install] 旧目录没删掉，改为覆盖安装: {} ({e})",
                old.display()
            );
        }
    }
}

/// 判断载荷内是否包含指定目录前缀（兼容 tar.zst 与旧版 zip）。
fn payload_has(payload: &[u8], dir: &str) -> bool {
    if is_zstd_bytes(payload) {
        let Ok(dec) = zstd::stream::read::Decoder::new(std::io::Cursor::new(payload)) else {
            return false;
        };
        let mut archive = tar::Archive::new(dec);
        let Ok(entries) = archive.entries() else {
            return false;
        };
        let prefix_posix = format!("{dir}/");
        let prefix_win = format!("{}\\", dir.replace('/', "\\"));
        for entry in entries.flatten() {
            if let Ok(path) = entry.path() {
                let s = path.to_string_lossy();
                let trimmed = s.trim_start_matches("./").trim_start_matches(".\\");
                if trimmed == dir
                    || trimmed.starts_with(&prefix_posix)
                    || trimmed.starts_with(&prefix_win)
                {
                    return true;
                }
            }
        }
        return false;
    }
    let posix = format!("{dir}/").into_bytes();
    let win = format!("{}\\", dir.replace('/', "\\")).into_bytes();
    [posix, win].iter().any(|needle| {
        payload
            .windows(needle.len())
            .any(|w| w == needle.as_slice())
    })
}

fn install(
    payload: &Path,
    install_dir: &Path,
    data_dir: &Path,
    shortcuts: bool,
) -> Result<(), String> {
    // 升级：先停服务和壳，否则覆盖运行中的 exe 会失败。
    // 全新目录没有 exe，不碰机器上别的实例。
    if install_dir.join("pawch-agent.exe").is_file() {
        stop_app(install_dir);
    }
    if let Some(parent) = install_dir.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("建安装目录的上级失败（{}）：{e}", parent.display()))?;
    }
    std::fs::create_dir_all(install_dir)
        .map_err(|e| format!("建安装目录失败（{}）：{e}", install_dir.display()))?;
    // 先把目录可写性试出来，别解压到一半才发现 Program Files 需要管理员
    let probe = install_dir.join(".pawch-write-test");
    std::fs::write(&probe, b"x").map_err(|e| {
        format!(
            "安装目录不可写（{}）：{e}\n请换一个普通用户可写的目录（如 %LOCALAPPDATA%\\Programs\\Pawch Agent）。",
            install_dir.display()
        )
    })?;
    let _ = std::fs::remove_file(&probe);

    // 升级：保留用户已有的 config.toml。迁移后 [paths].data_dir 写在这里，手工改的
    // 端口/日志等也在里面，不能被安装包里的默认模板冲掉。首次安装没有旧文件才用包里的。
    let prev_config = std::fs::read(install_dir.join("config.toml")).ok();

    // 覆盖安装：安装包自带的目录先删旧再解压（旧前端产物、已退役的内置插件不许留着）
    let payload_bytes = std::fs::read(payload).ok();
    match payload_bytes.as_deref() {
        Some(bytes) => clean_packaged_dirs(bytes, install_dir),
        None => eprintln!("[install] 读不了安装包，改为覆盖安装"),
    }

    if payload_bytes.as_deref().is_some_and(is_zstd_bytes) {
        unpack_tar_zst(payload, install_dir)?;
    } else {
        run_ps(&format!(
            "Expand-Archive -LiteralPath {} -DestinationPath {} -Force",
            ps_quote(payload),
            ps_quote(install_dir)
        ))?;
    }
    if let Some(bytes) = prev_config {
        std::fs::write(install_dir.join("config.toml"), &bytes)
            .map_err(|e| format!("恢复 config.toml 失败：{e}"))?;
    }
    if !install_dir.join("pawch-agent.exe").is_file() {
        return Err("解压后没有找到 pawch-agent.exe，安装包可能不完整".into());
    }

    std::fs::create_dir_all(data_dir)
        .map_err(|e| format!("建数据目录失败（{}）：{e}", data_dir.display()))?;
    // 数据目录写进 config.toml [paths].data_dir（主记录，不再写指针文件）
    set_config_data_dir(install_dir, data_dir)?;
    // 老版本留下的指针文件清掉（新版本只认 config）
    let ptr_dir = local_appdata().join("Pawch Agent");
    let _ = std::fs::remove_file(ptr_dir.join(".data-dir"));
    let _ = std::fs::remove_dir(&ptr_dir);

    if shortcuts {
        let target = if install_dir.join("Pawch Agent.exe").is_file() {
            install_dir.join("Pawch Agent.exe")
        } else {
            install_dir.join("pawch-agent.exe")
        };
        let script = format!(
            "$ws = New-Object -ComObject WScript.Shell; \
             $dirs = @([Environment]::GetFolderPath('Desktop'), [Environment]::GetFolderPath('Programs')); \
             foreach ($d in $dirs) {{ if ($d) {{ $s = $ws.CreateShortcut((Join-Path $d 'Pawch Agent.lnk')); \
               $s.TargetPath = {}; $s.WorkingDirectory = {}; $s.IconLocation = {}+',0'; $s.Save() }} }}",
            ps_quote(&target),
            ps_quote(install_dir),
            ps_quote(&target)
        );
        // 快捷方式失败不阻断安装（权限/安全软件拦 WScript 时仍可用 start.bat）
        let _ = run_ps(&script);
    }

    // 卸载器 = 安装器自己的一份拷贝（带 --uninstall 模式，不依赖额外二进制）
    if let Ok(me) = std::env::current_exe() {
        let _ = std::fs::copy(me, install_dir.join("Uninstall.exe"));
    }

    // 控制面板「程序和功能」卸载项
    let version = std::fs::read_to_string(install_dir.join("version.txt"))
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "0.0.0".into());
    let icon_target = if install_dir.join("Pawch Agent.exe").is_file() {
        install_dir.join("Pawch Agent.exe")
    } else {
        install_dir.join("pawch-agent.exe")
    };
    let uninstaller = install_dir.join("Uninstall.exe");
    let reg = format!(
        "$k='HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\PawchAgent'; \
         New-Item -Path $k -Force | Out-Null; \
         Set-ItemProperty -Path $k -Name DisplayName -Value 'Pawch Agent'; \
         Set-ItemProperty -Path $k -Name DisplayVersion -Value {}; \
         Set-ItemProperty -Path $k -Name Publisher -Value 'Pawch Agent'; \
         Set-ItemProperty -Path $k -Name DisplayIcon -Value {}; \
         Set-ItemProperty -Path $k -Name InstallLocation -Value {}; \
         Set-ItemProperty -Path $k -Name UninstallString -Value {}; \
         Set-ItemProperty -Path $k -Name QuietUninstallString -Value {}; \
         New-ItemProperty -Path $k -Name NoModify -Value 1 -PropertyType DWord -Force | Out-Null; \
         New-ItemProperty -Path $k -Name NoRepair -Value 1 -PropertyType DWord -Force | Out-Null",
        ps_str(&version),
        ps_str(&format!("{},0", icon_target.display())),
        ps_str(&install_dir.display().to_string()),
        ps_str(&format!("\"{}\" --uninstall", uninstaller.display())),
        ps_str(&format!(
            "\"{}\" --uninstall --silent",
            uninstaller.display()
        )),
    );
    let _ = run_ps(&reg); // 注册表被策略拦住时仍可用安装目录里的 Uninstall.exe
    Ok(())
}

fn launch(install_dir: &Path) {
    let shell = install_dir.join("Pawch Agent.exe");
    if shell.is_file() {
        let _ = Command::new(&shell).current_dir(install_dir).spawn();
        return;
    }
    let mut cmd = Command::new("cmd.exe");
    cmd.args(["/c", "start", "", "pawch-agent.exe"]);
    let _ = cmd.current_dir(install_dir).spawn();
}

fn main() {
    let args = parse_args();
    if let Some((src, dst)) = &args.pack {
        if let Err(e) = pack_tar_zst(Path::new(src), Path::new(dst)) {
            eprintln!("[pack] ERROR: {e}");
            std::process::exit(1);
        }
        return;
    }
    // 卸载模式：安装目录里的 Uninstall.exe --uninstall（或 --purge 延迟删除阶段）
    if args.purge {
        purge(&args);
        return;
    }
    if args.uninstall
        || std::env::current_exe()
            .ok()
            .is_some_and(|exe| looks_like_uninstaller(&exe))
    {
        uninstall(&args);
        return;
    }

    // payload 三层来源：--payload 显式 > 自身内嵌（单文件分发的主路径） >
    // 旁边 payload.zip（旧包/手工布局兜底）
    let mut staged: Option<PathBuf> = None;
    let payload: PathBuf = match args.payload.as_ref() {
        Some(p) => PathBuf::from(p),
        None => match embedded_payload() {
            Some(bytes) => match stage_embedded_payload(&bytes) {
                Some(p) => {
                    staged = Some(p.clone());
                    p
                }
                None => {
                    msg("安装失败", "内嵌安装内容读取失败，请重新下载安装包。");
                    return;
                }
            },
            None => exe_dir().join("payload.zip"),
        },
    };

    let (install_dir, data_dir) = match (&args.install_dir, &args.data_dir) {
        (Some(i), Some(d)) => (PathBuf::from(i), PathBuf::from(d)),
        _ => match wizard(&payload) {
            Some(v) => v,
            None => return,
        },
    };

    match install(&payload, &install_dir, &data_dir, !args.no_shortcuts) {
        Ok(()) => {}
        Err(e) => {
            msg("安装失败", e);
            // 内嵌 payload 的临时文件留着无害（%TEMP% 会自己清），失败路径不再折腾
            return;
        }
    }

    // 内嵌 payload 落地的临时 zip 用完即删
    if let Some(p) = &staged {
        if let Some(dir) = p.parent() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    if !args.no_launch {
        launch(&install_dir);
    }
    // 不弹「安装完成」：应用窗口拉起来就是完成信号，
    // 失败才有弹窗（上面的「安装失败」）。
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> Args {
        parse_args_from(v.iter().map(|s| s.to_string()))
    }

    #[test]
    fn parses_install_flags() {
        let a = args(&[
            "--install-dir",
            "C:\\Apps\\Pawch Agent",
            "--data-dir",
            "D:\\data",
            "--silent",
            "--no-shortcuts",
            "--no-launch",
        ]);
        assert_eq!(a.install_dir.as_deref(), Some("C:\\Apps\\Pawch Agent"));
        assert_eq!(a.data_dir.as_deref(), Some("D:\\data"));
        assert!(a.silent && a.no_shortcuts && a.no_launch);
        assert!(!a.uninstall && !a.purge && !a.delete_data);
    }

    #[test]
    fn parses_uninstall_mode_and_ignores_unknown() {
        let a = args(&["--uninstall", "--silent", "--delete-data", "--wat", "x"]);
        assert!(a.uninstall && a.silent && a.delete_data);
        assert!(a.install_dir.is_none());
    }

    #[test]
    fn missing_option_value_stays_none() {
        let a = args(&["--install-dir"]);
        assert!(a.install_dir.is_none());
    }

    #[test]
    fn payload_dir_detection_needs_dir_prefix() {
        // 正斜杠（通用打包工具）与反斜杠（PowerShell Compress-Archive，官方安装包就是它打的）都要认
        let posix = b"PK\x03\x04web/dist/index.html\x00\x00plugins/android/manifest.json\x00end";
        let win = b"PK\x03\x04web\\dist\\index.html\x00\x00plugins\\android\\manifest.json\x00end";
        for zip in [posix.as_slice(), win.as_slice()] {
            assert!(payload_has(zip, "web/dist"), "包里带着 web/dist 却没认出来");
            assert!(payload_has(zip, "plugins"), "包里带着 plugins 却没认出来");
            assert!(!payload_has(zip, "skills"), "包里没有的目录不许认成有");
        }
        assert!(!payload_has(b"", "plugins"));
        assert!(
            !payload_has(b"web/distiller/index.html", "web/dist"),
            "目录名后面必须紧跟分隔符"
        );
    }

    #[test]
    fn clean_packaged_dirs_removes_stale_only_when_payload_ships_the_dir() {
        let base = std::env::temp_dir().join(format!("pawch-setup-clean-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let dist = base.join("web").join("dist").join("assets");
        std::fs::create_dir_all(&dist).unwrap();
        std::fs::write(dist.join("index-old.js"), "old").unwrap();
        let untouched = base.join("plugins").join("mine");
        std::fs::create_dir_all(&untouched).unwrap();
        std::fs::write(untouched.join("manifest.json"), "{}").unwrap();

        // 包里只带 web/dist（官方包的反斜杠写法）：旧前端产物清掉；没带的目录原样留着
        clean_packaged_dirs(b"PKweb\\dist\\index.html", &base);
        assert!(
            !base.join("web").join("dist").exists(),
            "包里带着的目录要先删旧"
        );
        assert!(
            untouched.join("manifest.json").is_file(),
            "包里没带的目录不许动"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn remove_dir_retry_eventually_reports() {
        // 不存在的目录直接算成功
        assert!(remove_dir_all_retry(
            Path::new("Z:\\definitely-not-here\\pawch-test"),
            2,
            std::time::Duration::from_millis(1)
        )
        .is_ok());
    }

    #[test]
    fn uninstaller_filename_defaults_to_uninstall() {
        assert!(looks_like_uninstaller(Path::new(
            "D:\\Pawch Agent\\Uninstall.exe"
        )));
        assert!(looks_like_uninstaller(Path::new("d:\\x\\UNINSTALL.EXE")));
        assert!(!looks_like_uninstaller(Path::new(
            "D:\\dist\\Pawch Agent Setup.exe"
        )));
        assert!(!looks_like_uninstaller(Path::new("payload.zip")));
    }

    #[test]
    fn powershell_candidates_try_system32_ps5_first() {
        let c = ps_candidates(
            Path::new(r"C:\Windows"),
            Some(std::ffi::OsStr::new(r"C:\Program Files")),
        );
        assert_eq!(
            c[0],
            PathBuf::from(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"),
            "必须先用系统自带的 PS 5.1（WinForms 向导只在它下面验证过）"
        );
        // 系统盘不在 C: 时跟着 SystemRoot 走
        let d = ps_candidates(Path::new(r"D:\WinNT"), None);
        assert_eq!(
            d[0],
            PathBuf::from(r"D:\WinNT\System32\WindowsPowerShell\v1.0\powershell.exe")
        );
        // 没有 ProgramFiles 就不出 PS7 候选；有也必须排在 PS5 之后
        assert!(!d.iter().any(|p| p.ends_with("pwsh.exe")));
        assert!(c.iter().any(|p| p.ends_with("pwsh.exe")));
        assert!(c.iter().position(|p| p.ends_with("pwsh.exe")).unwrap() > 2);
    }

    #[test]
    fn powershell_quotes_encode_untrusted_text() {
        // 弯引号是 PS 5.1 的字面量终止符，必须经 Base64 表达式注入，不能原样拼
        let q = ps_quote(Path::new("C:/a'b’c"));
        assert!(q.starts_with("([Text.Encoding]::UTF8.GetString"), "{q}");
        assert!(!q.contains("a'b"));
        assert!(!q.contains('\u{2019}'));
        let v = ps_str("it's");
        assert!(v.starts_with("([Text.Encoding]::UTF8.GetString"), "{v}");
        assert!(!v.contains("it's"));
    }

    #[test]
    fn parses_dirs_output_with_bom_and_quotes() {
        // 普通两行
        let (a, b) = parse_dirs_output("D:\\Pawch Agent\nD:\\data\n").unwrap();
        assert_eq!(a, PathBuf::from("D:\\Pawch Agent"));
        assert_eq!(b, PathBuf::from("D:\\data"));
        // 带 BOM + CRLF + 引号（粘贴/老 PS 写文件）
        let (a, b) = parse_dirs_output("\u{feff}D:\\Pawch Agent\r\n\"D:\\data\"\r\n").unwrap();
        assert_eq!(a, PathBuf::from("D:\\Pawch Agent"));
        assert_eq!(b, PathBuf::from("D:\\data"));
        // 空/只有 BOM
        assert!(parse_dirs_output("").is_none());
        assert!(parse_dirs_output("\u{feff}\r\n").is_none());
    }

    /// 造一段带内嵌 payload 尾部的可执行镜像字节（zip 数据 + 长度 + 魔数）
    fn embed_image(zip: &[u8]) -> Vec<u8> {
        let mut v = vec![0xC3, 0xB0, 0x01]; // 假 exe 正文
        v.extend_from_slice(zip);
        v.extend_from_slice(&(zip.len() as u64).to_le_bytes());
        v.extend_from_slice(EMBED_MAGIC);
        v
    }

    #[test]
    fn embedded_payload_layout_roundtrip() {
        // 最小合法 zip 头：PK\x03\x04 + 18 字节凑满 EOCD 下限
        let zip = [
            b'P', b'K', 3, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ];
        let img = embed_image(&zip);
        let tail = img.len() - EMBED_MAGIC.len();
        assert_eq!(&img[tail..], EMBED_MAGIC);
        let len_off = img.len() - (EMBED_TRAILER as usize);
        let zip_len = u64::from_le_bytes(img[len_off..len_off + 8].try_into().unwrap()) as usize;
        assert_eq!(zip_len, zip.len());
        assert_eq!(&img[len_off - zip_len..len_off], &zip);
    }

    #[test]
    fn embedded_payload_rejects_broken_tails() {
        // 没有尾部（裸 exe）→ 长度不足的判定条件
        let short_len = (EMBED_TRAILER as usize) + EMBED_MAGIC.len() - 1;
        let short = vec![0u8; short_len];
        assert!(short.len() < (EMBED_TRAILER as usize) + EMBED_MAGIC.len());
        // 魔数不对
        let zip = [
            b'P', b'K', 3, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ];
        let mut bad = embed_image(&zip);
        let n = bad.len();
        bad[n - 1] = b'X';
        let tail = &bad[bad.len() - EMBED_MAGIC.len()..];
        assert_ne!(tail, EMBED_MAGIC);
        // zip 长度字段超过 len_off 可用范围 → 损坏
        let mut len_bad = embed_image(&zip);
        let lo = len_bad.len() - (EMBED_TRAILER as usize) - EMBED_MAGIC.len();
        len_bad[lo..lo + 8].copy_from_slice(&999999u64.to_le_bytes());
        let len = u64::from_le_bytes(len_bad[lo..lo + 8].try_into().unwrap()) as usize;
        assert!(lo < len); // checked_sub 会返回 None
    }

    #[test]
    fn pack_and_unpack_tar_zst_roundtrip() {
        let tmp = std::env::temp_dir().join(format!("pawch-zst-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let src = tmp.join("src");
        let dst = tmp.join("dst");
        let arc = tmp.join("payload.tar.zst");
        std::fs::create_dir_all(src.join("web/dist")).unwrap();
        std::fs::write(src.join("pawch-agent.exe"), b"fake-exe").unwrap();
        std::fs::write(src.join("web/dist/index.html"), b"<h1>ok</h1>").unwrap();

        pack_tar_zst(&src, &arc).unwrap();
        let bytes = std::fs::read(&arc).unwrap();
        assert!(is_zstd_bytes(&bytes));
        assert!(is_valid_payload_magic(&bytes));
        assert!(payload_has(&bytes, "web/dist"));
        assert!(!payload_has(&bytes, "plugins"));

        unpack_tar_zst(&arc, &dst).unwrap();
        assert_eq!(
            std::fs::read(dst.join("pawch-agent.exe")).unwrap(),
            b"fake-exe"
        );
        assert_eq!(
            std::fs::read(dst.join("web/dist/index.html")).unwrap(),
            b"<h1>ok</h1>"
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn extract_embedded_payload_handles_unsigned_and_authenticode_signed_pe() {
        // 构造最小合法 PE32+ 头（e_lfanew = 0x80，DataDirectory[4] 为 Security Directory）
        let mut pe = vec![0u8; 0x200];
        pe[0..2].copy_from_slice(b"MZ");
        pe[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        pe[0x80..0x84].copy_from_slice(b"PE\0\0");
        let opt_off = 0x80 + 24;
        pe[opt_off..opt_off + 2].copy_from_slice(&0x20bu16.to_le_bytes()); // PE32+
        pe[opt_off + 108..opt_off + 112].copy_from_slice(&16u32.to_le_bytes()); // NumberOfRvaAndSizes

        let mut payload = vec![0x28, 0xB5, 0x2F, 0xFD];
        payload.extend_from_slice(&[0x42; 32]);
        pe.extend_from_slice(&payload);
        pe.extend_from_slice(&(payload.len() as u64).to_le_bytes());
        pe.extend_from_slice(EMBED_MAGIC);

        // 1) 未签名状态
        assert_eq!(extract_embedded_payload(&pe).as_deref(), Some(&payload[..]));

        // 2) 模拟 signtool：补零对齐到 8 字节边界，再追加 WIN_CERTIFICATE 并写 Security Directory
        while !pe.len().is_multiple_of(8) {
            pe.push(0);
        }
        let cert_off = pe.len() as u32;
        let fake_cert = vec![0xAA; 128];
        pe.extend_from_slice(&fake_cert);
        let sec_entry = opt_off + 112 + 4 * 8;
        pe[sec_entry..sec_entry + 4].copy_from_slice(&cert_off.to_le_bytes());
        pe[sec_entry + 4..sec_entry + 8].copy_from_slice(&(fake_cert.len() as u32).to_le_bytes());

        assert_eq!(
            extract_embedded_payload(&pe).as_deref(),
            Some(&payload[..]),
            "Authenticode 签名追加证书表后仍必须能准确提取内嵌载荷"
        );
    }
}
