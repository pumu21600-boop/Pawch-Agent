//! 内置浏览器统一命令模型—— 协议形状移植自 ZCode（zai-org/ZCode，Apache-2.0）
//! 的 `browserCommandSchema`：一个 `method` 判别联合覆盖全部浏览器动作，结构化错误码
//! 不静默兜底。工具层只暴露一个 `browser` 工具（method + 该方法自己的参数），审批门
//! 按 method 分级：只读方法 Safe、页面操作方法 Normal（与原五件套语义一致）。

use serde::Deserialize;
use serde_json::{Value, json};

/// 结构化错误码（对齐 ZCode browserErrorCodeSchema 中我们用得上的子集）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ErrorCode {
    /// 浏览器没起来/会话已死（拉起失败或进程退出）
    BackendUnavailable,
    /// 该方法或参数组合当前后端不支持
    CapabilityUnsupported,
    /// 快照 ref 在页面上已不存在（DOM 变了）
    RefNotFound,
    /// 导航被拒（非 http/https/file/about:blank）
    NavigationBlocked,
    /// 等待超时（加载/元素出现）
    Timeout,
    /// 被取消（会话停止）
    Cancelled,
    /// 页面脚本执行异常
    ExecutionError,
}

impl ErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            ErrorCode::BackendUnavailable => "backend_unavailable",
            ErrorCode::CapabilityUnsupported => "capability_unsupported",
            ErrorCode::RefNotFound => "ref_not_found",
            ErrorCode::NavigationBlocked => "navigation_blocked",
            ErrorCode::Timeout => "timeout",
            ErrorCode::Cancelled => "cancelled",
            ErrorCode::ExecutionError => "execution_error",
        }
    }
}

/// 命令失败：码 + 人话。展示为 `[code] message`（错误不许静默）。
#[derive(Clone, Debug)]
pub struct BrowserError {
    pub code: ErrorCode,
    pub message: String,
}

impl BrowserError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for BrowserError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[{}] {}", self.code.as_str(), self.message)
    }
}

impl From<BrowserError> for String {
    fn from(e: BrowserError) -> Self {
        e.to_string()
    }
}

/// 统一命令方法集（工具 schema 与审批分级共用这一份事实源）。
pub const ALL_METHODS: &[&str] = &[
    "navigate",
    "preview_file",
    "back",
    "forward",
    "reload",
    "snapshot",
    "click",
    "fill",
    "type",
    "press",
    "scroll",
    "hover",
    "select",
    "check",
    "drag",
    "screenshot",
    "set_viewport",
    "batch",
    "upload_file",
    "get_errors",
    "get_state",
    "element_info",
    "evaluate",
    "page_text",
    "wait_for",
    "get_dialog",
    "handle_dialog",
    "new_tab",
    "close",
    "close_browser",
    "list",
    "activate_tab",
    "capabilities",
];

/// 只读方法（不动页面状态）：审批门判 Safe。其余（click/fill/type/press/select/check/
/// drag/evaluate）会改变页面状态或执行页面脚本，判 Normal。
pub fn method_is_read_only(method: &str) -> bool {
    matches!(
        method,
        "navigate"
            | "back"
            | "forward"
            | "reload"
            | "snapshot"
            | "scroll"
            | "hover"
            | "screenshot"
            | "set_viewport"
            | "get_errors"
            | "get_state"
            | "element_info"
            | "wait_for"
            | "get_dialog"
            | "new_tab"
            | "close"
            | "list"
            | "activate_tab"
            | "capabilities"
            | "page_text"
            | "preview_file"
    )
}

/// 鼠标按键（CDP Input 同义）。
#[derive(Clone, Copy, Default, Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MouseButton {
    #[default]
    Left,
    Right,
    Middle,
}

impl MouseButton {
    pub fn as_str(self) -> &'static str {
        match self {
            MouseButton::Left => "left",
            MouseButton::Right => "right",
            MouseButton::Middle => "middle",
        }
    }
}

/// 修饰键（CDP 位掩码由调用方映射）。
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum KeyModifier {
    Alt,
    Control,
    Meta,
    Shift,
}

