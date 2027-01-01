//! 异步后台任务管理器与退出事件唤醒底座。
//!
//! 设计要点：
//! - 支持将长耗时 `shell` 命令（编译/测试/打包）或常驻服务（`is_daemon=true`，如 dev server）
//!   托管在后台独立进程树中（Windows 挂 `JobGuard` `KILL_ON_JOB_CLOSE`，Unix 挂独立进程组 `killpg`），
//!   零孤儿进程、无需 ConPTY。
//! - 同步→后台无缝衔接：`spawn_and_wait` 先等 `wait_ms`（默认 1500ms），若命令在此期间结束直接返回
//!   完整输出；若仍在运行则立即返回 `task_id` 与日志路径，释放当前对话轮次。
//! - 实时落盘日志到 `<log_dir>/bg_tasks/<id>.log`，运行中可随时通过 `task(action="logs")` 查看最新输出。
//! - 非 daemon 任务自然结束时（未被用户 kill）触发 `on_finish` 回调，由服务层决定走「运行中 steer 注入 /
//!   前端流式唤醒 / 无头兜底唤醒」。

use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde::Serialize;

use crate::sandbox::SandboxLimits;

/// 单个后台任务对外摘要（HTTP /api/bg-tasks、UI 状态条、`task` 工具共用）。
#[derive(Debug, Clone, Serialize)]
pub struct BgTaskSummary {
    pub id: String,
    pub session_id: String,
    pub workspace: String,
    pub command: String,
    pub label: String,
    pub is_daemon: bool,
    /// running | exited | failed | killed | timed_out
    pub status: String,
    pub exit_code: Option<i32>,
    pub started_at: u64,
    pub finished_at: Option<u64>,
    pub duration_ms: u64,
    pub log_path: String,
    #[serde(default)]
    pub branch_epoch: u64,
}

/// 拉起后台任务的入参。
#[derive(Debug, Clone)]
pub struct BgSpawnReq {
    pub session_id: String,
    pub workspace: PathBuf,
    pub command: String,
    /// Windows: "cmd" | "powershell"; Unix: "bash" | "sh"
    pub shell_kind: String,
    pub label: String,
    pub is_daemon: bool,
    /// 先同步等待多少毫秒，超期仍在跑才转后台（200..=10000）
    pub wait_ms: u64,
    /// 最大运行秒数（daemon 为 0 表示不限时；非 daemon 默认 1800s）
    pub max_duration_secs: u64,
    pub limits: SandboxLimits,
    /// 派发时刻的会话分支代次（回滚后丢弃旧分支完成通知）
    pub branch_epoch: u64,
}

/// `spawn_and_wait` 的返回：要么在 `wait_ms` 内直接跑完，要么已转入后台。
#[derive(Debug, Clone)]
pub enum BgSpawnOutcome {
    Finished {
        exit_code: i32,
        duration_ms: u64,
        output: String,
    },
    Running {
        summary: Box<BgTaskSummary>,
        initial_output: String,
    },
}

/// 任务完成回调：(摘要, 尾部日志文本, 是否因用户手动 kill 而抑制唤醒)
pub type FinishHook = Arc<dyn Fn(BgTaskSummary, String, bool) + Send + Sync>;

type KillerSlot = Arc<Mutex<Option<Box<dyn FnOnce() + Send>>>>;

struct TaskHandle {
    summary: BgTaskSummary,
    started_instant: Instant,
    killed: Arc<AtomicBool>,
    /// 主动击杀整棵进程树的闭包
    killer: KillerSlot,
}

pub struct BgTaskManager {
    log_dir: PathBuf,
    next_id: AtomicU64,
    tasks: Arc<Mutex<HashMap<String, TaskHandle>>>,
    order: Arc<Mutex<Vec<String>>>,
    on_finish: Arc<Mutex<Option<FinishHook>>>,
}

static GLOBAL_MANAGER: OnceLock<Arc<BgTaskManager>> = OnceLock::new();

/// 初始化全局后台任务管理器（服务启动时调用一次）。
pub fn init_global(log_dir: PathBuf, on_finish: FinishHook) -> Arc<BgTaskManager> {
    let mgr = GLOBAL_MANAGER.get_or_init(|| Arc::new(BgTaskManager::new(log_dir.clone())));
    mgr.set_finish_hook(on_finish);
    mgr.clone()
}

