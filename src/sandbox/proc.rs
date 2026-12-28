//! 进程拉起与收割
//!
//! 流程：受限 token + Job 就绪 → CreateProcessAsUserW(CREATE_SUSPENDED) → AssignProcessToJobObject
//! → ResumeThread（挂起期入 Job，竞态窗口为零）→ 匿名管道收 stdout/stderr → 超时整树击杀。
//! 环境不继承父进程：只注入白名单最小集（SystemRoot/COMSPEC/PATH/TEMP…），密钥永不进子进程。
//! 同步阻塞实现：工具层接入时用 tokio::task::spawn_blocking 包裹。

use std::{
    ffi::c_void,
    mem::{self, size_of, size_of_val},
    path::{Path, PathBuf},
    ptr,
    thread::{self, JoinHandle},
};

use windows_sys::Win32::{
    Foundation::{
        CloseHandle, GENERIC_READ, GetLastError, HANDLE, HANDLE_FLAG_INHERIT, SetHandleInformation,
    },
    Security::SECURITY_ATTRIBUTES,
    Storage::FileSystem::{
        CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, ReadFile,
    },
    System::{
        Pipes::CreatePipe,
        SystemInformation::GetSystemDirectoryW,
        Threading::{
            CREATE_NO_WINDOW, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, CreateProcessAsUserW,
            CreateProcessW, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT,
            GetExitCodeProcess, InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST,
            PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES,
            PROCESS_INFORMATION, ResumeThread, STARTF_USESHOWWINDOW, STARTF_USESTDHANDLES,
            STARTUPINFOEXW, TerminateProcess, UpdateProcThreadAttribute, WaitForSingleObject,
        },
    },
};

use anyhow::{anyhow, bail};
use std::sync::{Mutex, OnceLock};

use super::{SandboxOutput, SandboxSpec, job::JobGuard, token};
use crate::observability::{self, EventType};

use serde_json::json;

const WAIT_OBJECT_0: u32 = 0;

/// RAII 句柄守卫：Drop 即 CloseHandle（审计 08：错误路径不再手动逐个补关——
/// 每加一个早退分支就漏一个，泄漏就是这么来的）。成功路径用 [`HandleGuard::release`]
/// 交出所有权；0 / -1（INVALID_HANDLE_VALUE）视为无效句柄不关。
struct HandleGuard(HANDLE);

impl HandleGuard {
    fn get(&self) -> HANDLE {
        self.0
    }

    fn release(self) -> HANDLE {
        let h = self.0;
        std::mem::forget(self);
        h
    }
}

impl Drop for HandleGuard {
    fn drop(&mut self) {
        if self.0 != 0 && self.0 != -1 {
            // SAFETY: self.0 是系统 API 返回的句柄，0 与 -1（INVALID_HANDLE_VALUE）已排除，
            // 非无效句柄才关闭；成功路径用 release 交出所有权，本 Drop 只执行一次。
            unsafe { CloseHandle(self.0) };
        }
    }
}

/// 进程启动属性列表（RAII；DeleteProcThreadAttributeList 在 Drop 里）。
/// 缓冲按 usize 分配，满足 PROC_THREAD_ATTRIBUTE_LIST 的对齐要求。
struct AttrList {
    // 直接持有缓冲：属性列表只在 CreateProcess 返回前有效，Drop 顺序保证先删列表再放缓冲
    _buf: Vec<usize>,
    ptr: LPPROC_THREAD_ATTRIBUTE_LIST,
}

impl AttrList {
    fn new(entries: u32) -> anyhow::Result<Self> {
        let mut size = 0usize;
        // SAFETY: 第一次调用只探测所需大小（NULL 列表是文档允许的探测方式）；
        // size 是本帧有效 usize。
        unsafe {
            let _ = InitializeProcThreadAttributeList(ptr::null_mut(), entries, 0, &mut size);
        }
        if size == 0 {
            bail!("InitializeProcThreadAttributeList 探测大小失败");
        }
        let mut buf = vec![0usize; size.div_ceil(size_of::<usize>())];
        let ptr = buf.as_mut_ptr() as LPPROC_THREAD_ATTRIBUTE_LIST;
        // SAFETY: ptr 指向 buf 起始、容量 ≥ size（按 usize 向上取整）；entries 与分配一致。
        if unsafe { InitializeProcThreadAttributeList(ptr, entries, 0, &mut size) } == 0 {
            bail!("InitializeProcThreadAttributeList 失败");
        }
        Ok(Self { _buf: buf, ptr })
    }

