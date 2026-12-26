//! Unix 可选持久化 Bash 会话（借鉴 DSH `dsh-tool-bash-persistent`）。
//!
//! 特点（与 DSH 设计哲学一致）：
//! - **按 `(session_id, workspace)` 隔离**：并发会话互不共享 shell，同一会话命令串行执行，
//!   跨命令保留 `cwd`、`export` 环境变量与已激活的 Python/Node 虚拟环境；
//! - **唯一 sentinel 标记锚定输出**：每条命令用随机 nonce 的起止标记包裹 stdout 与 stderr，
//!   精确提取本次命令的标准输出、标准错误与 `$?` 退出码，不混入旧缓冲或提示符；
//! - **重置而非修复**：任何超时、取消、`exit` 或管道断开都会整组击杀并丢弃该 shell，
//!   下次调用自动从干净状态启动。
//! - 默认关闭（不改变桌面端与 Harbor 默认行为），通过 `pawch-headless --persistent-shell`
//!   或 `PAWCH_PERSISTENT_SHELL=1` 开启。

use std::sync::atomic::{AtomicBool, Ordering};

static ENABLED: AtomicBool = AtomicBool::new(false);

pub fn set_enabled(on: bool) {
    ENABLED.store(on, Ordering::SeqCst);
}

pub fn is_enabled() -> bool {
    ENABLED.load(Ordering::SeqCst)
}

#[cfg(unix)]
mod imp {
    use std::{
        collections::HashMap,
        io::{Read, Write},
        os::unix::process::CommandExt,
        path::{Path, PathBuf},
        process::{Child, ChildStdin, Command, Stdio},
        sync::{Arc, Mutex, OnceLock, mpsc},
        thread,
        time::{Duration, Instant},
    };

    use crate::core::cancel::CancelFlag;
    use crate::sandbox::SandboxOutput;

    const KILL_GRACE: Duration = Duration::from_millis(200);
    const POLL_SLICE: Duration = Duration::from_millis(25);

    struct LiveBash {
        child: Child,
        pgid: i32,
        stdin: ChildStdin,
        stdout_rx: mpsc::Receiver<Vec<u8>>,
        stderr_rx: mpsc::Receiver<Vec<u8>>,
        stdout_pending: String,
        stderr_pending: String,
    }

