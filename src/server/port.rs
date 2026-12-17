//! 动态端口协商与运行时端口文件（`<data_dir>/server.port` 等）。
//!
//! 设计目标：
//! - 默认优先尝试配置/约定端口（HTTP 5173、控制通道 9225、壳 CDP 9223），端口空闲时
//!   保持与历史完全一致；
//! - 端口被占用（例如 5173 与 Vite 撞端口）时自动回退 `bind(0)` 由 OS 分配空闲端口，
//!   并将实际端口落盘到 `<data_dir>`，壳、CLI、eval 与脚本统一读文件连接。

use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::Duration;
use tokio::net::TcpListener;

/// HTTP 主服务运行时端口文件（位于 `<data_dir>/server.port`）。
pub const SERVER_PORT_FILE: &str = "server.port";
/// 桌面壳控制通道运行时端口文件（位于 `<data_dir>/shell.ctl.port`）。
pub const SHELL_CTL_PORT_FILE: &str = "shell.ctl.port";
/// 桌面壳 WebView2 CDP 运行时端口文件（位于 `<data_dir>/shell.cdp.port`）。
pub const SHELL_CDP_PORT_FILE: &str = "shell.cdp.port";

/// 当前服务进程实际绑定的 HTTP 端口（0 表示尚未绑定）。
static ACTIVE_HTTP_PORT: AtomicU16 = AtomicU16::new(0);

/// 记录当前进程实际监听的 HTTP 端口。
pub fn set_active_http_port(port: u16) {
    ACTIVE_HTTP_PORT.store(port, Ordering::Relaxed);
}

/// 读取当前服务实际监听的 HTTP 端口：优先内存值，其次 `<data_dir>/server.port`，最后回退 5173。
pub fn active_http_port() -> u16 {
    let p = ACTIVE_HTTP_PORT.load(Ordering::Relaxed);
    if p != 0 {
        return p;
    }
    read_port_file(&crate::config::data_root(), SERVER_PORT_FILE).unwrap_or(5173)
}

/// 从 `<data_dir>/<filename>` 读取端口号（1..=65535）。
pub fn read_port_file(data_dir: &Path, filename: &str) -> Option<u16> {
    let text = std::fs::read_to_string(data_dir.join(filename)).ok()?;
    let port: u16 = text.trim().parse().ok()?;
    (port != 0).then_some(port)
}

/// 将端口号写入 `<data_dir>/<filename>`（失败不致命，由调用方记日志）。
pub fn write_port_file(data_dir: &Path, filename: &str, port: u16) -> std::io::Result<()> {
    let _ = std::fs::create_dir_all(data_dir);
    let path = data_dir.join(filename);
    let tmp = data_dir.join(format!("{filename}.tmp.{}", std::process::id()));
    std::fs::write(&tmp, format!("{port}\n"))?;
    if let Err(e) = std::fs::rename(&tmp, &path) {
        // Windows 上 rename 到已存在文件偶尔失败，回退直接覆盖写
        let _ = std::fs::remove_file(&tmp);
        std::fs::write(&path, format!("{port}\n")).map_err(|_| e)?;
    }
    Ok(())
}

/// 清理运行时端口文件（服务停止时调用，忽略不存在错误）。
pub fn remove_port_file(data_dir: &Path, filename: &str) {
    let _ = std::fs::remove_file(data_dir.join(filename));
}

/// 优先绑定 `host:preferred`；若端口被占用（`AddrInUse`），自动回退 `host:0` 由 OS 分配空闲端口。
///
/// 返回 `(listener, actual_port, fell_back)`。
pub async fn bind_preferred_or_any(
    host: &str,
    preferred: u16,
) -> std::io::Result<(TcpListener, u16, bool)> {
    let addr = format!("{host}:{preferred}");
    match TcpListener::bind(&addr).await {
        Ok(listener) => {
            let actual = listener.local_addr()?.port();
            Ok((listener, actual, false))
        }
        Err(e) if preferred != 0 && e.kind() == ErrorKind::AddrInUse => {
            let fallback_addr = format!("{host}:0");
            let listener = TcpListener::bind(&fallback_addr).await?;
            let actual = listener.local_addr()?.port();
            Ok((listener, actual, true))
        }
        Err(e) => Err(e),
    }
}