    /// 只允许子进程继承 handles 里的句柄。默认语义（bInheritHandles=1 且不带本属性）
    /// 是继承父进程**全部**可继承句柄：并发 spawn 时 A 子进程会拿到 B 子进程的管道
    /// 写端，B 退出后 A 还攥着写端 → 读端永远等不到 EOF，命令表现为卡死/假超时
    /// （2026-12-01 审计 C2）。
    fn only_inherit(&self, handles: &[HANDLE]) -> anyhow::Result<()> {
        // SAFETY: self.ptr 是已初始化且存活到 CreateProcess 的属性列表；handles 是本帧
        // 有效切片，API 按 cbSize 读取句柄数组（值会被复制进属性列表）。
        if unsafe {
            UpdateProcThreadAttribute(
                self.ptr,
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                handles.as_ptr() as *const c_void,
                size_of_val(handles),
                ptr::null_mut(),
                ptr::null(),
            )
        } == 0
        {
            bail!("UpdateProcThreadAttribute(HANDLE_LIST) 失败");
        }
        Ok(())
    }
}

impl Drop for AttrList {
    fn drop(&mut self) {
        // SAFETY: ptr 由 InitializeProcThreadAttributeList 初始化成功且只删这一次。
        unsafe { DeleteProcThreadAttributeList(self.ptr) };
    }
}

/// 追加进沙箱子进程 PATH 的额外目录（如 git 所在目录：父进程 PATH 没有它时，
/// 工具层发现 git.exe 后在此登记，shell 里按名字调 git / git 内部 helper 才可用）。
fn extra_path_dirs() -> &'static Mutex<Vec<PathBuf>> {
    static EXTRA: OnceLock<Mutex<Vec<PathBuf>>> = OnceLock::new();
    EXTRA.get_or_init(|| Mutex::new(Vec::new()))
}

/// 登记一个要追加进沙箱 PATH 的目录（去重；目录不存在则忽略）。
pub fn register_path_dir(dir: &Path) {
    if !dir.is_dir() {
        return;
    }
    let mut guard = match extra_path_dirs().lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    if !guard.iter().any(|p| p == dir) {
        guard.push(dir.to_path_buf());
    }
}

/// 子进程环境白名单（探针与 /api/sandbox/selftest 共用；PROMPT 是 cmd 启动时自注入的）。
pub(crate) const SANDBOX_ENV_VARS: &[&str] = &[
    "APPDATA",
    "COMPUTERNAME",
    "COMSPEC",
    "HOMEDRIVE",
    "HOMEPATH",
    "LOCALAPPDATA",
    "NUMBER_OF_PROCESSORS",
    "PATH",
    "PATHEXT",
    "PROCESSOR_ARCHITECTURE",
    "PROMPT",
    "SystemRoot",
    "TEMP",
    "TMP",
    "USERPROFILE",
    "windir",
];

/// 单流输出上限：超出部分只丢弃不累积（防一条 `yes` 撑爆内存；上下文截断是上下文工程的事）。
const MAX_CAPTURE_BYTES: usize = 2 * 1024 * 1024;

/// Windows 系统目录（一般为 C:\Windows\System32）。
pub(crate) fn system_dir() -> PathBuf {
    let mut buf = [0u16; 512];
    // SAFETY: buf 是栈上 [u16; 512]，容量 512 如实传入；GetSystemDirectoryW 最多写 512 个
    // UTF-16 单元（含 NUL），返回 0 或 ≥512 时走回退分支，不按返回值越界切片。
    let n = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), 512) };
    if n == 0 || n as usize >= 512 {
        return PathBuf::from("C:\\Windows\\System32");
    }
    PathBuf::from(String::from_utf16_lossy(&buf[..n as usize]))
}