/// 获取全局管理器（测试或未初始化时回退到临时目录）。
pub fn global() -> Arc<BgTaskManager> {
    GLOBAL_MANAGER
        .get_or_init(|| Arc::new(BgTaskManager::new(std::env::temp_dir().join("pawch-bg"))))
        .clone()
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn make_label(label: &str, command: &str) -> String {
    let l = label.trim();
    if !l.is_empty() {
        return l.chars().take(60).collect();
    }
    let first_line = command
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or(command)
        .trim();
    let chars: Vec<char> = first_line.chars().collect();
    if chars.len() <= 56 {
        first_line.to_string()
    } else {
        let head: String = chars[..55].iter().collect();
        format!("{head}…")
    }
}

/// 读取文件最后 `tail_lines` 行（并限制总字符数防止撑爆上下文）。
pub fn read_log_tail(path: &Path, tail_lines: usize, max_chars: usize) -> String {
    let Ok(raw) = fs::read_to_string(path) else {
        return String::new();
    };
    let lines: Vec<&str> = raw.lines().collect();
    let start = lines.len().saturating_sub(tail_lines.max(1));
    let joined = lines[start..].join("\n");
    let total = joined.chars().count();
    if total <= max_chars {
        joined
    } else {
        let skip = total - max_chars;
        let tail: String = joined.chars().skip(skip).collect();
        format!("…(已截断前 {skip} 字符)\n{tail}")
    }
}

impl BgTaskManager {
    pub fn new(log_dir: PathBuf) -> Self {
        let dir = log_dir.join("bg_tasks");
        let _ = fs::create_dir_all(&dir);
        Self {
            log_dir: dir,
            next_id: AtomicU64::new(1),
            tasks: Arc::new(Mutex::new(HashMap::new())),
            order: Arc::new(Mutex::new(Vec::new())),
            on_finish: Arc::new(Mutex::new(None)),
        }
    }

    pub fn set_finish_hook(&self, hook: FinishHook) {
        if let Ok(mut slot) = self.on_finish.lock() {
            *slot = Some(hook);
        }
    }

    /// 启动命令并最多同步等待 `wait_ms`；超时未完则转后台并返回 `BgSpawnOutcome::Running`。
    pub fn spawn_and_wait(&self, req: BgSpawnReq) -> Result<BgSpawnOutcome, String> {
        let seq = self.next_id.fetch_add(1, Ordering::Relaxed);
        let short = &uuid::Uuid::new_v4().simple().to_string()[..8];
        let id = format!("bg-{short}-{seq}");
        let _ = fs::create_dir_all(&self.log_dir);
        let log_path = self.log_dir.join(format!("{id}.log"));
        let log_file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&log_path)
            .map_err(|e| format!("创建后台任务日志失败: {e}"))?;
        let log_writer = Arc::new(Mutex::new(log_file));

        let mut cmd = build_command(&req);
        cmd.current_dir(&req.workspace)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }

        let mut child = cmd.spawn().map_err(|e| format!("拉起后台进程失败: {e}"))?;

        #[cfg(windows)]
        let job_arc: Option<Arc<crate::sandbox::job::JobGuard>> = {
            use std::os::windows::io::AsRawHandle;
            match crate::sandbox::job::JobGuard::new(&req.limits, false) {
                Ok(j) => {
                    let _ = j.assign(child.as_raw_handle() as isize);
                    Some(Arc::new(j))
                }
                Err(_) => None,
            }
        };

        let child_pid = child.id();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        // 独立读线程：实时把 stdout/stderr 写入日志文件
        let w1 = log_writer.clone();
        let t_out = stdout.map(|out| {
            std::thread::spawn(move || {
                pipe_to_file(out, &w1);
            })
        });
        let w2 = log_writer.clone();
        let t_err = stderr.map(|err| {
            std::thread::spawn(move || {
                pipe_to_file(err, &w2);
            })
        });

        let killed = Arc::new(AtomicBool::new(false));
        let done = Arc::new(AtomicBool::new(false));
        let started_at = now_ms();
        let started_instant = Instant::now();
        let label = make_label(&req.label, &req.command);

        let summary = BgTaskSummary {
            id: id.clone(),
            session_id: req.session_id.clone(),
            workspace: req.workspace.display().to_string(),
            command: req.command.clone(),
            label,
            is_daemon: req.is_daemon,
            status: "running".to_string(),
            exit_code: None,
            started_at,
            finished_at: None,
            duration_ms: 0,
            log_path: log_path.display().to_string(),
            branch_epoch: req.branch_epoch,
        };

        #[cfg(windows)]
        let killer_fn: Box<dyn FnOnce() + Send> = {
            let job_clone = job_arc.clone();
            Box::new(move || {
                if let Some(j) = job_clone {
                    j.terminate();
                } else {
                    let _ = Command::new("taskkill")
                        .args(["/PID", &child_pid.to_string(), "/T", "/F"])
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .status();
                }
            })
        };
        #[cfg(unix)]
        let killer_fn: Box<dyn FnOnce() + Send> = Box::new(move || {
            let pgid = format!("-{child_pid}");
            let _ = Command::new("kill")
                .args(["-TERM", &pgid])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            std::thread::sleep(Duration::from_millis(200));
            let _ = Command::new("kill")
                .args(["-KILL", &pgid])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        });

        let killer = Arc::new(Mutex::new(Some(killer_fn)));
        {
            let mut map = self.tasks.lock().unwrap_or_else(|e| e.into_inner());
            map.insert(
                id.clone(),
                TaskHandle {
                    summary: summary.clone(),
                    started_instant,
                    killed: killed.clone(),
                    killer: killer.clone(),
                },
            );
            let mut ord = self.order.lock().unwrap_or_else(|e| e.into_inner());
            ord.push(id.clone());
            // 最多保留最近 100 条已完成记录，避免长期运行内存增长
            if ord.len() > 100 {
                let mut kept = Vec::with_capacity(ord.len());
                for tid in ord.iter() {
                    let is_running = map
                        .get(tid)
                        .map(|h| h.summary.status == "running")
                        .unwrap_or(false);
                    if is_running || kept.len() + 60 >= ord.len() {
                        kept.push(tid.clone());
                    } else {
                        map.remove(tid);
                    }
                }
                *ord = kept;
            }
        }

        // 后台看守线程：等进程退出 / 墙钟超时 → 落状态 → 触发 on_finish 唤醒
        let tasks_ref = self.tasks.clone();
        let hook_ref = self.on_finish.clone();
        let id_bg = id.clone();
        let log_bg = log_path.clone();
        let killed_bg = killed.clone();
        let done_bg = done.clone();
        let killer_bg = killer.clone();
        let is_daemon = req.is_daemon;
        let max_dur = if is_daemon || req.max_duration_secs == 0 {
            None
        } else {
            Some(Duration::from_secs(req.max_duration_secs))
        };
        let sync_done = Arc::new(AtomicBool::new(false));
        let sync_done_bg = sync_done.clone();
        let backgrounded = Arc::new(AtomicBool::new(false));
        let backgrounded_bg = backgrounded.clone();

        std::thread::spawn(move || {
            #[cfg(windows)]
            let _keep_job = job_arc;

            let mut timed_out = false;
            let exit_code: Option<i32> = loop {
                match child.try_wait() {
                    Ok(Some(st)) => break st.code(),
                    Ok(None) => {
                        if killed_bg.load(Ordering::Acquire) {
                            let _ = child.kill();
                            let _ = child.wait();
                            break None;
                        }
                        if let Some(limit) = max_dur
                            && started_instant.elapsed() >= limit
                        {
                            timed_out = true;
                            if let Ok(mut slot) = killer_bg.lock()
                                && let Some(f) = slot.take()
                            {
                                f();
                            }
                            let _ = child.kill();
                            let _ = child.wait();
                            break None;
                        }
                        std::thread::sleep(Duration::from_millis(80));
                    }
                    Err(_) => break None,
                }
            };

            if let Some(t) = t_out {
                let _ = t.join();
            }
            if let Some(t) = t_err {
                let _ = t.join();
            }

            let finished_at = now_ms();
            let duration_ms = started_instant.elapsed().as_millis() as u64;
            let was_killed = killed_bg.load(Ordering::Acquire);
            let status = if was_killed {
                "killed"
            } else if timed_out {
                "timed_out"
            } else if exit_code == Some(0) {
                "exited"
            } else {
                "failed"
            };

            let updated_summary = {
                let mut map = tasks_ref.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(h) = map.get_mut(&id_bg) {
                    h.summary.status = status.to_string();
                    h.summary.exit_code = exit_code;
                    h.summary.finished_at = Some(finished_at);
                    h.summary.duration_ms = duration_ms;
                    if let Ok(mut slot) = h.killer.lock() {
                        *slot = None;
                    }
                    Some(h.summary.clone())
                } else {
                    None
                }
            };

            done_bg.store(true, Ordering::Release);
            sync_done_bg.store(true, Ordering::Release);

            // 只有真正转入后台后才触发完成回调（同步期就跑完的不重复唤醒）
            if backgrounded_bg.load(Ordering::Acquire)
                && let Some(sum) = updated_summary
            {
                let tail = read_log_tail(&log_bg, 50, 6000);
                let hook = hook_ref.lock().unwrap_or_else(|e| e.into_inner()).clone();
                if let Some(cb) = hook {
                    cb(sum, tail, was_killed);
                }
            }
        });

        // 同步等待窗口：快速命令直接当场返回，不进后台
        let wait = Duration::from_millis(req.wait_ms.clamp(200, 10_000));
        let deadline = Instant::now() + wait;
        while Instant::now() < deadline {
            if sync_done.load(Ordering::Acquire) {
                let (code, dur) = {
                    let map = self.tasks.lock().unwrap_or_else(|e| e.into_inner());
                    map.get(&id)
                        .map(|h| (h.summary.exit_code.unwrap_or(0), h.summary.duration_ms))
                        .unwrap_or((0, started_instant.elapsed().as_millis() as u64))
                };
                // 同步跑完的命令从后台任务列表移除，避免污染「运行中/后台任务」视图
                {
                    let mut map = self.tasks.lock().unwrap_or_else(|e| e.into_inner());
                    map.remove(&id);
                    let mut ord = self.order.lock().unwrap_or_else(|e| e.into_inner());
                    ord.retain(|x| x != &id);
                }
                let output = read_log_tail(&log_path, 400, 32_000);
                let _ = fs::remove_file(&log_path);
                return Ok(BgSpawnOutcome::Finished {
                    exit_code: code,
                    duration_ms: dur,
                    output,
                });
            }
            std::thread::sleep(Duration::from_millis(50));
        }

        // 超出等待窗口 → 正式转后台！
        backgrounded.store(true, Ordering::Release);
        // 竞态兜底：如果恰好在 store 前一瞬间结束了，补发一次完成回调
        if done.load(Ordering::Acquire)
            && let Some(sum) = self.status(&id)
        {
            let tail = read_log_tail(&log_path, 50, 6000);
            let hook = self
                .on_finish
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            if let Some(cb) = hook {
                cb(sum, tail, killed.load(Ordering::Acquire));
            }
        }

        let cur = self.status(&id).unwrap_or(summary);
        let initial_output = read_log_tail(&log_path, 20, 2000);
        Ok(BgSpawnOutcome::Running {
            summary: Box::new(cur),
            initial_output,
        })
    }

    pub fn list(&self, session_id: Option<&str>) -> Vec<BgTaskSummary> {
        let map = self.tasks.lock().unwrap_or_else(|e| e.into_inner());
        let ord = self.order.lock().unwrap_or_else(|e| e.into_inner());
        let mut out = Vec::new();
        for id in ord.iter().rev() {
            if let Some(h) = map.get(id) {
                if let Some(sid) = session_id
                    && !sid.is_empty()
                    && h.summary.session_id != sid
                {
                    continue;
                }
                let mut s = h.summary.clone();
                if s.status == "running" {
                    s.duration_ms = h.started_instant.elapsed().as_millis() as u64;
                }
                out.push(s);
            }
        }
        out
    }

    pub fn status(&self, id: &str) -> Option<BgTaskSummary> {
        let map = self.tasks.lock().unwrap_or_else(|e| e.into_inner());
        map.get(id).map(|h| {
            let mut s = h.summary.clone();
            if s.status == "running" {
                s.duration_ms = h.started_instant.elapsed().as_millis() as u64;
            }
            s
        })
    }

    pub fn read_logs(
        &self,
        id: &str,
        tail_lines: usize,
    ) -> Result<(BgTaskSummary, String), String> {
        let sum = self
            .status(id)
            .ok_or_else(|| format!("未找到后台任务: {id}"))?;
        let text = read_log_tail(Path::new(&sum.log_path), tail_lines.clamp(1, 500), 16_000);
        Ok((sum, text))
    }

    pub fn kill(&self, id: &str) -> Result<BgTaskSummary, String> {
        let (killer_opt, killed_flag) = {
            let map = self.tasks.lock().unwrap_or_else(|e| e.into_inner());
            let Some(h) = map.get(id) else {
                return Err(format!("未找到后台任务: {id}"));
            };
            h.killed.store(true, Ordering::Release);
            let f = h.killer.lock().unwrap_or_else(|e| e.into_inner()).take();
            (f, h.killed.clone())
        };
        let _ = killed_flag;
        if let Some(f) = killer_opt {
            f();
        }
        // 等看守线程短暂收敛状态
        for _ in 0..10 {
            if let Some(s) = self.status(id)
                && s.status != "running"
            {
                return Ok(s);
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        self.status(id)
            .ok_or_else(|| format!("未找到后台任务: {id}"))
    }

    pub fn kill_session(&self, session_id: &str) -> usize {
        let running_ids: Vec<String> = self
            .list(Some(session_id))
            .into_iter()
            .filter(|s| s.status == "running")
            .map(|s| s.id)
            .collect();
        let mut n = 0;
        for id in running_ids {
            if self.kill(&id).is_ok() {
                n += 1;
            }
        }
        n
    }

    pub fn kill_all(&self) {
        let running_ids: Vec<String> = self
            .list(None)
            .into_iter()
            .filter(|s| s.status == "running")
            .map(|s| s.id)
            .collect();
        for id in running_ids {
            let _ = self.kill(&id);
        }
    }
}

fn pipe_to_file<R: std::io::Read>(reader: R, writer: &Arc<Mutex<File>>) {
    let mut br = BufReader::new(reader);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match br.read_until(b'\n', &mut buf) {
            Ok(0) => break,
            Ok(_) => {
                if let Ok(mut f) = writer.lock() {
                    let _ = f.write_all(&buf);
                    let _ = f.flush();
                }
            }
            Err(_) => break,
        }
    }
}

