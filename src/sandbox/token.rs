//! 受限 token
//!
//! `CreateRestrictedToken`：DISABLE_MAX_PRIVILEGE 剥光全部特权 + 受限 SID 白名单
//! （当前用户 / Everyone / BUILTIN\Users / Authenticated Users / 登录会话 SID）。
//! 受限 token 的访问检查 = 正常 SID 要过 + 受限 SID 也要过，等于给 ACL 再套一层白名单：
//! 工作目录（用户 SID 授权）与系统目录（Users 授权）可达；管理员面、他人文件不可达。
//! 不降完整性等级：低 IL 会挡住 shell 在工作目录内写文件（工作目录对象默认中 IL）。
//! AppContainer / 完整性策略另行处理。全程不需要管理员权限。

use std::{ffi::c_void, ptr};

use windows_sys::Win32::{
    Foundation::{CloseHandle, GetLastError, HANDLE, PSID},
    Security::{
        CopySid, CreateRestrictedToken, CreateWellKnownSid, DISABLE_MAX_PRIVILEGE, GetLengthSid,
        GetTokenInformation, LookupPrivilegeNameW, SE_PRIVILEGE_ENABLED, SID_AND_ATTRIBUTES,
        TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE, TOKEN_GROUPS, TOKEN_PRIVILEGES, TOKEN_QUERY,
        TOKEN_USER, TokenGroups, TokenPrivileges, TokenUser, WinAuthenticatedUserSid,
        WinBuiltinUsersSid, WinRestrictedCodeSid, WinWorldSid,
    },
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

use anyhow::{anyhow, bail};

/// SECURITY_MAX_SID_SIZE 在 windows-sys 0.52 未导出，SDK 头文件定值 68。
const SECURITY_MAX_SID_SIZE: u32 = 68;
/// SE_GROUP_LOGON_ID（windows-sys 0.52 放在 SystemServices 且为 i32，这里按 SDK 值本地定义）。
const SE_GROUP_LOGON_ID: u32 = 0xC000_0000;

/// 受限 token 的 RAII 句柄；spawn 结束后即弃。
#[derive(Debug)]
pub(crate) struct TokenHandle(HANDLE);

impl TokenHandle {
    pub(crate) fn handle(&self) -> HANDLE {
        self.0
    }
}

impl Drop for TokenHandle {
    fn drop(&mut self) {
        if self.0 != 0 {
            // SAFETY: self.0 是 OpenProcessToken/CreateRestrictedToken 成功返回的有效 token 句柄，
            // 非 0 才关闭；本结构独占该句柄且 Drop 只执行一次，不会重复关闭。
            unsafe { CloseHandle(self.0) };
        }
    }
}

/// 当前进程的完整 token（不剥特权、不加受限 SID）——本机直跑模式用。
pub(crate) fn full_token() -> anyhow::Result<TokenHandle> {
    // SAFETY: GetCurrentProcess 返回当前进程伪句柄（无需关闭、不会失败）；&mut base 是本帧
    // 有效输出变量，OpenProcessToken 成功时写入新句柄（由 TokenHandle 独占），失败返回 0。
    unsafe {
        let mut base: HANDLE = 0;
        if OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_QUERY | TOKEN_DUPLICATE | TOKEN_ASSIGN_PRIMARY,
            &mut base,
        ) == 0
        {
            return Err(anyhow!("OpenProcessToken 失败: {}", GetLastError()));
        }
        Ok(TokenHandle(base))
    }
}