/// 拉起进程。失败即无进程可谈（句柄全部就地回收）。
/// restricted=true：受限 token + 白名单环境（权限笼）；false：完整用户 token + 继承父环境（本机直跑）。
/// 两种模式都保留 Job 生命周期保险丝（kill-on-close、超时整树击杀）。
pub(crate) fn spawn(spec: &SandboxSpec) -> anyhow::Result<SandboxChild> {
    // 019：AppContainer 模式——LowBox token 由 SECURITY_CAPABILITIES 启动属性创建
    if spec.appcontainer {
        return spawn_appcontainer_impl(spec);
    }
    let token = if spec.restricted {
        token::create_restricted_token()?
    } else {
        token::full_token()?
    };
    let job = JobGuard::new(&spec.limits, spec.restricted)?;

    if !spec.working_dir.exists() {
        bail!("工作目录不存在: {}", spec.working_dir.display());
    }

    unsafe {
        // SAFETY: 块内指针都指向本帧仍存活的对象：sa 是栈上 SECURITY_ATTRIBUTES（nLength
        // 已填对）；create_pipe 输出句柄由 HandleGuard 管理；wide() 产生的 Vec<u16> 在
        // CreateProcessAsUserW 期间未释放；cmd_line 以 mut 传入（API 可能临时改写）；
        // si/pi 为 mem::zeroed 的 POD 且 cb 已填。失败路径句柄全部由 HandleGuard 回收。
        // stdout/stderr 匿名管道；父端读句柄禁继承，子端拿写句柄
        let sa = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: ptr::null_mut(),
            bInheritHandle: 1,
        };
        let (out_r, out_w) = create_pipe(&sa)?;
        let (out_r, out_w) = (HandleGuard(out_r), HandleGuard(out_w));
        let (err_r, err_w) = create_pipe(&sa)?;
        let (err_r, err_w) = (HandleGuard(err_r), HandleGuard(err_w));
        SetHandleInformation(out_r.get(), HANDLE_FLAG_INHERIT, 0);
        SetHandleInformation(err_r.get(), HANDLE_FLAG_INHERIT, 0);

        // stdin 指向 NUL：不给交互输入，读它永远是 EOF
        let nul = HandleGuard(CreateFileW(
            wide("NUL").as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            &sa,
            OPEN_EXISTING,
            0,
            0, // hTemplateFile
        ));
        if nul.get() == 0 || nul.get() == -1 {
            return Err(anyhow!("打开 NUL 失败: {}", GetLastError()));
        }
        // 只继承 stdin/stdout/stderr 三个句柄（审计 C2：默认会继承全部可继承句柄）
        let handles = [nul.get(), out_w.get(), err_w.get()];
        let attrs = AttrList::new(1)?;
        attrs.only_inherit(&handles)?;
        let mut six: STARTUPINFOEXW = mem::zeroed();
        six.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        six.StartupInfo.dwFlags = STARTF_USESTDHANDLES | STARTF_USESHOWWINDOW;
        six.StartupInfo.wShowWindow = 0; // SW_HIDE：隐藏窗口但不走 CREATE_NO_WINDOW
        six.StartupInfo.hStdInput = nul.get();
        six.StartupInfo.hStdOutput = out_w.get();
        six.StartupInfo.hStdError = err_w.get();
        six.lpAttributeList = attrs.ptr;

        let app = wide(
            spec.application
                .to_str()
                .ok_or_else(|| anyhow!("application 路径非 UTF-8"))?,
        );
        // CreateProcess 可能临时改写命令行缓冲，故给 mut
        let mut cmd_line = wide(&spec.command_line);
        let cwd = wide(
            spec.working_dir
                .to_str()
                .ok_or_else(|| anyhow!("working_dir 非 UTF-8"))?,
        );
        // 受限模式注入白名单环境；本机直跑传 NULL 继承父进程完整环境
        let env = if spec.restricted {
            build_env_block()
        } else {
            Vec::new()
        };

        // Win10 / Windows Server 下受限 token（带 SidsToRestrict 白名单）叠加 CREATE_NO_WINDOW
        // 会导致无窗口 conhost.exe 初始化失败，cmd.exe 在 DllMain 阶段直接 exit 0xC0000142
        // （GitHub Windows runner 16 组矩阵实锤：仅去掉 CREATE_NO_WINDOW 即恢复 exit=0）。
        // 受限模式改用上面的 STARTF_USESHOWWINDOW + SW_HIDE(0) 隐藏窗口。
        let mut creation_flags =
            EXTENDED_STARTUPINFO_PRESENT | CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT;
        if !spec.restricted {
            creation_flags |= CREATE_NO_WINDOW;
        }
        let mut pi: PROCESS_INFORMATION = mem::zeroed();
        if CreateProcessAsUserW(
            token.handle(),
            app.as_ptr(),
            cmd_line.as_mut_ptr(),
            ptr::null(),
            ptr::null(),
            1, // bInheritHandles=1 但配合 HANDLE_LIST，只继承上面列出的三个句柄
            creation_flags,
            if spec.restricted {
                env.as_ptr() as *const c_void
            } else {
                ptr::null()
            },
            cwd.as_ptr(),
            &six.StartupInfo,
            &mut pi,
        ) == 0
        {
            // 全部句柄由 HandleGuard 就地回收（审计 08：原实现漏关 out_w/err_w/nul）
            let e = GetLastError();
            return Err(anyhow!(
                "CreateProcessAsUserW 失败: {e}（检查 exe 是否存在/可执行）"
            ));
        }
        // 父端这几份用完即关：子进程持有自己的继承副本，管道才能正常 EOF
        drop(out_w);
        drop(err_w);
        drop(nul);

        let proc_h = HandleGuard(pi.hProcess);
        let thread_h = HandleGuard(pi.hThread);
        if let Err(e) = job.assign(proc_h.get()) {
            // 进程还挂着起没入 Job，JobGuard 的 kill-on-close 兜不到它：
            // 不显式击杀就是一颗永久挂起的僵尸进程（审计 08）
            TerminateProcess(proc_h.get(), 1);
            return Err(e);
        }
        ResumeThread(thread_h.get());
        drop(thread_h); // 主线程句柄用完即关

        let readers = (spawn_reader(out_r.release()), spawn_reader(err_r.release()));

        observability::event(
            EventType::State,
            json!({
                "kind": "sandbox.spawn",
                "pid": pi.dwProcessId,
                "app": spec.application.display().to_string(),
                "working_dir": spec.working_dir.display().to_string(),
                "restricted": spec.restricted,
                "timeout_ms": spec.limits.timeout_ms,
                "memory_mb": spec.limits.memory_mb,
                "active_processes": spec.limits.active_processes,
            }),
        );

        Ok(SandboxChild {
            job,
            process: proc_h.release(),
            pid: pi.dwProcessId,
            readers: Some(readers),
            closed: false,
            cancel: spec.cancel.clone(),
        })
    }
}