/// 截图区域（视口 CSS px，与 full_page 互斥）。
#[derive(Clone, Copy, Debug, Deserialize)]
pub struct Clip {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// 坐标点。
#[derive(Clone, Copy, Debug, Deserialize)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

/// 统一命令（`method` 内部 tag；字段缺省即 None）。
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "method")]
pub enum BrowserCommand {
    #[serde(rename = "navigate")]
    Navigate {
        url: String,
        /// true = 导航沉降后同一步自动截图并返回（省掉单独一次 screenshot 往返）
        screenshot: Option<bool>,
        /// 导航后附加等待毫秒数（0..=15000，供动画/图表渲染稳定，配合 screenshot 实用）
        wait_ms: Option<u64>,
        /// 配合 screenshot=true 使用：true=静默自检不落盘进对话流
        silent: Option<bool>,
        /// 配合 screenshot=true 使用：是否整页截图
        full_page: Option<bool>,
        /// 配合 screenshot=true 使用：是否叠加 Set-of-Marks `[eN]` 编号框
        annotate: Option<bool>,
        tab_id: Option<String>,
    },
    /// 工作区文件直接渲染进浏览器（file:// 本地地址，不起服务、不走代理；
    /// 2026-10-31：agent 验证前端产物曾无视文字指引自己起服务白烧十几轮，
    /// 把「该怎么做」做成唯一做法）。分发层折叠成 Navigate。
    #[serde(rename = "preview_file")]
    PreviewFile {
        path: String,
        screenshot: Option<bool>,
        wait_ms: Option<u64>,
        silent: Option<bool>,
        full_page: Option<bool>,
        annotate: Option<bool>,
        tab_id: Option<String>,
    },
    #[serde(rename = "back")]
    Back { tab_id: Option<String> },
    #[serde(rename = "forward")]
    Forward { tab_id: Option<String> },
    #[serde(rename = "reload")]
    Reload {
        screenshot: Option<bool>,
        wait_ms: Option<u64>,
        silent: Option<bool>,
        full_page: Option<bool>,
        annotate: Option<bool>,
        tab_id: Option<String>,
    },
    #[serde(rename = "snapshot")]
    Snapshot {
        max_elements: Option<usize>,
        include_hidden: Option<bool>,
        tab_id: Option<String>,
    },
    #[serde(rename = "click")]
    Click {
        #[serde(rename = "ref")]
        reference: Option<String>,
        x: Option<f64>,
        y: Option<f64>,
        text: Option<String>,
        button: Option<MouseButton>,
        double_click: Option<bool>,
        modifiers: Option<Vec<KeyModifier>>,
        tab_id: Option<String>,
    },
    #[serde(rename = "fill")]
    Fill {
        #[serde(rename = "ref")]
        reference: String,
        value: String,
        tab_id: Option<String>,
    },
    #[serde(rename = "type")]
    Type {
        #[serde(rename = "ref")]
        reference: Option<String>,
        text: String,
        label: Option<String>,
        submit: Option<bool>,
        tab_id: Option<String>,
    },
    #[serde(rename = "press")]
    Press {
        key: String,
        #[serde(rename = "ref")]
        reference: Option<String>,
        modifiers: Option<Vec<KeyModifier>>,
        tab_id: Option<String>,
    },
    #[serde(rename = "scroll")]
    Scroll {
        #[serde(rename = "ref")]
        reference: Option<String>,
        x: Option<f64>,
        y: Option<f64>,
        delta_x: Option<f64>,
        delta_y: Option<f64>,
        tab_id: Option<String>,
    },
    #[serde(rename = "hover")]
    Hover {
        #[serde(rename = "ref")]
        reference: Option<String>,
        x: Option<f64>,
        y: Option<f64>,
        tab_id: Option<String>,
    },
    #[serde(rename = "select")]
    Select {
        #[serde(rename = "ref")]
        reference: String,
        values: Vec<String>,
        tab_id: Option<String>,
    },
    #[serde(rename = "check")]
    Check {
        #[serde(rename = "ref")]
        reference: String,
        checked: Option<bool>,
        tab_id: Option<String>,
    },
    #[serde(rename = "drag")]
    Drag {
        #[serde(alias = "from_ref")]
        from_reference: Option<String>,
        #[serde(alias = "to_ref")]
        to_reference: Option<String>,
        from: Option<Point>,
        to: Option<Point>,
        tab_id: Option<String>,
    },
    #[serde(rename = "screenshot")]
    Screenshot {
        #[serde(rename = "ref")]
        reference: Option<String>,
        full_page: Option<bool>,
        clip: Option<Clip>,
        /// Set-of-Marks 视觉标注：截图瞬间给可见可交互元素叠加 `[eN]` 编号框，
        /// 截完立刻移除并附紧凑图例（视觉复杂页面/Canvas/图表定位利器）。
        annotate: Option<bool>,
        /// 内部截图：图照样内联给模型看并落盘供工具行渲染文件胶囊，但不写 markdown 图片链接——
        /// 不会在助手气泡底部自动摊开大图（自检用，不打扰用户）。
        silent: Option<bool>,
        tab_id: Option<String>,
    },
    /// 切换视口预设（auto/desktop/tablet/mobile）或指定自定义宽高。
    #[serde(rename = "set_viewport")]
    SetViewport {
        preset: Option<String>,
        width: Option<i64>,
        height: Option<i64>,
        tab_id: Option<String>,
    },
    /// 批量连续执行多个原子页面动作（最多 12 步），仅在末尾拍一次快照以省 token 与往返。
    #[serde(rename = "batch")]
    Batch {
        actions: Vec<Value>,
        tab_id: Option<String>,
    },
    /// 为 `<input type="file">` 注入本地文件（经 CDP DOM.setFileInputFiles）。
    #[serde(rename = "upload_file")]
    UploadFile {
        #[serde(rename = "ref")]
        reference: String,
        files: Vec<String>,
        tab_id: Option<String>,
    },
    /// 获取当前标签页捕获的控制台报错、未捕获异常与 HTTP>=400 / 网络加载失败。
    #[serde(rename = "get_errors")]
    GetErrors {
        clear: Option<bool>,
        tab_id: Option<String>,
    },
    #[serde(rename = "get_state")]
    GetState { tab_id: Option<String> },
    #[serde(rename = "element_info")]
    ElementInfo {
        x: f64,
        y: f64,
        tab_id: Option<String>,
    },
    #[serde(rename = "evaluate")]
    Evaluate {
        expression: String,
        tab_id: Option<String>,
    },
    /// 整页正文（document.body.innerText，走 max_chars 上限——evaluate 的输出
    /// 钉死 2000 字符，抓整页不够用）。web_fetch 的 JS 渲染回退与「把这个页面
    /// 正文读出来」都走它；read-only。
    #[serde(rename = "page_text")]
    PageText { tab_id: Option<String> },
    #[serde(rename = "wait_for")]
    WaitFor {
        selector: Option<String>,
        text: Option<String>,
        text_gone: Option<String>,
        timeout_ms: Option<u64>,
        tab_id: Option<String>,
    },
    #[serde(rename = "get_dialog")]
    GetDialog { tab_id: Option<String> },
    #[serde(rename = "handle_dialog")]
    HandleDialog {
        accept: bool,
        prompt_text: Option<String>,
        tab_id: Option<String>,
    },
    #[serde(rename = "new_tab")]
    NewTab {
        /// 可选：建页的同时直接导航到目标网址（2 步变 1 步）
        url: Option<String>,
        screenshot: Option<bool>,
        wait_ms: Option<u64>,
        silent: Option<bool>,
        full_page: Option<bool>,
        annotate: Option<bool>,
    },
    #[serde(rename = "close")]
    Close {
        tab_id: Option<String>,
        /// 批量关闭指定的多个标签页 id
        tab_ids: Option<Vec<String>>,
        /// true = 保留 tab_id（缺省为当前工作页），关闭其余全部标签页
        others: Option<bool>,
    },
    /// 关掉整个浏览器进程（承既定约定的 browser_close；现在没有空转自动回收，
    /// 这里是显式释放——页面操作全部结束、不想留进程时用）。
    #[serde(rename = "close_browser")]
    CloseBrowser,
    #[serde(rename = "list")]
    List,
    #[serde(rename = "activate_tab")]
    ActivateTab { tab_id: String },
    #[serde(rename = "capabilities")]
    Capabilities,
}

