//! 服务自管理（前置）：双击即用 + 后台常驻 + 开机自启，不再依赖 start/stop.bat。
//!
//! 行为：
//! - 无参数双击：5173 已在跑 → 直接打开浏览器；未跑 → 自己以后台方式再起一个（隐藏窗口，
//!   关终端不影响），然后打开浏览器；已是后台子进程则直接跑服务。
//! - `pawch-agent.exe start`：后台启动服务（已跑则只开浏览器），与双击等价但不阻塞终端。
//! - `pawch-agent.exe stop`：结束其他 pawch-agent.exe 服务进程（不杀自己；改名过渡版连旧名 agent.exe 一起收）。
//! - `pawch-agent.exe status`：打印 5173 监听状态与进程信息。
//! - `pawch-agent.exe run <消息> [选项]`：无头会话一次性唤醒——打本地服务跑完整轮，
//!   把最终回答打印到终端（程序化唤醒的 CLI 入口；选项见 parse_run_args）。
//! - `pawch-agent.exe --install`：写 HKCU Run 开机自启（最小化启动）；`--uninstall` 移除。
//! - `pawch-agent.exe --minimized`：后台子进程入口（隐藏窗口跑服务）。

use std::path::PathBuf;

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_VALUE: &str = "PawchAgent";
/// 改名迁移轮（2026-10-22）之前的自启项名：安装时一并删掉，防两个 exe 抢 5173。
const RUN_VALUE_LEGACY: &str = "AgentLocalBuild";

fn exe_path() -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| PathBuf::from("pawch-agent.exe"))
}

/// 目标端口是否有 TCP 监听（200ms 超时）。
#[cfg_attr(not(test), allow(dead_code))]
pub fn port_open(host: &str, port: u16) -> bool {
    let addr = format!("{host}:{port}");
    std::net::TcpStream::connect_timeout(
        &addr
            .parse()
            .unwrap_or(std::net::SocketAddr::from(([127, 0, 0, 1], port))),
        std::time::Duration::from_millis(200),
    )
    .is_ok()
}

/// 解析当前生效的服务端口：优先 `<data_dir>/server.port`（经 /api/health 确认是 Pawch 服务，
/// 防把同端口 Vite 误判成 Pawch），否则检查配置默认端口 `fallback_port`，最后返回记录值或回退值。
fn resolve_service_port(host: &str, fallback_port: u16) -> (u16, bool) {
    let recorded = crate::server::port::read_port_file(
        &crate::config::data_root(),
        crate::server::port::SERVER_PORT_FILE,
    );
    if let Some(p) = recorded
        && crate::server::port::probe_pawch_health(host, p)
    {
        return (p, true);
    }
    if crate::server::port::probe_pawch_health(host, fallback_port) {
        return (fallback_port, true);
    }
    (recorded.unwrap_or(fallback_port), false)
}