/// AppContainer 模式 spawn（019）：profile/SID/ACE → STARTUPINFOEX(SECURITY_CAPABILITIES)
/// → CreateProcessW（挂起）→ Job → Resume。管道/Job/读取线程与 restricted 模式共用。
/// 白名单环境照用（AppContainer 不继承父环境）；默认断网（能力 SID 白名单空）。
fn spawn_appcontainer_impl(spec: &SandboxSpec) -> anyhow::Result<SandboxChild> {
    use super::appcontainer;
    use windows_sys::Win32::Security::{SECURITY_CAPABILITIES, SID_AND_ATTRIBUTES};

    unsafe {
        // SAFETY: 属性列表由 AttrList RAII 管理（探测大小→分配→初始化→Drop 删除）；
        // SECURITY_CAPABILITIES 与 sid_guard 内的 SID 在本帧存活到 CreateProcessW 返回；
        // HANDLE_LIST 指向本帧 handles 数组；其余指针（wide() 缓冲、STARTUPINFOEXW、
        // PROCESS_INFORMATION）同样为本帧 POD/未释放内存，句柄由 HandleGuard 回收。
        // 1) profile + 派生 SID（按工作区独立 profile；allow_network 决定是否带能力）
        // 锁守卫要活到本函数返回（= CreateProcessW 之后）：并发重建的 delete→create
        // 窗口不能撞上另一条 spawn 的 CreateProcess（2026-12-01 审计 C4）。
        let (sid_guard, _profile_guard) =
            appcontainer::ensure_sid(&spec.working_dir, spec.allow_network)
                .map_err(|e| anyhow!("AppContainer profile 失败: {e}"))?;
        // 2) 工作区目录 ACE（AppContainer 默认对任意目录无权限；失败仅告警不阻断）
        if let Some(sid_str) = appcontainer::sid_to_string(sid_guard.sid)
            && let Err(e) = appcontainer::grant_dir_access(&spec.working_dir, &sid_str)
        {
            observability::event(
                EventType::State,
                json!({ "kind": "sandbox.appcontainer.warn", "message": e }),
            );
        }

        // 3) 管道骨架（与 restricted 模式一致）
        let job = JobGuard::new(&spec.limits, true)?;
        if !spec.working_dir.exists() {
            bail!("工作目录不存在: {}", spec.working_dir.display());
        }
        let sa = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: ptr::null_mut(),
            bInheritHandle: 1,
        };
        let (out_r, out_w) = create_pipe(&sa)?;
        let (out_r, out_w) = (HandleGuard(out_r), HandleGuard(out_w));
        let (err_r, err_w) = create_pipe(&sa)?;
        let (err_r, err_w) = (HandleGuard(err_r), HandleGuard(err_w));
        SetHandleInformation(out_r.get(), HANDLE_FLAG_INHERIT, 0);
        SetHandleInformation(err_r.get(), HANDLE_FLAG_INHERIT, 0);
        let nul = HandleGuard(CreateFileW(
            wide("NUL").as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            &sa,
            OPEN_EXISTING,
            0,
            0,
        ));
        if nul.get() == 0 || nul.get() == -1 {
            return Err(anyhow!("打开 NUL 失败: {}", GetLastError()));
        }

        // 4) 属性列表：SECURITY_CAPABILITIES（+ 可选联网能力）+ 只继承三个标准句柄
        //    （审计 C2：默认会继承父进程全部可继承句柄，并发 spawn 互拿管道写端）
        let mut sec_caps: SECURITY_CAPABILITIES = mem::zeroed();
        sec_caps.AppContainerSid = sid_guard.sid;
        // 网络能力必须挂进进程 token 的 SECURITY_CAPABILITIES：profile 上声明了
        // 也不等于进程拿到（Capabilities 为空 = 断网，2026-12-01 审计 C1）。
        // guard 活到 CreateProcess 之后，SID 内存才不会被提前释放。
        let cap_guard = appcontainer::process_capability(spec.allow_network);
        let mut cap_attr: SID_AND_ATTRIBUTES = mem::zeroed();
        if let Some(g) = &cap_guard {
            cap_attr.Sid = g.0;
            // 能力必须带 SE_GROUP_ENABLED 才算「启用」：属性 0 时 SID 虽在 token 里，
            // 但网络能力不生效（2026-12-01 审计 C1）。
            cap_attr.Attributes = appcontainer::SE_GROUP_ENABLED;
            sec_caps.Capabilities = &mut cap_attr;
            sec_caps.CapabilityCount = 1;
        }
        let handles = [nul.get(), out_w.get(), err_w.get()];
        let attrs = AttrList::new(2)?;
        if UpdateProcThreadAttribute(
            attrs.ptr,
            0,
            PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES as usize,
            &mut sec_caps as *mut SECURITY_CAPABILITIES as *const c_void,
            size_of::<SECURITY_CAPABILITIES>(),
            ptr::null_mut(),
            ptr::null(),
        ) == 0
        {
            bail!("UpdateProcThreadAttribute(SECURITY_CAPABILITIES) 失败");
        }
        attrs.only_inherit(&handles)?;

        // 5) STARTUPINFOEXW + CreateProcessW（AppContainer 走 W 版 + 扩展属性）
        let mut six: STARTUPINFOEXW = mem::zeroed();
        six.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        six.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        six.StartupInfo.hStdInput = nul.get();
        six.StartupInfo.hStdOutput = out_w.get();
        six.StartupInfo.hStdError = err_w.get();
        six.lpAttributeList = attrs.ptr;

        let app = wide(
            spec.application
                .to_str()
                .ok_or_else(|| anyhow!("application 路径非 UTF-8"))?,
        );
        let mut cmd_line = wide(&spec.command_line);
        let cwd = wide(
            spec.working_dir
                .to_str()
                .ok_or_else(|| anyhow!("working_dir 非 UTF-8"))?,
        );
        let env = build_env_block();

        let mut pi: PROCESS_INFORMATION = mem::zeroed();
        if CreateProcessW(
            app.as_ptr(),
            cmd_line.as_mut_ptr(),
            ptr::null(),
            ptr::null(),
            1,
            EXTENDED_STARTUPINFO_PRESENT
                | CREATE_SUSPENDED
                | CREATE_NO_WINDOW
                | CREATE_UNICODE_ENVIRONMENT,
            env.as_ptr() as *const c_void,
            cwd.as_ptr(),
            &six.StartupInfo,
            &mut pi,
        ) == 0
        {
            // 句柄由 HandleGuard 就地回收（审计 08：原实现漏关 out_w/err_w）
            let e = GetLastError();
            return Err(anyhow!(
                "AppContainer CreateProcessW 失败: {e}（LowBox 下进程可能初始化失败，可切回 mode=restricted）"
            ));
        }
        // 父端这几份用完即关：子进程持有自己的继承副本，管道才能正常 EOF
        drop(out_w);
        drop(err_w);
        drop(nul);

        let proc_h = HandleGuard(pi.hProcess);
        let thread_h = HandleGuard(pi.hThread);
        if let Err(e) = job.assign(proc_h.get()) {
            // 进程还挂着起没入 Job，JobGuard 的 kill-on-close 兜不到它：
            // 不显式击杀就是一颗永久挂起的僵尸进程（审计 08，AppContainer 分支同款）
            TerminateProcess(proc_h.get(), 1);
            return Err(e);
        }
        ResumeThread(thread_h.get());
        drop(thread_h); // 主线程句柄用完即关

        let readers = (spawn_reader(out_r.release()), spawn_reader(err_r.release()));

        observability::event(
            EventType::State,
            json!({
                "kind": "sandbox.spawn",
                "pid": pi.dwProcessId,
                "app": spec.application.display().to_string(),
                "working_dir": spec.working_dir.display().to_string(),
                "appcontainer": true,
                "allow_network": spec.allow_network,
                "restricted": true,
                "timeout_ms": spec.limits.timeout_ms,
                "memory_mb": spec.limits.memory_mb,
                "active_processes": spec.limits.active_processes,
            }),
        );

        Ok(SandboxChild {
            job,
            process: proc_h.release(),
            pid: pi.dwProcessId,
            readers: Some(readers),
            closed: false,
            cancel: spec.cancel.clone(),
        })
    }
}