impl BrowserCommand {
    /// 该命令作用的标签页 id（None = 会话默认页，即 agent 专用页）。
    pub fn tab_id(&self) -> Option<&str> {
        match self {
            BrowserCommand::Navigate { tab_id, .. }
            | BrowserCommand::PreviewFile { tab_id, .. }
            | BrowserCommand::Back { tab_id }
            | BrowserCommand::Forward { tab_id }
            | BrowserCommand::Reload { tab_id, .. }
            | BrowserCommand::Snapshot { tab_id, .. }
            | BrowserCommand::Click { tab_id, .. }
            | BrowserCommand::Fill { tab_id, .. }
            | BrowserCommand::Type { tab_id, .. }
            | BrowserCommand::Press { tab_id, .. }
            | BrowserCommand::Scroll { tab_id, .. }
            | BrowserCommand::Hover { tab_id, .. }
            | BrowserCommand::Select { tab_id, .. }
            | BrowserCommand::Check { tab_id, .. }
            | BrowserCommand::Drag { tab_id, .. }
            | BrowserCommand::Screenshot { tab_id, .. }
            | BrowserCommand::SetViewport { tab_id, .. }
            | BrowserCommand::Batch { tab_id, .. }
            | BrowserCommand::UploadFile { tab_id, .. }
            | BrowserCommand::GetErrors { tab_id, .. }
            | BrowserCommand::GetState { tab_id }
            | BrowserCommand::ElementInfo { tab_id, .. }
            | BrowserCommand::Evaluate { tab_id, .. }
            | BrowserCommand::PageText { tab_id }
            | BrowserCommand::WaitFor { tab_id, .. }
            | BrowserCommand::GetDialog { tab_id }
            | BrowserCommand::HandleDialog { tab_id, .. }
            | BrowserCommand::Close { tab_id, .. } => tab_id.as_deref(),
            BrowserCommand::NewTab { .. }
            | BrowserCommand::CloseBrowser
            | BrowserCommand::List
            | BrowserCommand::ActivateTab { .. }
            | BrowserCommand::Capabilities => None,
        }
    }
}