/// 后台拉起服务后等待其就绪（最多等 `timeout`），返回实际监听端口。
fn wait_for_service_ready(host: &str, fallback_port: u16, timeout: std::time::Duration) -> u16 {
    let deadline = std::time::Instant::now() + timeout;
    while std::time::Instant::now() < deadline {
        let (p, alive) = resolve_service_port(host, fallback_port);
        if alive {
            return p;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    resolve_service_port(host, fallback_port).0
}

/// 本 exe 的其他服务进程（除自己外正在跑的服务进程）。
///
/// 改名迁移轮（2026-10-22）过渡版：镜像名两个都枚举——`pawch-agent.exe`（新名）与
/// `agent.exe`（旧名）。用户机器上旧名服务可能还在跑（start.bat 换名前起的），只认
/// 新名的话 `pawch-agent.exe stop` 停不掉它、端口被占新服务起不来。一个版本后删旧名。
fn sibling_pids() -> Vec<u32> {
    #[cfg(windows)]
    use std::os::windows::process::CommandExt;
    #[cfg(not(windows))]
    use crate::unix_cmd::CommandExt;
    // 用 tasklist 兜底枚举（零新依赖；沙箱探针里 tasklist 受限，但自管理跑在用户干净环境）
    let mut out = Vec::new();
    for image in ["pawch-agent.exe", "agent.exe"] {
        let list = std::process::Command::new("tasklist")
            .args(["/FI", &format!("IMAGENAME eq {image}"), "/FO", "CSV", "/NH"])
            .creation_flags(0x0800_0000) // 不闪控制台窗口
            .output();
        let Ok(list) = list else { continue };
        for pid in parse_pids(&String::from_utf8_lossy(&list.stdout), std::process::id()) {
            if !out.contains(&pid) {
                out.push(pid);
            }
        }
    }
    out
}

/// 解析 `tasklist /FO CSV /NH` 输出里的 PID（排除自己）。纯函数（可单测）：
/// 停止/启动判断全靠它，解析错了就会误杀或误判「没在跑」。
fn parse_pids(text: &str, me: u32) -> Vec<u32> {
    let mut out = Vec::new();
    for line in text.lines() {
        // "pawch-agent.exe","1234","Console","1","17,280 K"
        let cols: Vec<&str> = line.split("\",\"").collect();
        if cols.len() >= 2
            && let Ok(pid) = cols[1].trim_matches('"').parse::<u32>()
            && pid != me
        {
            out.push(pid);
        }
    }
    out
}

/// 枚举全部服务进程 (pid, exe 路径)（PowerShell CIM 一次查两个镜像名）。
/// 返回 None = 查询失败（PS 不可用/超时），调用方回退镜像名行为。
fn service_processes() -> Option<Vec<(u32, String)>> {
    #[cfg(windows)]
    use std::os::windows::process::CommandExt;
    #[cfg(not(windows))]
    use crate::unix_cmd::CommandExt;
    let ps = r#"Get-CimInstance Win32_Process -Filter "Name='pawch-agent.exe' OR Name='agent.exe'" | ForEach-Object { "$($_.ProcessId)|$($_.ExecutablePath)" }"#;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let out = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", ps])
            .creation_flags(0x0800_0000)
            .output();
        let _ = tx.send(out);
    });
    let out = rx
        .recv_timeout(std::time::Duration::from_secs(6))
        .ok()?
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(parse_process_paths(
        &String::from_utf8_lossy(&out.stdout),
        std::process::id(),
    ))
}

/// 解析 `pid|exe路径` 行。纯函数（可单测）。
fn parse_process_paths(text: &str, me: u32) -> Vec<(u32, String)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Some((pid_s, path)) = line.split_once('|') else {
            continue;
        };
        if let Ok(pid) = pid_s.trim().parse::<u32>()
            && pid != me
        {
            out.push((pid, path.trim().trim_matches('"').to_string()));
        }
    }
    out
}

/// 与自己同目录的服务进程（stop 专用）。
///
/// 2026-11-03 实测修复：原来 `pawch-agent.exe stop` 按镜像名全局杀——开发仓库
/// target/release 里的测试/自测一旦 stop，把用户正式安装（如 D:\Pawch Agent）的
/// 服务连带杀掉（凌晨迁移自测事故的放大器）。现在只杀 exe 路径同目录的进程；
/// CIM 查询失败或路径全空时回退镜像名行为（停不干净比误杀可取）。
fn sibling_pids_same_dir() -> Vec<u32> {
    let own_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()));
    let Some(own_dir) = own_dir else {
        return sibling_pids();
    };
    let procs = match service_processes() {
        Some(p) if p.iter().any(|(_, path)| !path.is_empty()) => p,
        _ => return sibling_pids(),
    };
    let norm = |p: &str| -> String {
        std::path::Path::new(p)
            .parent()
            .map(|d| {
                d.display()
                    .to_string()
                    .trim_end_matches(['\\', '/'])
                    .to_lowercase()
            })
            .unwrap_or_default()
    };
    let want = own_dir
        .display()
        .to_string()
        .trim_end_matches(['\\', '/'])
        .to_lowercase();
    procs
        .into_iter()
        .filter(|(_, path)| {
            let dir = norm(path);
            !dir.is_empty() && dir == want
        })
        .map(|(pid, _)| pid)
        .collect()
}