/// 构造受限 token：特权全剥 + 受限 SID 白名单（见模块注释）。
pub(crate) fn create_restricted_token() -> anyhow::Result<TokenHandle> {
    // SAFETY: 块内所有指针都指向本帧仍存活的对象：GetCurrentProcess 是伪句柄；各输出缓冲
    // （SID 缓冲 ≥ SECURITY_MAX_SID_SIZE、attrs 的 Sid 指向 sids 里的 Vec<u8>）在调用期间
    // 未被移动/释放，长度如实传入；base 由 HandleCloser 在失败路径关闭，成功时只读取。
    unsafe {
        let mut base: HANDLE = 0;
        if OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_QUERY | TOKEN_DUPLICATE | TOKEN_ASSIGN_PRIMARY,
            &mut base,
        ) == 0
        {
            return Err(anyhow!("OpenProcessToken 失败: {}", GetLastError()));
        }
        let _base_guard = HandleCloser(base);

        // 受限 SID：四个内置组（含 WinRestrictedCodeSid / S-1-5-12，部分 Win10 / Server
        // 环境的窗口站/桌面或系统对象显式按 RESTRICTED 授权，缺失会导致 0xC0000142）
        // + 当前用户 + 登录会话 SID，存进独立缓冲保证指针在调用期间有效
        let mut sids: Vec<Vec<u8>> = Vec::new();
        for kind in [
            WinWorldSid,
            WinAuthenticatedUserSid,
            WinBuiltinUsersSid,
            WinRestrictedCodeSid,
        ] {
            let mut buf = vec![0u8; SECURITY_MAX_SID_SIZE as usize];
            let mut size = SECURITY_MAX_SID_SIZE;
            if CreateWellKnownSid(kind, ptr::null_mut(), buf.as_mut_ptr() as PSID, &mut size) == 0 {
                bail!("CreateWellKnownSid 失败: {}", GetLastError());
            }
            sids.push(buf);
        }
        let user_sid = current_user_sid(base)?;
        sids.push(user_sid);
        // 窗口站/桌面的 ACL 按登录会话 SID 授权：受限列表缺了它，.NET 类进程
        // （powershell 等）起手就 0xC0000142 DLL 初始化失败。必须带上。
        if let Some(logon) = logon_sid(base)? {
            sids.push(logon);
        }

        let attrs: Vec<SID_AND_ATTRIBUTES> = sids
            .iter()
            .map(|b| SID_AND_ATTRIBUTES {
                Sid: b.as_ptr() as PSID,
                Attributes: 0,
            })
            .collect();

        let mut restricted: HANDLE = 0;
        if CreateRestrictedToken(
            base,
            DISABLE_MAX_PRIVILEGE,
            0,
            ptr::null(),
            0,
            ptr::null(),
            attrs.len() as u32,
            attrs.as_ptr(),
            &mut restricted,
        ) == 0
        {
            return Err(anyhow!("CreateRestrictedToken 失败: {}", GetLastError()));
        }
        Ok(TokenHandle(restricted))
    }
}

/// 当前进程 token 里的用户 SID（拷贝到自有缓冲）。
fn current_user_sid(token: HANDLE) -> anyhow::Result<Vec<u8>> {
    // SAFETY: 先以 NULL/0 探测所需字节数，再按该长度分配并如实传入；成功后 buf 含一个由
    // 系统写好的 TOKEN_USER，内部 Sid 指针指向同一缓冲内的有效 SID；GetLengthSid/CopySid
    // 只按 SID 自身长度读写，输出 sid 缓冲按 sid_len 分配。
    unsafe {
        let mut len = 0u32;
        GetTokenInformation(token, TokenUser, ptr::null_mut(), 0, &mut len);
        if len == 0 {
            bail!(
                "GetTokenInformation(TokenUser) 取长度失败: {}",
                GetLastError()
            );
        }
        // 对齐缓冲区：TOKEN_USER 内含指针，要求 8 字节对齐；Vec<u8> 只保证 1 字节
        // （2026-11-30 审计 H26）。按 u64 分配，写入用 as_mut_ptr（不再从 &Vec 强转可变）。
        let mut buf = vec![0u64; (len as usize).div_ceil(8)];
        if GetTokenInformation(
            token,
            TokenUser,
            buf.as_mut_ptr() as *mut c_void,
            len,
            &mut len,
        ) == 0
        {
            bail!("GetTokenInformation(TokenUser) 失败: {}", GetLastError());
        }
        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        let sid_len = GetLengthSid(user.User.Sid);
        let mut sid = vec![0u8; sid_len as usize];
        if CopySid(sid_len, sid.as_mut_ptr() as PSID, user.User.Sid) == 0 {
            bail!("CopySid 失败: {}", GetLastError());
        }
        Ok(sid)
    }
}