/// 受限进程树句柄：Drop 必团灭（哪怕没等结果直接丢）。
pub struct SandboxChild {
    job: JobGuard,
    process: HANDLE,
    pid: u32,
    readers: Option<(JoinHandle<String>, JoinHandle<String>)>,
    closed: bool,
    /// 停止信号：wait 期间轮询，置位立即整树击杀（不再干等超时）
    cancel: Option<std::sync::Arc<crate::core::cancel::CancelFlag>>,
}

impl SandboxChild {
    /// 等待退出；timeout_ms 到点或用户点「停止」置位时整树击杀。消费自身，句柄就地关闭。
    /// 分片等待（200ms）才能在超时前响应取消——原来一次 WaitForSingleObject 等到头，
    /// 停止后子进程会继续跑到沙箱超时（2026-11-02 审计）。
    pub fn wait(mut self, timeout_ms: u32) -> anyhow::Result<SandboxOutput> {
        let (exit_code, timed_out, cancelled) = unsafe {
            // SAFETY: self.process 是 CreateProcessAsUserW/CreateProcessW 返回且由
            // SandboxChild 独占的有效进程句柄；&mut code 是本帧有效 u32，WaitForSingleObject/
            // GetExitCodeProcess 只在该句柄存活期间调用；击杀后等待 10s 再读退出码。
            let started = std::time::Instant::now();
            let mut code = 0u32;
            let mut timed_out = false;
            let mut cancelled = false;
            loop {
                let elapsed = started.elapsed().as_millis() as u32;
                if elapsed >= timeout_ms {
                    timed_out = true;
                    break;
                }
                if self.cancel.as_ref().is_some_and(|c| c.is_set()) {
                    cancelled = true;
                    break;
                }
                let slice = (timeout_ms - elapsed).min(200);
                if WaitForSingleObject(self.process, slice) == WAIT_OBJECT_0 {
                    GetExitCodeProcess(self.process, &mut code);
                    break;
                }
            }
            if timed_out || cancelled {
                self.job.terminate();
                WaitForSingleObject(self.process, 10_000);
                GetExitCodeProcess(self.process, &mut code);
            }
            (Some(code), timed_out, cancelled)
        };
        let (stdout, stderr) = self.join_readers_bounded();
        self.close_handles();
        observability::event(
            EventType::State,
            json!({
                "kind": "sandbox.exit",
                "pid": self.pid,
                "exit_code": exit_code,
                "timed_out": timed_out,
                "cancelled": cancelled,
                "stdout_chars": stdout.chars().count(),
                "stderr_chars": stderr.chars().count(),
            }),
        );
        Ok(SandboxOutput {
            exit_code,
            timed_out,
            cancelled,
            stdout,
            stderr,
        })
    }