/// 用系统默认浏览器打开 url（ShellExecute，零新依赖）。
#[cfg(windows)]
fn open_browser(url: &str) {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let op: Vec<u16> = std::ffi::OsStr::new("open")
        .encode_wide()
        .chain([0])
        .collect();
    let file: Vec<u16> = std::ffi::OsStr::new(url).encode_wide().chain([0]).collect();
    unsafe {
        ShellExecuteW(
            0,
            op.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
    }
}

/// 以隐藏窗口方式再起一个自己（后台常驻，关终端不影响）。
fn spawn_detached(extra_args: &[&str]) -> anyhow::Result<()> {
    #[cfg(windows)]
    use std::os::windows::process::CommandExt;
    #[cfg(not(windows))]
    use crate::unix_cmd::CommandExt;
    // Win32 文档规定 CREATE_NO_WINDOW 与 DETACHED_PROCESS 互斥，不能混用；
    // 后台无控制台窗口启动仅设 CREATE_NO_WINDOW。
    const CREATE_NO_WINDOW: u32 = 0x08000000;
    let exe = exe_path();
    let workdir = exe
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));
    // 工作目录固定到 exe 所在目录：config.toml / web/dist / prompts 全是相对路径
    std::process::Command::new(&exe)
        .args(extra_args)
        .current_dir(&workdir)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| anyhow::anyhow!("后台启动失败: {e}"))
}

#[cfg(not(windows))]
fn open_browser(_url: &str) {}

/// HKCU Run 开机自启：登录后最小化启动（后台跑服务，不弹窗口）。
/// 写入新项名的同时删掉改名迁移轮（2026-10-22）之前的旧项——旧项指向旧 exe 路径，
/// 留着的话登录时两个 exe 都起、抢 5173。
#[cfg(windows)]
fn set_autostart(enable: bool) -> anyhow::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::Registry::{
        HKEY_CURRENT_USER, KEY_SET_VALUE, REG_SZ, RegCloseKey, RegCreateKeyExW, RegDeleteValueW,
        RegSetValueExW,
    };
    let key_w: Vec<u16> = std::ffi::OsStr::new(RUN_KEY)
        .encode_wide()
        .chain([0])
        .collect();
    let val_w: Vec<u16> = std::ffi::OsStr::new(RUN_VALUE)
        .encode_wide()
        .chain([0])
        .collect();
    let legacy_w: Vec<u16> = std::ffi::OsStr::new(RUN_VALUE_LEGACY)
        .encode_wide()
        .chain([0])
        .collect();
    unsafe {
        if enable {
            let cmd = format!("\"{}\" --minimized", exe_path().display());
            let cmd_w: Vec<u16> = std::ffi::OsStr::new(&cmd)
                .encode_wide()
                .chain([0])
                .collect();
            let mut hkey = 0;
            let rc = RegCreateKeyExW(
                HKEY_CURRENT_USER,
                key_w.as_ptr(),
                0,
                std::ptr::null(),
                0,
                KEY_SET_VALUE,
                std::ptr::null(),
                &mut hkey,
                std::ptr::null_mut(),
            );
            if rc != 0 {
                anyhow::bail!("写开机自启注册表失败: {rc}");
            }
            let bytes = (cmd_w.len() * 2) as u32;
            let rc = RegSetValueExW(
                hkey,
                val_w.as_ptr(),
                0,
                REG_SZ,
                cmd_w.as_ptr() as *const u8,
                bytes,
            );
            // 旧项名一并删（改名迁移轮过渡）：指向旧 exe，留着登录时双起抢端口
            RegDeleteValueW(hkey, legacy_w.as_ptr());
            RegCloseKey(hkey);
            if rc != 0 {
                anyhow::bail!("写开机自启注册表失败: {rc}");
            }
        } else {
            let mut hkey = 0;
            let rc = RegCreateKeyExW(
                HKEY_CURRENT_USER,
                key_w.as_ptr(),
                0,
                std::ptr::null(),
                0,
                KEY_SET_VALUE,
                std::ptr::null(),
                &mut hkey,
                std::ptr::null_mut(),
            );
            if rc == 0 {
                RegDeleteValueW(hkey, val_w.as_ptr());
                RegDeleteValueW(hkey, legacy_w.as_ptr());
                RegCloseKey(hkey);
            }
        }
    }
    Ok(())
}