fn build_command(req: &BgSpawnReq) -> Command {
    #[cfg(windows)]
    {
        match req.shell_kind.as_str() {
            "powershell" | "pwsh" | "ps" => {
                let ps = crate::sandbox::system_powershell();
                let encoded = crate::tools::encode_powershell_command(&req.command);
                let mut c = Command::new(ps);
                c.args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-EncodedCommand",
                    &encoded,
                ]);
                c
            }
            _ => {
                let cmd_exe = crate::sandbox::system_cmd();
                let mut c = Command::new(cmd_exe);
                c.args(["/C", &req.command]);
                c
            }
        }
    }
    #[cfg(not(windows))]
    {
        let sh = if Path::new("/bin/bash").exists() {
            "/bin/bash"
        } else {
            "/bin/sh"
        };
        let mut c = Command::new(sh);
        c.args(["-c", &req.command]);
        c
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_limits() -> SandboxLimits {
        SandboxLimits {
            timeout_ms: 30_000,
            memory_mb: 0,
            active_processes: 0,
            cpu_percent: 0,
        }
    }

    #[test]
    fn fast_command_finishes_synchronously() {
        let tmp = std::env::temp_dir().join(format!("pawch-bg-fast-{}", std::process::id()));
        let mgr = BgTaskManager::new(tmp.clone());
        let outcome = mgr
            .spawn_and_wait(BgSpawnReq {
                session_id: "s1".into(),
                workspace: std::env::temp_dir(),
                command: "echo hello-bg".into(),
                shell_kind: "cmd".into(),
                label: "echo".into(),
                is_daemon: false,
                wait_ms: 5000,
                max_duration_secs: 30,
                limits: test_limits(),
                branch_epoch: 0,
            })
            .expect("spawn ok");
        match outcome {
            BgSpawnOutcome::Finished {
                exit_code, output, ..
            } => {
                assert_eq!(exit_code, 0);
                assert!(output.contains("hello-bg"), "{output}");
            }
            other => panic!("expected Finished, got {other:?}"),
        }
        assert!(mgr.list(Some("s1")).is_empty());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn slow_command_backgrounds_and_fires_finish_hook() {
        let tmp = std::env::temp_dir().join(format!("pawch-bg-slow-{}", std::process::id()));
        let mgr = BgTaskManager::new(tmp.clone());
        let fired = Arc::new(Mutex::new(None::<(BgTaskSummary, String, bool)>));
        let fired_c = fired.clone();
        mgr.set_finish_hook(Arc::new(move |sum, tail, killed| {
            *fired_c.lock().unwrap() = Some((sum, tail, killed));
        }));

        #[cfg(windows)]
        let cmd = "Start-Sleep -Milliseconds 900; Write-Output 'done-wake'".to_string();
        #[cfg(not(windows))]
        let cmd = "sleep 0.9; echo done-wake".to_string();

        let outcome = mgr
            .spawn_and_wait(BgSpawnReq {
                session_id: "s2".into(),
                workspace: std::env::temp_dir(),
                command: cmd,
                shell_kind: "powershell".into(),
                label: "慢任务".into(),
                is_daemon: false,
                wait_ms: 250,
                max_duration_secs: 30,
                limits: test_limits(),
                branch_epoch: 0,
            })
            .expect("spawn ok");

        let id = match outcome {
            BgSpawnOutcome::Running { summary, .. } => {
                assert_eq!(summary.status, "running");
                summary.id
            }
            other => panic!("expected Running, got {other:?}"),
        };

        // 等待看守线程自然结束并触发回调
        for _ in 0..60 {
            if fired.lock().unwrap().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let (sum, tail, killed) = fired
            .lock()
            .unwrap()
            .clone()
            .expect("finish hook should fire");
        assert_eq!(sum.id, id);
        assert_eq!(sum.status, "exited");
        assert_eq!(sum.exit_code, Some(0));
        assert!(!killed);
        assert!(tail.contains("done-wake"), "{tail}");
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn kill_terminates_running_task_and_suppresses_wakeup() {
        let tmp = std::env::temp_dir().join(format!("pawch-bg-kill-{}", std::process::id()));
        let mgr = BgTaskManager::new(tmp.clone());
        let fired = Arc::new(Mutex::new(None::<bool>));
        let fired_c = fired.clone();
        mgr.set_finish_hook(Arc::new(move |_sum, _tail, killed| {
            *fired_c.lock().unwrap() = Some(killed);
        }));

        #[cfg(windows)]
        let cmd = "Start-Sleep -Seconds 30".to_string();
        #[cfg(not(windows))]
        let cmd = "sleep 30".to_string();

        let outcome = mgr
            .spawn_and_wait(BgSpawnReq {
                session_id: "s3".into(),
                workspace: std::env::temp_dir(),
                command: cmd,
                shell_kind: "powershell".into(),
                label: "长睡眠".into(),
                is_daemon: true,
                wait_ms: 250,
                max_duration_secs: 0,
                limits: test_limits(),
                branch_epoch: 0,
            })
            .expect("spawn ok");
        let id = match outcome {
            BgSpawnOutcome::Running { summary, .. } => summary.id,
            other => panic!("expected Running, got {other:?}"),
        };

        let killed_sum = mgr.kill(&id).expect("kill ok");
        assert_eq!(killed_sum.status, "killed");
        for _ in 0..20 {
            if fired.lock().unwrap().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(*fired.lock().unwrap(), Some(true));
        let _ = fs::remove_dir_all(&tmp);
    }
}