    /// 收割读管道线程。主进程退出后写端可能仍被残留孙进程握着（EOF 不来），
    /// 有限等待后整树击杀兜底——绝不无限等，这是「工具结束后卡死」的防线上。
    fn join_readers_bounded(&mut self) -> (String, String) {
        use std::time::{Duration, Instant};
        let Some((so, se)) = self.readers.take() else {
            return (String::new(), String::new());
        };
        let deadline = Instant::now() + Duration::from_secs(3);
        while (!so.is_finished() || !se.is_finished()) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(50));
        }
        if !so.is_finished() || !se.is_finished() {
            self.job.terminate();
        }
        (so.join().unwrap_or_default(), se.join().unwrap_or_default())
    }

    fn join_readers(&mut self) -> (String, String) {
        self.join_readers_bounded()
    }

    fn close_handles(&mut self) {
        if !self.closed {
            self.closed = true;
            // SAFETY: self.process 是构造时取得、尚未关闭的有效进程句柄（closed 标志保证
            // 只关一次）；关闭后立即置 0，后续不再使用。
            unsafe { CloseHandle(self.process) };
            self.process = 0;
        }
    }
}

impl Drop for SandboxChild {
    fn drop(&mut self) {
        if !self.closed {
            // 没等完就丢：整树击杀再回收，读管道线程随 EOF 自然退出
            self.job.terminate();
            // SAFETY: 未 closed 时 self.process 仍是有效进程句柄；5s 有界等待后无论结果
            // 如何都由 close_handles 关闭，不会在关闭后再次使用。
            unsafe { WaitForSingleObject(self.process, 5_000) };
            let _ = self.join_readers();
            self.close_handles();
        }
    }
}

/// 独立线程读管道到 EOF（child 退出/被杀后写端关闭）；超限部分丢弃不累积。
fn spawn_reader(handle: HANDLE) -> JoinHandle<String> {
    thread::spawn(move || unsafe {
        // SAFETY: handle 是 CreatePipe 的读端且由本线程独占（release 交出所有权）；
        // buf 是栈上 [u8; 8192]，长度如实传入；ReadFile 只在成功时经 got 报告写入字节数，
        // 按 got 切片不越界；末尾 CloseHandle 后不再使用该句柄。
        let mut out = Vec::new();
        let mut buf = [0u8; 8192];
        loop {
            let mut got = 0u32;
            if ReadFile(
                handle,
                buf.as_mut_ptr(),
                buf.len() as u32,
                &mut got,
                ptr::null_mut(),
            ) == 0
                || got == 0
            {
                break;
            }
            if out.len() < MAX_CAPTURE_BYTES {
                out.extend_from_slice(&buf[..got as usize]);
            }
        }
        CloseHandle(handle);
        decode_console_bytes(&out)
    })
}