#[cfg(not(windows))]
fn set_autostart(_enable: bool) -> anyhow::Result<()> {
    anyhow::bail!("当前平台不支持 Windows 注册表开机自启")
}

/// 自管理命令分发。返回 true = 已接管（main 不再跑服务）；false = 正常跑服务。
pub fn handle(argv: &[String], host: &str, port: u16) -> bool {
    let arg1 = argv.get(1).map(|s| s.as_str()).unwrap_or("");
    match arg1 {
        "status" => {
            let pids = sibling_pids();
            let (actual, alive) = resolve_service_port(host, port);
            let url = format!("http://{host}:{actual}");
            if alive {
                println!("[agent] running: {url} ({} service process)", pids.len());
            } else if pids.is_empty() {
                println!("[agent] stopped: {url} no listener, no service process");
            } else {
                println!(
                    "[agent] starting: {} service process alive but {url} not listening yet",
                    pids.len()
                );
            }
            true
        }
        "stop" => {
            // 只停与自己同目录的服务进程（镜像名全局杀会把别的安装位连坐——见
            // sibling_pids_same_dir 的注释）
            let pids = sibling_pids_same_dir();
            if pids.is_empty() {
                println!("[agent] no running service process (same directory)");
                return true;
            }
            let mut killed = 0;
            for pid in pids {
                #[cfg(windows)]
                use std::os::windows::process::CommandExt;
                #[cfg(not(windows))]
                use crate::unix_cmd::CommandExt;
                if std::process::Command::new("taskkill")
                    .args(["/F", "/PID", &pid.to_string()])
                    .creation_flags(0x0800_0000)
                    .output()
                    .is_ok()
                {
                    killed += 1;
                }
            }
            let data_root = crate::config::data_root();
            crate::server::port::remove_port_file(
                &data_root,
                crate::server::port::SERVER_PORT_FILE,
            );
            crate::server::port::remove_port_file(
                &data_root,
                crate::server::port::SHELL_CTL_PORT_FILE,
            );
            println!("[agent] stopped {killed} service process");
            true
        }
        "start" => {
            let (mut actual, alive) = resolve_service_port(host, port);
            if alive {
                println!("[agent] already running: http://{host}:{actual}");
            } else {
                match spawn_detached(&["--minimized"]) {
                    Ok(()) => {
                        actual =
                            wait_for_service_ready(host, port, std::time::Duration::from_secs(10));
                        println!("[agent] started in background: http://{host}:{actual}");
                    }
                    Err(e) => {
                        eprintln!("[agent] {e}");
                        return true;
                    }
                }
            }
            open_browser(&format!("http://{host}:{actual}"));
            true
        }
        "--install" => {
            match set_autostart(true) {
                Ok(()) => println!("[agent] autostart enabled (background service on login)"),
                Err(e) => eprintln!("[agent] {e}"),
            }
            true
        }
        "--uninstall" => {
            match set_autostart(false) {
                Ok(()) => println!("[agent] autostart removed"),
                Err(e) => eprintln!("[agent] {e}"),
            }
            true
        }
        "--minimized" => {
            // 后台子进程入口：隐藏控制台窗口后跑服务
            #[cfg(windows)]
            unsafe {
                use windows_sys::Win32::System::Console::GetConsoleWindow;
                use windows_sys::Win32::UI::WindowsAndMessaging::{SW_HIDE, ShowWindow};
                let hwnd = GetConsoleWindow();
                if hwnd != 0 {
                    ShowWindow(hwnd, SW_HIDE);
                }
            }
            false
        }
        "run" => {
            // 无头会话 CLI：在独立线程里跑阻塞 HTTP（reqwest 阻塞客户端不进
            // tokio 运行时），run_cli 所有出口都直接退进程，join 只是兜底。
            let rest: Vec<String> = argv[2..].to_vec();
            let host = host.to_string();
            let worker = std::thread::spawn(move || run_cli(&host, port, &rest));
            let _ = worker.join();
            true
        }
        "" => {
            // 双击：已跑→开浏览器；未跑→后台起自己→等端口落盘→开浏览器；自己退出（不占终端）
            let (actual, alive) = resolve_service_port(host, port);
            if alive {
                open_browser(&format!("http://{host}:{actual}"));
            } else if sibling_pids().is_empty() {
                match spawn_detached(&["--minimized"]) {
                    Ok(()) => {
                        let ready_port =
                            wait_for_service_ready(host, port, std::time::Duration::from_secs(10));
                        open_browser(&format!("http://{host}:{ready_port}"));
                    }
                    Err(e) => eprintln!("{e}"),
                }
            } else {
                // 有兄弟进程但端口未开：正在启动中，等一小会再开浏览器
                let ready_port =
                    wait_for_service_ready(host, port, std::time::Duration::from_secs(3));
                open_browser(&format!("http://{host}:{ready_port}"));
            }
            true
        }
        _ => {
            eprintln!(
                "[agent] unknown arg: {arg1} (usage: start / stop / status / run <消息> / --install / --uninstall)"
            );
            true
        }
    }
}