/// 探测 `host:port` 上是否运行着 Pawch Agent HTTP 服务。
///
/// 相比裸 TCP 连接，这里发一条极轻量的 `GET /api/health` 并核验 `X-Pawch-Agent: 1` 头
/// （或纯文本 `ok` 响应体），避免把同端口的 Vite / 其它本地服务误判成 Pawch。
pub fn probe_pawch_health(host: &str, port: u16) -> bool {
    if port == 0 {
        return false;
    }
    let addr: SocketAddr = format!("{host}:{port}")
        .parse()
        .unwrap_or_else(|_| SocketAddr::from(([127, 0, 0, 1], port)));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(250)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(300)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(250)));
    let req =
        format!("GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
    if stream.write_all(req.as_bytes()).is_err() {
        return false;
    }
    let mut buf = [0u8; 1024];
    let n = match stream.read(&mut buf) {
        Ok(n) if n > 0 => n,
        _ => return false,
    };
    is_pawch_health_response(&String::from_utf8_lossy(&buf[..n]))
}

/// 解析 `/api/health` 的原始 HTTP 响应。纯函数，便于单测。
pub(crate) fn is_pawch_health_response(raw: &str) -> bool {
    let mut lines = raw.lines();
    let Some(status) = lines.next() else {
        return false;
    };
    if !status.contains(" 200 ") && !status.ends_with(" 200") {
        return false;
    }
    let lower = raw.to_ascii_lowercase();
    if lower.contains("\nx-pawch-agent: 1") || lower.contains("\r\nx-pawch-agent: 1") {
        return true;
    }
    // 兼容旧版未加 X-Pawch-Agent 头的 Pawch 服务：body 恰好为 "ok"
    if let Some((_, body)) = raw
        .split_once("\r\n\r\n")
        .or_else(|| raw.split_once("\n\n"))
    {
        return body.trim() == "ok";
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn port_file_roundtrip_and_invalid_values() {
        let dir = std::env::temp_dir().join(format!("pawch-port-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        assert_eq!(read_port_file(&dir, SERVER_PORT_FILE), None);
        write_port_file(&dir, SERVER_PORT_FILE, 52123).unwrap();
        assert_eq!(read_port_file(&dir, SERVER_PORT_FILE), Some(52123));

        // 0 与非法内容都应返回 None
        std::fs::write(dir.join(SERVER_PORT_FILE), "0\n").unwrap();
        assert_eq!(read_port_file(&dir, SERVER_PORT_FILE), None);
        std::fs::write(dir.join(SERVER_PORT_FILE), "not-a-port\n").unwrap();
        assert_eq!(read_port_file(&dir, SERVER_PORT_FILE), None);

        remove_port_file(&dir, SERVER_PORT_FILE);
        assert_eq!(read_port_file(&dir, SERVER_PORT_FILE), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn bind_preferred_or_any_falls_back_when_occupied() {
        let occupied = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let busy_port = occupied.local_addr().unwrap().port();

        let (listener, actual, fell_back) =
            bind_preferred_or_any("127.0.0.1", busy_port).await.unwrap();
        assert!(fell_back, "occupied port should trigger dynamic fallback");
        assert_ne!(actual, busy_port);
        assert_ne!(actual, 0);
        drop(listener);
        drop(occupied);
    }

    #[test]
    fn health_response_distinguishes_pawch_from_other_servers() {
        let pawch_new = "HTTP/1.1 200 OK\r\nx-pawch-agent: 1\r\ncontent-length: 2\r\n\r\nok";
        let pawch_old = "HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nok";
        let vite_html = "HTTP/1.1 200 OK\r\ncontent-type: text/html\r\n\r\n<!doctype html>";
        let not_found = "HTTP/1.1 404 Not Found\r\ncontent-length: 2\r\n\r\nok";

        assert!(is_pawch_health_response(pawch_new));
        assert!(is_pawch_health_response(pawch_old));
        assert!(!is_pawch_health_response(vite_html));
        assert!(!is_pawch_health_response(not_found));
    }
}