/// token 里的登录会话 SID（SE_GROUP_LOGON_ID 标记的那个）。
fn logon_sid(token: HANDLE) -> anyhow::Result<Option<Vec<u8>>> {
    // SAFETY: 同样先探测长度再按长度分配；TOKEN_GROUPS.GroupCount 由系统填写，Groups 指向
    // buf 内等长的 SID_AND_ATTRIBUTES 数组，按该计数构造切片不越界；每个 g.Sid 是系统写入
    // 的有效 SID，GetLengthSid/CopySid 只按 SID 自身长度访问。
    unsafe {
        let mut len = 0u32;
        GetTokenInformation(token, TokenGroups, ptr::null_mut(), 0, &mut len);
        if len == 0 {
            bail!(
                "GetTokenInformation(TokenGroups) 取长度失败: {}",
                GetLastError()
            );
        }
        let mut buf = vec![0u64; (len as usize).div_ceil(8)];
        if GetTokenInformation(
            token,
            TokenGroups,
            buf.as_mut_ptr() as *mut c_void,
            len,
            &mut len,
        ) == 0
        {
            bail!("GetTokenInformation(TokenGroups) 失败: {}", GetLastError());
        }
        let groups = &*(buf.as_ptr() as *const TOKEN_GROUPS);
        for g in std::slice::from_raw_parts(groups.Groups.as_ptr(), groups.GroupCount as usize) {
            if g.Attributes & SE_GROUP_LOGON_ID != 0 {
                let sid_len = GetLengthSid(g.Sid);
                let mut sid = vec![0u8; sid_len as usize];
                if CopySid(sid_len, sid.as_mut_ptr() as PSID, g.Sid) == 0 {
                    bail!("CopySid(logon) 失败: {}", GetLastError());
                }
                return Ok(Some(sid));
            }
        }
        Ok(None)
    }
}

struct HandleCloser(HANDLE);
impl Drop for HandleCloser {
    fn drop(&mut self) {
        if self.0 != 0 {
            // SAFETY: self.0 是 OpenProcessToken 成功返回的有效句柄，非 0 才关闭；本结构是
            // base 的唯一持有者，Drop 只执行一次，不会与 TokenHandle 重复关闭。
            unsafe { CloseHandle(self.0) };
        }
    }
}

/// 探针用：当前进程的未受限 token（对照组）。
pub(crate) fn base_token() -> anyhow::Result<TokenHandle> {
    // SAFETY: GetCurrentProcess 是伪句柄；&mut base 是本帧有效输出变量，OpenProcessToken
    // 成功时写入的句柄由 TokenHandle 独占并在 Drop 时关闭，失败时直接返回错误。
    unsafe {
        let mut base: HANDLE = 0;
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut base) == 0 {
            return Err(anyhow!("OpenProcessToken 失败: {}", GetLastError()));
        }
        Ok(TokenHandle(base))
    }
}