    impl LiveBash {
        fn spawn(workspace: &Path) -> Result<Self, String> {
            let shell = crate::sandbox::system_shell();
            let mut cmd = Command::new(&shell);
            if shell.file_name().and_then(|s| s.to_str()) == Some("bash") {
                cmd.arg("--noprofile").arg("--norc");
            }
            cmd.current_dir(workspace)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            unsafe {
                cmd.pre_exec(|| {
                    if libc::setsid() == -1 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
            let mut child = cmd
                .spawn()
                .map_err(|e| format!("启动持久 Bash 失败: {e}"))?;
            let pgid = child.id() as i32;
            let mut stdin = child
                .stdin
                .take()
                .ok_or_else(|| "持久 Bash stdin 不可用".to_string())?;
            let stdout = child
                .stdout
                .take()
                .ok_or_else(|| "持久 Bash stdout 不可用".to_string())?;
            let stderr = child
                .stderr
                .take()
                .ok_or_else(|| "持久 Bash stderr 不可用".to_string())?;
            let stdout_rx = spawn_chunk_reader(stdout);
            let stderr_rx = spawn_chunk_reader(stderr);
            // 开启 pipefail（若为 bash），与一次性执行语义保持一致
            let _ = writeln!(stdin, "set -o pipefail 2>/dev/null || true");
            let _ = stdin.flush();
            Ok(Self {
                child,
                pgid,
                stdin,
                stdout_rx,
                stderr_rx,
                stdout_pending: String::new(),
                stderr_pending: String::new(),
            })
        }

        fn kill_and_reap(&mut self) {
            if self.pgid > 0 {
                unsafe {
                    libc::killpg(self.pgid, libc::SIGTERM);
                }
                thread::sleep(KILL_GRACE);
                unsafe {
                    libc::killpg(self.pgid, libc::SIGKILL);
                }
            }
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    impl Drop for LiveBash {
        fn drop(&mut self) {
            self.kill_and_reap();
        }
    }

    fn spawn_chunk_reader<R: Read + Send + 'static>(mut pipe: R) -> mpsc::Receiver<Vec<u8>> {
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let mut buf = [0u8; 8192];
            while let Ok(n) = pipe.read(&mut buf) {
                if n == 0 {
                    break;
                }
                if tx.send(buf[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
        rx
    }

    fn drain_nonblocking(rx: &mpsc::Receiver<Vec<u8>>, acc: &mut String) -> bool {
        let mut closed = false;
        loop {
            match rx.try_recv() {
                Ok(chunk) => acc.push_str(&String::from_utf8_lossy(&chunk)),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    closed = true;
                    break;
                }
            }
        }
        closed
    }

    fn registry() -> &'static Mutex<HashMap<(String, PathBuf), Arc<Mutex<Option<LiveBash>>>>> {
        static REG: OnceLock<Mutex<HashMap<(String, PathBuf), Arc<Mutex<Option<LiveBash>>>>>> =
            OnceLock::new();
        REG.get_or_init(|| Mutex::new(HashMap::new()))
    }

    /// 显式关闭并清理某会话的全部持久 Bash（任务结束/退出 CLI 时调用）。
    pub fn close_session(session_id: &str) {
        let keys: Vec<(String, PathBuf)> = registry()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .keys()
            .filter(|(sid, _)| sid == session_id)
            .cloned()
            .collect();
        for k in keys {
            if let Some(slot) = registry()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&k)
            {
                let mut g = slot.lock().unwrap_or_else(|e| e.into_inner());
                g.take(); // Drop 触发 kill_and_reap
            }
        }
    }

    /// 在持久 Bash 中运行一条命令并返回与一次性沙箱同形的 `SandboxOutput`。
    pub fn run(
        session_id: &str,
        workspace: &Path,
        command: &str,
        timeout_ms: u32,
        cancel: Option<Arc<CancelFlag>>,
    ) -> Result<(SandboxOutput, bool), String> {
        let key = (session_id.to_string(), workspace.to_path_buf());
        let slot = {
            let mut reg = registry().lock().unwrap_or_else(|e| e.into_inner());
            reg.entry(key)
                .or_insert_with(|| Arc::new(Mutex::new(None)))
                .clone()
        };
        let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_none() {
            *guard = Some(LiveBash::spawn(workspace)?);
        }
        let sh = guard.as_mut().expect("LiveBash initialized");

        // 排空历史残留缓冲
        let _ = drain_nonblocking(&sh.stdout_rx, &mut sh.stdout_pending);
        let _ = drain_nonblocking(&sh.stderr_rx, &mut sh.stderr_pending);
        sh.stdout_pending.clear();
        sh.stderr_pending.clear();

        let nonce = uuid::Uuid::new_v4().simple().to_string();
        let start_mark = format!("__PAWCH_S_{nonce}__");
        let end_out_prefix = format!("__PAWCH_E_{nonce}__:");
        let end_err_mark = format!("__PAWCH_EE_{nonce}__");

        // 用起止标记包裹用户命令：不改写原命令语法（支持多行/函数/heredoc/cd/export）
        let wrapped = format!(
            "printf '%s\\n' '{start_mark}'\n\
             printf '%s\\n' '{start_mark}' >&2\n\
             {command}\n\
             __pawch_ec=$?\n\
             printf '\\n{end_out_prefix}%d\\n' \"$__pawch_ec\"\n\
             printf '\\n{end_err_mark}\\n' >&2\n"
        );
        if let Err(e) = sh
            .stdin
            .write_all(wrapped.as_bytes())
            .and_then(|_| sh.stdin.flush())
        {
            guard.take();
            return Err(format!("写入持久 Bash 失败（会话已重置）: {e}"));
        }

        let start = Instant::now();
        let timeout = Duration::from_millis(timeout_ms as u64);
        let mut out_done: Option<(String, u32)> = None;
        let mut err_done: Option<String> = None;

        loop {
            if let Some(flag) = &cancel
                && flag.is_set()
            {
                let partial_out = extract_partial(&sh.stdout_pending, &start_mark);
                let partial_err = extract_partial(&sh.stderr_pending, &start_mark);
                guard.take();
                return Ok((
                    SandboxOutput {
                        exit_code: None,
                        timed_out: false,
                        cancelled: true,
                        stdout: partial_out,
                        stderr: partial_err,
                    },
                    true,
                ));
            }

            let out_closed = drain_nonblocking(&sh.stdout_rx, &mut sh.stdout_pending);
            let err_closed = drain_nonblocking(&sh.stderr_rx, &mut sh.stderr_pending);

            if out_done.is_none()
                && let Some(parsed) =
                    extract_stdout(&sh.stdout_pending, &start_mark, &end_out_prefix)
            {
                out_done = Some(parsed);
            }
            if err_done.is_none()
                && let Some(parsed) = extract_stderr(&sh.stderr_pending, &start_mark, &end_err_mark)
            {
                err_done = Some(parsed);
            }

            if let (Some((stdout, code)), Some(stderr)) = (&out_done, &err_done) {
                return Ok((
                    SandboxOutput {
                        exit_code: Some(*code),
                        timed_out: false,
                        cancelled: false,
                        stdout: stdout.clone(),
                        stderr: stderr.clone(),
                    },
                    false,
                ));
            }

            // 检测命令主动执行了 `exit` 导致 shell 退出
            if let Ok(Some(st)) = sh.child.try_wait() {
                let _ = drain_nonblocking(&sh.stdout_rx, &mut sh.stdout_pending);
                let _ = drain_nonblocking(&sh.stderr_rx, &mut sh.stderr_pending);
                let stdout = out_done
                    .map(|(s, _)| s)
                    .unwrap_or_else(|| extract_partial(&sh.stdout_pending, &start_mark));
                let stderr =
                    err_done.unwrap_or_else(|| extract_partial(&sh.stderr_pending, &start_mark));
                let code = st.code().map(|c| c as u32);
                guard.take();
                return Ok((
                    SandboxOutput {
                        exit_code: code,
                        timed_out: false,
                        cancelled: false,
                        stdout,
                        stderr,
                    },
                    true,
                ));
            }

            if out_closed && err_closed {
                let stdout = out_done
                    .map(|(s, _)| s)
                    .unwrap_or_else(|| extract_partial(&sh.stdout_pending, &start_mark));
                let stderr =
                    err_done.unwrap_or_else(|| extract_partial(&sh.stderr_pending, &start_mark));
                let code = sh
                    .child
                    .try_wait()
                    .ok()
                    .flatten()
                    .and_then(|s| s.code())
                    .map(|c| c as u32);
                guard.take();
                return Ok((
                    SandboxOutput {
                        exit_code: code,
                        timed_out: false,
                        cancelled: false,
                        stdout,
                        stderr,
                    },
                    true,
                ));
            }

            if start.elapsed() >= timeout {
                let partial_out = extract_partial(&sh.stdout_pending, &start_mark);
                let partial_err = extract_partial(&sh.stderr_pending, &start_mark);
                guard.take();
                return Ok((
                    SandboxOutput {
                        exit_code: None,
                        timed_out: true,
                        cancelled: false,
                        stdout: partial_out,
                        stderr: partial_err,
                    },
                    true,
                ));
            }

            thread::sleep(POLL_SLICE);
        }
    }

    fn strip_after_start<'a>(buf: &'a str, start_mark: &str) -> Option<&'a str> {
        let pos = buf.find(start_mark)?;
        let after = &buf[pos + start_mark.len()..];
        Some(after.strip_prefix('\n').unwrap_or(after))
    }

    fn extract_partial(buf: &str, start_mark: &str) -> String {
        strip_after_start(buf, start_mark)
            .unwrap_or(buf)
            .to_string()
    }

    fn extract_stdout(buf: &str, start_mark: &str, end_prefix: &str) -> Option<(String, u32)> {
        let body = strip_after_start(buf, start_mark)?;
        let end_pos = body.find(end_prefix)?;
        let after = &body[end_pos + end_prefix.len()..];
        let nl = after.find('\n')?;
        let code: u32 = after[..nl].trim().parse().unwrap_or(1);
        let raw_out = &body[..end_pos];
        // 去掉我们为 end 标记额外补的一个前置 '\n'
        let clean = raw_out.strip_suffix('\n').unwrap_or(raw_out);
        Some((clean.to_string(), code))
    }

    fn extract_stderr(buf: &str, start_mark: &str, end_mark: &str) -> Option<String> {
        let body = strip_after_start(buf, start_mark)?;
        let end_pos = body.find(end_mark)?;
        let after = &body[end_pos + end_mark.len()..];
        if !after.contains('\n') {
            return None;
        }
        let raw_err = &body[..end_pos];
        let clean = raw_err.strip_suffix('\n').unwrap_or(raw_err);
        Some(clean.to_string())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn persistent_bash_keeps_cwd_env_and_resets_on_exit() {
            let tmp = std::env::temp_dir().join(format!("pawch-pbash-{}", uuid::Uuid::new_v4()));
            let sub = tmp.join("sub");
            std::fs::create_dir_all(&sub).unwrap();
            let sid = format!("test-pbash-{}", uuid::Uuid::new_v4());

            let (o1, reset1) =
                run(&sid, &tmp, "cd sub && export FOO_BAR=hello_42", 5000, None).unwrap();
            assert!(!reset1);
            assert_eq!(o1.exit_code, Some(0));

            let (o2, reset2) = run(&sid, &tmp, "pwd && echo $FOO_BAR", 5000, None).unwrap();
            assert!(!reset2);
            assert_eq!(o2.exit_code, Some(0));
            assert!(o2.stdout.contains("sub"), "stdout={}", o2.stdout);
            assert!(o2.stdout.contains("hello_42"), "stdout={}", o2.stdout);

            // exit 会重置 shell，下次回到初始工作区且 FOO_BAR 清空
            let (o3, reset3) = run(&sid, &tmp, "exit 7", 5000, None).unwrap();
            assert!(reset3);
            assert_eq!(o3.exit_code, Some(7));

            let (o4, reset4) = run(&sid, &tmp, "echo \"val=$FOO_BAR\"", 5000, None).unwrap();
            assert!(!reset4);
            assert_eq!(o4.stdout.trim(), "val=");

            close_session(&sid);
            let _ = std::fs::remove_dir_all(&tmp);
        }
    }
}

#[cfg(unix)]
pub use imp::{close_session, run};

#[cfg(not(unix))]
pub fn close_session(_session_id: &str) {}