/// `run` 子命令的解析结果。
pub(super) struct RunArgs {
    pub message: String,
    pub session_id: String,
    pub model: String,
    pub approval_mode: String,
    pub timeout_secs: u64,
    /// on_approval=approve：无人值守时对高危操作放行（缺省拒绝）
    pub approve: bool,
    /// 打印完整 JSON（含过程与用量）而不是只打印最终回答
    pub json_out: bool,
}

/// 解析 `run` 子选项（纯函数，可单测）：
/// `pawch-agent.exe run <消息...> [--session <id>] [--model <m>] [--mode <档位>] [--timeout <秒>] [--approve] [--json]`
/// 消息可以是多个词（自动拼接），也可以只给一条完整字符串。
pub(super) fn parse_run_args(args: &[String]) -> Result<RunArgs, String> {
    let mut words: Vec<String> = Vec::new();
    let mut session_id = String::new();
    let mut model = String::new();
    let mut approval_mode = String::new();
    let mut timeout_secs = 600u64;
    let mut approve = false;
    let mut json_out = false;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "--session" => {
                i += 1;
                session_id = args.get(i).ok_or("--session 缺少值")?.clone();
            }
            "--model" => {
                i += 1;
                model = args.get(i).ok_or("--model 缺少值")?.clone();
            }
            "--mode" => {
                i += 1;
                approval_mode = args.get(i).ok_or("--mode 缺少值")?.clone();
            }
            "--timeout" => {
                i += 1;
                let raw = args.get(i).ok_or("--timeout 缺少值")?;
                timeout_secs = raw
                    .parse()
                    .map_err(|_| format!("--timeout 必须是秒数: {raw}"))?;
            }
            "--approve" => approve = true,
            "--json" => json_out = true,
            other if other.starts_with("--") => return Err(format!("未知参数: {other}")),
            other => words.push(other.to_string()),
        }
        i += 1;
    }
    let message = words.join(" ").trim().to_string();
    if message.is_empty() {
        return Err("缺少要唤醒的消息内容".into());
    }
    Ok(RunArgs {
        message,
        session_id,
        model,
        approval_mode,
        timeout_secs,
        approve,
        json_out,
    })
}