/// token 里启用状态（SE_PRIVILEGE_ENABLED）的特权名列表。供探针做差分断言：
/// DISABLE_MAX_PRIVILEGE 的语义是把特权置为禁用；其中 SeChangeNotifyPrivilege
/// 是系统固定保留（CreateRestrictedToken 既有行为，遍历检查绕过本身无害），
/// 按名字白名单判定而不是数个数。
pub(crate) fn enabled_privilege_names(token: HANDLE) -> anyhow::Result<Vec<String>> {
    // SAFETY: 两次 GetTokenInformation 都先探测长度再按该长度分配；TOKEN_PRIVILEGES 的
    // PrivilegeCount 由系统填写、Privileges 指向 buf 内等长数组；LookupPrivilegeNameW 的
    // Luid 指向该数组元素，输出缓冲按探测到的 cap 分配且 cap 如实传入。
    unsafe {
        let mut len = 0u32;
        GetTokenInformation(token, TokenPrivileges, ptr::null_mut(), 0, &mut len);
        if len == 0 {
            bail!(
                "GetTokenInformation(TokenPrivileges) 取长度失败: {}",
                GetLastError()
            );
        }
        // 与上面两处同规（B7 收尾）：TOKEN_PRIVILEGES 内含 LUID 与指针，按 u64
        // 分配对齐缓冲，写入用 as_mut_ptr（不能再从 &Vec 强转可写指针）。
        let mut buf = vec![0u64; (len as usize).div_ceil(8)];
        if GetTokenInformation(
            token,
            TokenPrivileges,
            buf.as_mut_ptr() as *mut c_void,
            len,
            &mut len,
        ) == 0
        {
            bail!(
                "GetTokenInformation(TokenPrivileges) 失败: {}",
                GetLastError()
            );
        }
        let privs = &*(buf.as_ptr() as *const TOKEN_PRIVILEGES);
        let list =
            std::slice::from_raw_parts(privs.Privileges.as_ptr(), privs.PrivilegeCount as usize);
        let mut names = Vec::new();
        for p in list
            .iter()
            .filter(|p| p.Attributes & SE_PRIVILEGE_ENABLED != 0)
        {
            let mut cap = 0u32;
            LookupPrivilegeNameW(ptr::null(), &p.Luid, ptr::null_mut(), &mut cap);
            if cap == 0 {
                continue; // 拿不到名字的特权罕见，跳过（名字查不到本身就说明不是常驻启用特权）
            }
            let mut out = vec![0u16; cap as usize];
            if LookupPrivilegeNameW(ptr::null(), &p.Luid, out.as_mut_ptr(), &mut cap) != 0 {
                names.push(String::from_utf16_lossy(&out[..cap as usize]).to_string());
            }
        }
        Ok(names)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 权限笼的核心断言：受限 token 里**不该有任何启用特权**（系统固定保留的
    /// SeChangeNotifyPrivilege 除外——坑 9：DISABLE_MAX_PRIVILEGE 只是把特权置禁用，
    /// 名字仍在，所以按名字白名单判定，不能数个数）。
    #[test]
    fn restricted_token_has_no_enabled_privileges() {
        let t = create_restricted_token().expect("受限 token 构造应成功");
        let names = enabled_privilege_names(t.handle()).expect("读特权列表应成功");
        let leaked: Vec<&String> = names
            .iter()
            .filter(|n| n.as_str() != "SeChangeNotifyPrivilege")
            .collect();
        assert!(
            leaked.is_empty(),
            "受限 token 仍启用特权（权限笼破口）: {leaked:?}"
        );
    }

    /// 完整 token 可读（对照组基线），且登录会话 SID 真实存在——
    /// 缺了它 .NET 类进程起手 0xC0000142（坑 8），必须能取到。
    #[test]
    fn full_token_readable_and_has_logon_sid() {
        let t = base_token().expect("打开当前进程 token 应成功");
        assert!(enabled_privilege_names(t.handle()).is_ok());
        assert!(
            logon_sid(t.handle())
                .expect("查 TokenGroups 应成功")
                .is_some(),
            "token 里应有 SE_GROUP_LOGON_ID"
        );
        assert!(
            current_user_sid(t.handle())
                .expect("取用户 SID 应成功")
                .len()
                >= 8,
            "用户 SID 不应是空壳"
        );
    }

    /// 受限 token 与完整 token 必须是两个不同句柄（曾出现过「假成功」的事故形态：
    /// DeriveSid 纯数学假成功，真机才发现 profile 没建起来）。
    #[test]
    fn restricted_token_is_a_distinct_handle() {
        let a = create_restricted_token().unwrap();
        let b = create_restricted_token().unwrap();
        assert_ne!(a.handle(), b.handle());
        assert_ne!(a.handle(), 0);
        assert_ne!(b.handle(), 0);
    }
}