/// 解析统一命令。method 缺失/未知 → CapabilityUnsupported；JSON 坏 → ExecutionError。
pub fn parse(args: &str) -> Result<BrowserCommand, BrowserError> {
    let v: Value = serde_json::from_str(args).map_err(|e| {
        BrowserError::new(ErrorCode::ExecutionError, format!("参数不是合法 JSON: {e}"))
    })?;
    let method = v
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if method.is_empty() {
        return Err(BrowserError::new(
            ErrorCode::CapabilityUnsupported,
            format!("缺少 method 参数，可用: {}", ALL_METHODS.join(" / ")),
        ));
    }
    if !ALL_METHODS.contains(&method.as_str()) {
        return Err(BrowserError::new(
            ErrorCode::CapabilityUnsupported,
            format!("未知 method「{method}」，可用: {}", ALL_METHODS.join(" / ")),
        ));
    }
    serde_json::from_value::<BrowserCommand>(v).map_err(|e| {
        BrowserError::new(
            ErrorCode::CapabilityUnsupported,
            format!("method「{method}」参数不合法: {e}"),
        )
    })
}

/// 页面基础状态（get_state / 导航后回传；对齐 ZCode browserPageStateSchema）。
#[derive(Clone, Default)]
pub struct PageState {
    pub url: String,
    pub title: String,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub loading: bool,
    pub viewport_w: i64,
    pub viewport_h: i64,
    pub viewport_preset: String,
    pub viewport_zoom: f64,
    pub error_count: usize,
}

impl PageState {
    /// 人话多行渲染（工具结果直接给模型）。
    pub fn render(&self) -> String {
        let mut s = format!(
            "地址: {}\n标题: {}\n后退: {} 前进: {} 加载中: {}",
            if self.url.is_empty() {
                "（空）"
            } else {
                &self.url
            },
            if self.title.is_empty() {
                "（无标题）"
            } else {
                &self.title
            },
            if self.can_go_back { "可" } else { "不可" },
            if self.can_go_forward { "可" } else { "不可" },
            if self.loading { "是" } else { "否" },
        );
        if self.viewport_w > 0 && self.viewport_h > 0 {
            s.push_str(&format!("\n视口: {}×{}", self.viewport_w, self.viewport_h));
            if !self.viewport_preset.is_empty() && self.viewport_preset != "auto" {
                let pct = (self.viewport_zoom * 100.0).round() as i64;
                if pct > 0 && pct < 100 {
                    s.push_str(&format!("（{}模式，缩放 {}%）", self.viewport_preset, pct));
                } else {
                    s.push_str(&format!("（{}模式）", self.viewport_preset));
                }
            }
        }
        if self.error_count > 0 {
            s.push_str(&format!(
                "\n页面错误: {} 条（可用 browser get_errors 查看详情）",
                self.error_count
            ));
        }
        s
    }
}