/// 无头会话 CLI 主体：打本地服务 `/api/headless/run`，打印最终回答。
/// 所有出口都退进程：done=0，其余（出错/超时/取消/连接失败）=1，参数错=2。
fn run_cli(host: &str, port: u16, args: &[String]) -> ! {
    let ra = match parse_run_args(args) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("[agent] {e}");
            eprintln!(
                "usage: pawch-agent.exe run <消息> [--session <id>] [--model <m>] [--mode read-only|auto|full-access] [--timeout <秒>] [--approve] [--json]"
            );
            std::process::exit(2);
        }
    };
    let (actual_port, alive) = resolve_service_port(host, port);
    let url = format!("http://{host}:{actual_port}/api/headless/run");
    if !alive {
        eprintln!(
            "[agent] 服务未在 http://{host}:{actual_port} 监听：先 pawch-agent.exe start（或双击 pawch-agent.exe）"
        );
        std::process::exit(1);
    }
    // 坑 17：reqwest 在 Windows 上会读系统代理注册表，环回请求被代理接走返 502——
    // 打本机服务必须 no_proxy。
    let client = match reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(ra.timeout_secs.max(60) + 30))
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            eprintln!("[agent] 创建 HTTP 客户端失败: {e}");
            std::process::exit(1);
        }
    };
    // D1：本机 API 要访问令牌（页面走同源 cookie；命令行读 <数据目录>/server.token 加 Bearer）
    let token = match crate::server::auth::token_from_file() {
        Some(t) => t,
        None => {
            eprintln!(
                "[agent] 读不到访问令牌 {}（服务未启动或版本过旧）：先 pawch-agent.exe start",
                crate::config::data_root()
                    .join(crate::server::auth::TOKEN_FILE)
                    .display()
            );
            std::process::exit(1);
        }
    };
    let body = serde_json::json!({
        "message": ra.message,
        "session_id": ra.session_id,
        "model": ra.model,
        "approval_mode": ra.approval_mode,
        "on_approval": if ra.approve { "approve" } else { "deny" },
        "timeout_secs": ra.timeout_secs,
        "purpose": "cli",
    });
    let resp = client.post(&url).bearer_auth(&token).json(&body).send();
    let resp = match resp {
        Ok(r) => r,
        Err(e) => {
            eprintln!("[agent] 请求失败: {e}");
            std::process::exit(1);
        }
    };
    let http_ok = resp.status().is_success();
    let parsed: serde_json::Value = match resp.json() {
        Ok(v) => v,
        Err(e) => {
            eprintln!("[agent] 响应解析失败: {e}");
            std::process::exit(1);
        }
    };
    if ra.json_out {
        println!(
            "{}",
            serde_json::to_string_pretty(&parsed).unwrap_or_default()
        );
    } else {
        for n in parsed
            .get("notices")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(s) = n.as_str() {
                eprintln!("[提示] {s}");
            }
        }
        if let Some(ans) = parsed.get("answer").and_then(serde_json::Value::as_str)
            && !ans.is_empty()
        {
            println!("{ans}");
        }
        if let Some(err) = parsed.get("error").and_then(serde_json::Value::as_str) {
            eprintln!("[agent] {err}");
        }
    }
    let status = parsed
        .get("status")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    let has_error = parsed.get("error").is_some();
    if http_ok && status == "done" && !has_error {
        std::process::exit(0);
    }
    if !http_ok {
        std::process::exit(1);
    }
    eprintln!("[agent] 无头会话状态: {status}");
    std::process::exit(1);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `run` 子选项解析——消息多词拼接、各 flags、缺省值（安全侧）。
    #[test]
    fn parse_run_args_covers_words_flags_and_defaults() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // 多词消息自动拼接；缺省 = 拒绝高危 / 600s 超时 / 不打印 JSON
        let r = parse_run_args(&a(&["帮我看下", "构建为什么挂了"])).unwrap();
        assert_eq!(r.message, "帮我看下 构建为什么挂了");
        assert!(!r.approve, "缺省必须拒绝高危操作");
        assert_eq!(r.timeout_secs, 600);
        assert!(!r.json_out);
        assert!(r.session_id.is_empty());
        // 全套 flags
        let r = parse_run_args(&a(&[
            "跑一下",
            "测试",
            "--session",
            "abc-123",
            "--model",
            "step-5-preview",
            "--mode",
            "read-only",
            "--timeout",
            "90",
            "--approve",
            "--json",
        ]))
        .unwrap();
        assert_eq!(r.message, "跑一下 测试");
        assert_eq!(r.session_id, "abc-123");
        assert_eq!(r.model, "step-5-preview");
        assert_eq!(r.approval_mode, "read-only");
        assert_eq!(r.timeout_secs, 90);
        assert!(r.approve);
        assert!(r.json_out);
        // 出错路径：空消息 / 缺值 / 未知 flag / 非数字超时
        assert!(parse_run_args(&a(&[])).is_err());
        assert!(parse_run_args(&a(&["--session"])).is_err());
        assert!(parse_run_args(&a(&["hi", "--oops"])).is_err());
        assert!(parse_run_args(&a(&["hi", "--timeout", "abc"])).is_err());
    }

    #[test]
    fn parse_pids_reads_csv_and_skips_self() {
        let text = "\"pawch-agent.exe\",\"1234\",\"Console\",\"1\",\"17,280 K\"\r\n\
                    \"pawch-agent.exe\",\"4321\",\"Console\",\"1\",\"20,000 K\"\r\n\
                    \r\n";
        // 自己（1234）必须被排除，否则 stop 会把自己也杀掉
        assert_eq!(parse_pids(text, 1234), vec![4321]);
        assert_eq!(parse_pids(text, 9999), vec![1234, 4321]);
        // tasklist 查无结果时的固定文案不产生 PID
        assert!(
            parse_pids(
                "INFO: No tasks are running which match the specified criteria.",
                1
            )
            .is_empty()
        );
        assert!(parse_pids("", 1).is_empty());
        // 只有一列（异常输出）不 panic、不产 PID
        assert!(parse_pids("\"pawch-agent.exe\"", 1).is_empty());
    }

    #[test]
    fn port_open_detects_listener() {
        // 起一个真监听：探针必须报 true
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        assert!(port_open("127.0.0.1", port), "有监听时应为 true");
        drop(l);
        // 未监听的端口：报 false（超时 200ms 内返回，不会卡住 status/start 判断）
        let free = {
            let t = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let p = t.local_addr().unwrap().port();
            drop(t);
            p
        };
        assert!(!port_open("127.0.0.1", free), "无监听时应为 false");
    }

    /// status 分支是只读的（打印 + 探针），可以在测试里安全跑通，确认没有 panic。
    #[test]
    fn status_command_takes_over_without_side_effects() {
        let argv = vec!["pawch-agent.exe".to_string(), "status".to_string()];
        assert!(handle(&argv, "127.0.0.1", 1), "status 应接管并立刻返回");
    }

    /// stop 只杀同目录：CIM 输出解析 + 目录过滤（2026-11-03 全局杀误伤实测的回归测试）。
    #[test]
    fn parse_process_paths_and_same_dir_filter() {
        let text = "101|C:\\App\\pawch-agent.exe\n102|C:\\App\\pawch-agent.exe\n103|D:\\Pawch Agent\\pawch-agent.exe\n104|\nbadline\n";
        let procs = parse_process_paths(text, 100);
        assert_eq!(procs.len(), 4);
        // 同目录过滤：D 盘的用户正式安装不被 C:\App 的 stop 连坐
        let own = std::path::PathBuf::from("C:\\App\\pawch-agent.exe");
        let want = own.parent().unwrap().display().to_string().to_lowercase();
        let hit: Vec<u32> = procs
            .iter()
            .filter(|(_, p)| {
                let dir = std::path::Path::new(p)
                    .parent()
                    .map(|d| d.display().to_string().to_lowercase())
                    .unwrap_or_default();
                !dir.is_empty() && dir == want
            })
            .map(|(pid, _)| *pid)
            .collect();
        assert_eq!(
            hit,
            vec![101, 102],
            "只留同目录的 pid，103（别的目录）与空路径不入列"
        );
    }
}