const CP_ACP: u32 = 0;
const CP_OEMCP: u32 = 1;
const MB_ERR_INVALID_CHARS: u32 = 0x0000_0008;

#[link(name = "kernel32")]
// SAFETY: MultiByteToWideChar 是 Windows kernel32 标准导出函数，签名与 Win32 SDK 一致。
unsafe extern "system" {
    fn MultiByteToWideChar(
        code_page: u32,
        dw_flags: u32,
        lp_multi_byte_str: *const u8,
        cb_multi_byte: i32,
        lp_wide_char_str: *mut u16,
        cch_wide_char: i32,
    ) -> i32;
}

/// 按指定 Windows 代码页将多字节序列严格转为 UTF-8 String；存在非法字节序列时返回 None。
fn decode_with_codepage(bytes: &[u8], code_page: u32) -> Option<String> {
    if bytes.is_empty() {
        return Some(String::new());
    }
    let len = i32::try_from(bytes.len()).ok()?;
    // SAFETY: bytes 非空且长度不超过 i32::MAX；先探测所需 UTF-16 长度再按 exact 长度分配缓冲写入。
    unsafe {
        let needed = MultiByteToWideChar(
            code_page,
            MB_ERR_INVALID_CHARS,
            bytes.as_ptr(),
            len,
            ptr::null_mut(),
            0,
        );
        if needed <= 0 {
            return None;
        }
        let mut wide_buf = vec![0u16; needed as usize];
        let written = MultiByteToWideChar(
            code_page,
            MB_ERR_INVALID_CHARS,
            bytes.as_ptr(),
            len,
            wide_buf.as_mut_ptr(),
            needed,
        );
        if written <= 0 {
            return None;
        }
        String::from_utf16(&wide_buf[..written as usize]).ok()
    }
}

/// 解码 Windows 子进程管道输出：优先按 UTF-8 零拷贝校验；失败时依次回退系统 OEM 代码页
/// （中文 Windows 为 CP936/GBK，cmd.exe 与多数系统命令默认编码）和 ANSI 代码页，
/// 最后再兜底 `from_utf8_lossy`，避免中文系统报错全变 U+FFFD。
fn decode_console_bytes(bytes: &[u8]) -> String {
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.to_owned();
    }
    if let Some(s) = decode_with_codepage(bytes, CP_OEMCP) {
        return s;
    }
    if let Some(s) = decode_with_codepage(bytes, CP_ACP) {
        return s;
    }
    String::from_utf8_lossy(bytes).into_owned()
}