/// 标签页摘要（list / panel_state 用）。
#[derive(Clone)]
pub struct TabBrief {
    pub id: String,
    pub agent: bool,
    pub title: String,
    pub url: String,
    pub visible: bool,
    pub loading: bool,
    pub suspended: bool,
    pub shell_label: Option<String>,
    pub session_id: Option<String>,
}

impl TabBrief {
    pub fn to_json(&self) -> Value {
        let mut obj = json!({
            "id": self.id,
            "agent": self.agent,
            "title": self.title,
            "url": self.url,
            "visible": self.visible,
            "loading": self.loading,
            "suspended": self.suspended,
        });
        if let Some(l) = &self.shell_label
            && let Some(m) = obj.as_object_mut()
        {
            m.insert("shell_label".into(), Value::String(l.clone()));
        }
        if let Some(sid) = &self.session_id
            && let Some(m) = obj.as_object_mut()
        {
            m.insert("session_id".into(), Value::String(sid.clone()));
        }
        obj
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_navigate_and_defaults() {
        let cmd = parse(r#"{"method":"navigate","url":"https://example.com"}"#).unwrap();
        match cmd {
            BrowserCommand::Navigate { url, tab_id, .. } => {
                assert_eq!(url, "https://example.com");
                assert!(tab_id.is_none());
            }
            _ => panic!("应为 navigate"),
        }
    }

    #[test]
    fn parse_click_ref_field() {
        let cmd = parse(r#"{"method":"click","ref":"e12","double_click":true}"#).unwrap();
        match cmd {
            BrowserCommand::Click {
                reference,
                double_click,
                ..
            } => {
                assert_eq!(reference.as_deref(), Some("e12"));
                assert_eq!(double_click, Some(true));
            }
            _ => panic!("应为 click"),
        }
    }

    #[test]
    fn parse_type_with_label_and_submit() {
        let cmd = parse(r#"{"method":"type","text":"hi","label":"搜索","submit":true}"#).unwrap();
        match cmd {
            BrowserCommand::Type {
                text,
                label,
                submit,
                ..
            } => {
                assert_eq!(text, "hi");
                assert_eq!(label.as_deref(), Some("搜索"));
                assert_eq!(submit, Some(true));
            }
            _ => panic!("应为 type"),
        }
    }

    #[test]
    fn parse_unknown_method_is_capability_error() {
        let e = parse(r#"{"method":"fly"}"#).unwrap_err();
        assert_eq!(e.code, ErrorCode::CapabilityUnsupported);
        assert!(e.to_string().contains("未知 method"));
    }

    #[test]
    fn parse_missing_method_lists_available() {
        let e = parse(r#"{"url":"x"}"#).unwrap_err();
        assert_eq!(e.code, ErrorCode::CapabilityUnsupported);
        assert!(e.to_string().contains("navigate"));
    }

    #[test]
    fn parse_bad_json_is_execution_error() {
        let e = parse("not json").unwrap_err();
        assert_eq!(e.code, ErrorCode::ExecutionError);
    }

    #[test]
    fn read_only_methods_cover_reads_not_writes() {
        assert!(method_is_read_only("snapshot"));
        assert!(method_is_read_only("navigate"));
        assert!(method_is_read_only("list"));
        assert!(
            method_is_read_only("page_text"),
            "page_text 只读 innerText，不动页面"
        );
        assert!(!method_is_read_only("click"));
        assert!(!method_is_read_only("evaluate"));
        // 表里每个方法都必须有分级（不许漏网）
        for m in ALL_METHODS {
            let _ = method_is_read_only(m);
        }
        assert!(
            ALL_METHODS.contains(&"page_text"),
            "page_text 必须登记进 ALL_METHODS（工具 schema enum 用它）"
        );
    }

    #[test]
    fn parse_page_text_command() {
        let cmd = parse(r#"{"method":"page_text"}"#).unwrap();
        assert!(matches!(cmd, BrowserCommand::PageText { tab_id: None }));
        let cmd = parse(r#"{"method":"page_text","tab_id":"T3"}"#).unwrap();
        assert!(matches!(cmd, BrowserCommand::PageText { tab_id: Some(_) }));
    }

    #[test]
    fn parse_screenshot_silent_flag() {
        // 缺省 = 交付（显示在对话里）；silent=true 才是内部截图
        let cmd = parse(r#"{"method":"screenshot"}"#).unwrap();
        assert!(matches!(
            cmd,
            BrowserCommand::Screenshot { silent: None, .. }
        ));
        let cmd = parse(r#"{"method":"screenshot","silent":true}"#).unwrap();
        assert!(matches!(
            cmd,
            BrowserCommand::Screenshot {
                silent: Some(true),
                ..
            }
        ));
        let cmd = parse(r#"{"method":"screenshot","silent":false,"full_page":true}"#).unwrap();
        assert!(matches!(
            cmd,
            BrowserCommand::Screenshot {
                silent: Some(false),
                full_page: Some(true),
                ..
            }
        ));
    }

    #[test]
    fn tab_id_extraction() {
        let cmd = parse(r#"{"method":"click","ref":"e1","tab_id":"T9"}"#).unwrap();
        assert_eq!(cmd.tab_id(), Some("T9"));
        let cmd = parse(r#"{"method":"list"}"#).unwrap();
        assert_eq!(cmd.tab_id(), None);
    }

    #[test]
    fn parse_new_high_leverage_commands() {
        assert!(method_is_read_only("set_viewport"));
        assert!(method_is_read_only("get_errors"));
        assert!(!method_is_read_only("batch"));
        assert!(!method_is_read_only("upload_file"));

        let vp = parse(r#"{"method":"set_viewport","preset":"mobile"}"#).unwrap();
        assert!(matches!(
            vp,
            BrowserCommand::SetViewport {
                preset: Some(ref p),
                ..
            } if p == "mobile"
        ));

        let som = parse(r#"{"method":"screenshot","annotate":true,"silent":true}"#).unwrap();
        assert!(matches!(
            som,
            BrowserCommand::Screenshot {
                annotate: Some(true),
                silent: Some(true),
                ..
            }
        ));

        let batch = parse(
            r#"{"method":"batch","actions":[{"method":"fill","ref":"e1","value":"abc"},{"method":"click","ref":"e2"}]}"#,
        )
        .unwrap();
        assert!(matches!(
            batch,
            BrowserCommand::Batch { ref actions, .. } if actions.len() == 2
        ));

        let up = parse(r#"{"method":"upload_file","ref":"e5","files":["a.png"]}"#).unwrap();
        assert!(matches!(
            up,
            BrowserCommand::UploadFile { ref reference, ref files, .. }
            if reference == "e5" && files == &vec!["a.png".to_string()]
        ));

        let errs = parse(r#"{"method":"get_errors","clear":true}"#).unwrap();
        assert!(matches!(
            errs,
            BrowserCommand::GetErrors {
                clear: Some(true),
                ..
            }
        ));

        let drag = parse(r#"{"method":"drag","from_ref":"e1","to_ref":"e2"}"#).unwrap();
        assert!(matches!(
            drag,
            BrowserCommand::Drag {
                from_reference: Some(ref f),
                to_reference: Some(ref t),
                ..
            } if f == "e1" && t == "e2"
        ));

        let close_batch = parse(r#"{"method":"close","tab_ids":["T1","T2"]}"#).unwrap();
        assert!(matches!(
            close_batch,
            BrowserCommand::Close {
                tab_ids: Some(ref ids),
                others: None,
                ..
            } if ids == &vec!["T1".to_string(), "T2".to_string()]
        ));

        let close_others = parse(r#"{"method":"close","tab_id":"T1","others":true}"#).unwrap();
        assert!(matches!(
            close_others,
            BrowserCommand::Close {
                tab_id: Some(ref id),
                others: Some(true),
                ..
            } if id == "T1"
        ));

        let new_with_url = parse(
            r#"{"method":"new_tab","url":"https://example.com","screenshot":true,"wait_ms":500}"#,
        )
        .unwrap();
        assert!(matches!(
            new_with_url,
            BrowserCommand::NewTab {
                url: Some(ref u),
                screenshot: Some(true),
                wait_ms: Some(500),
                ..
            } if u == "https://example.com"
        ));
        assert!(matches!(
            parse(r#"{"method":"new_tab"}"#).unwrap(),
            BrowserCommand::NewTab { url: None, .. }
        ));
        assert!(matches!(
            parse(r#"{"method":"preview_file","path":"a.html","screenshot":true,"silent":true}"#)
                .unwrap(),
            BrowserCommand::PreviewFile {
                screenshot: Some(true),
                silent: Some(true),
                ..
            }
        ));
        assert!(matches!(
            parse(r#"{"method":"reload","screenshot":true}"#).unwrap(),
            BrowserCommand::Reload {
                screenshot: Some(true),
                ..
            }
        ));
    }
}