fn create_pipe(sa: &SECURITY_ATTRIBUTES) -> anyhow::Result<(HANDLE, HANDLE)> {
    let mut r: HANDLE = 0;
    let mut w: HANDLE = 0;
    unsafe {
        // SAFETY: &mut r/&mut w 是本帧有效 HANDLE 输出变量，sa 指向调用方传入且存活到调用
        // 返回的 SECURITY_ATTRIBUTES；CreatePipe 返回 0 时直接 bail，不读未初始化的句柄。
        if CreatePipe(&mut r, &mut w, sa, 0) == 0 {
            bail!("CreatePipe 失败: {}", GetLastError());
        }
    }
    Ok((r, w))
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 环境白名单块（不继承父环境，密钥进不来）：NAME=VALUE\0 … \0。
fn build_env_block() -> Vec<u16> {
    let sys_root = std::env::var("SystemRoot").unwrap_or_else(|_| {
        system_dir()
            .parent()
            .map(Path::display)
            .map(|p| p.to_string())
            .unwrap_or_else(|| "C:\\Windows".into())
    });
    let user_profile = std::env::var("USERPROFILE").unwrap_or_default();
    let temp = std::env::var("TEMP")
        .or_else(|_| std::env::var("TMP"))
        .unwrap_or_else(|_| std::env::temp_dir().display().to_string());
    let mut vars: Vec<(String, String)> = vec![
        ("SystemRoot".into(), sys_root.clone()),
        ("windir".into(), sys_root.clone()),
        ("COMSPEC".into(), format!("{sys_root}\\System32\\cmd.exe")),
        // cmd 启动会自注入 PROMPT；先占位，cmd 看到已存在就不覆盖
        ("PROMPT".into(), "$P$G".into()),
        (
            "PATH".into(),
            // shell/git 工具要能用用户装的工具链（git/cargo/node…），
            // PATH 不是密钥，继承父进程；父进程没有再退回系统目录集；
            // 工具层发现的外部工具目录（register_path_dir）追加在最后
            {
                let mut path = std::env::var("PATH").unwrap_or_else(|_| {
                    format!(
                        "{sys_root}\\System32;{sys_root};{sys_root}\\System32\\Wbem;{sys_root}\\System32\\WindowsPowerShell\\v1.0;{sys_root}\\System32\\downlevel"
                    )
                });
                if let Ok(guard) = extra_path_dirs().lock() {
                    for d in guard.iter() {
                        path.push(';');
                        path.push_str(&d.display().to_string());
                    }
                }
                path
            },
        ),
        (
            "PATHEXT".into(),
            ".COM;.EXE;.BAT;.CMD;.VBS;.JS;.WSF;.MSC".into(),
        ),
        (
            "NUMBER_OF_PROCESSORS".into(),
            std::env::var("NUMBER_OF_PROCESSORS").unwrap_or_else(|_| "1".into()),
        ),
        (
            "PROCESSOR_ARCHITECTURE".into(),
            std::env::var("PROCESSOR_ARCHITECTURE").unwrap_or_else(|_| "AMD64".into()),
        ),
        ("TEMP".into(), temp.clone()),
        ("TMP".into(), temp),
        (
            "COMPUTERNAME".into(),
            std::env::var("COMPUTERNAME").unwrap_or_else(|_| "localhost".into()),
        ),
    ];
    if !user_profile.is_empty() {
        vars.push(("USERPROFILE".into(), user_profile.clone()));
        vars.push((
            "HOMEDRIVE".into(),
            std::env::var("HOMEDRIVE").unwrap_or_default(),
        ));
        vars.push((
            "HOMEPATH".into(),
            std::env::var("HOMEPATH").unwrap_or_default(),
        ));
        vars.push((
            "LOCALAPPDATA".into(),
            std::env::var("LOCALAPPDATA").unwrap_or_default(),
        ));
        vars.push((
            "APPDATA".into(),
            std::env::var("APPDATA").unwrap_or_default(),
        ));
    }
    vars.retain(|(_, v)| !v.is_empty());
    vars.sort_by_key(|(k, _)| k.to_uppercase());

    let mut block: Vec<u16> = Vec::new();
    for (k, v) in &vars {
        block.extend(format!("{k}={v}").encode_utf16());
        block.push(0);
    }
    block.push(0);
    block
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 审计 C2 的基础管线冒烟：属性列表能建、能加句柄继承清单、Drop 不崩。
    /// （真正的并发继承行为要起两个子进程才能验，见交付说明里的手工探针。）
    #[test]
    fn attr_list_accepts_handle_list() {
        let handles = [1isize as HANDLE, 2isize as HANDLE, 3isize as HANDLE];
        let attrs = AttrList::new(1).expect("属性列表应能初始化");
        attrs
            .only_inherit(&handles)
            .expect("HANDLE_LIST 属性应能写入");
    }

    #[test]
    fn decode_console_bytes_handles_utf8_and_gbk() {
        assert_eq!(decode_console_bytes("你好世界\n".as_bytes()), "你好世界\n");
        // "不是内部或外部命令" 的 GBK (CP936) 编码
        let gbk = [
            0xB2, 0xBB, 0xCA, 0xC7, 0xC4, 0xDA, 0xB2, 0xBF, 0xBB, 0xF2, 0xCD, 0xE2, 0xB2, 0xBF,
            0xC3, 0xFC, 0xC1, 0xEE,
        ];
        assert_eq!(
            decode_with_codepage(&gbk, 936).as_deref(),
            Some("不是内部或外部命令")
        );
    }

    #[test]
    fn cancel_sets_cancelled_not_timed_out() {
        let cancel = std::sync::Arc::new(crate::core::cancel::CancelFlag::new());
        cancel.set();
        let cmd = super::super::system_cmd();
        let spec = SandboxSpec {
            application: cmd.clone(),
            command_line: format!("\"{}\" /C \"ping -n 6 127.0.0.1 >nul\"", cmd.display()),
            working_dir: std::env::temp_dir(),
            limits: super::super::SandboxLimits {
                timeout_ms: 10_000,
                memory_mb: 256,
                active_processes: 8,
                cpu_percent: 0,
            },
            restricted: false,
            appcontainer: false,
            allow_network: false,
            cancel: Some(cancel),
        };
        let out = super::super::run(&spec).expect("沙箱应能拉起并响应取消");
        assert!(out.cancelled, "主动取消必须标记 cancelled=true");
        assert!(!out.timed_out, "主动取消不得误报 timed_out=true");
        assert!(!out.ok(), "取消退出不得视为 ok()");
    }
}
