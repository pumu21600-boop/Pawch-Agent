//! 浏览器四态视口仿真与窄侧栏等比缩放。
//!
//! - `auto`（自适应，默认）：跟随面板实际物理尺寸，zoom=1.0，清除设备仿真。
//! - `desktop`（桌面，逻辑宽 1280）：面板宽 < 1280 时按 `panel_w / 1280` 等比硬件缩小，
//!   在窄右侧边栏里完整呈现桌面网页排版；面板宽 >= 1280 时保持 zoom=1.0。
//! - `tablet`（平板，逻辑宽 820）：面板窄于 820 时等比缩放贴合；宽于 820 时居中显示 820px；
//!   启用触控与平板 UA 仿真。
//! - `mobile`（手机，逻辑宽 390）：面板窄于 390 时等比缩放贴合；宽于 390 时居中显示 390px；
//!   启用移动视口、触控与移动端 UA 仿真。

use super::*;

pub const DESKTOP_LOGICAL_W: i64 = 1280;
pub const TABLET_LOGICAL_W: i64 = 820;
pub const MOBILE_LOGICAL_W: i64 = 390;

const MOBILE_UA: &str = "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36";
const TABLET_UA: &str = "Mozilla/5.0 (Linux; Android 14; Pixel Tablet) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

/// 四态视口预设。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ViewportPreset {
    #[default]
    Auto,
    Desktop,
    Tablet,
    Mobile,
}

impl ViewportPreset {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" | "responsive" | "fit" => Some(Self::Auto),
            "desktop" | "pc" => Some(Self::Desktop),
            "tablet" | "pad" => Some(Self::Tablet),
            "mobile" | "phone" => Some(Self::Mobile),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Desktop => "desktop",
            Self::Tablet => "tablet",
            Self::Mobile => "mobile",
        }
    }

    pub fn label_zh(self) -> &'static str {
        match self {
            Self::Auto => "自适应",
            Self::Desktop => "桌面",
            Self::Tablet => "平板",
            Self::Mobile => "手机",
        }
    }

    pub fn target_width(self) -> Option<i64> {
        match self {
            Self::Auto => None,
            Self::Desktop => Some(DESKTOP_LOGICAL_W),
            Self::Tablet => Some(TABLET_LOGICAL_W),
            Self::Mobile => Some(MOBILE_LOGICAL_W),
        }
    }

    pub fn is_mobile(self) -> bool {
        matches!(self, Self::Mobile)
    }

    pub fn touch_enabled(self) -> bool {
        matches!(self, Self::Mobile | Self::Tablet)
    }

    pub fn user_agent(self) -> Option<&'static str> {
        match self {
            Self::Mobile => Some(MOBILE_UA),
            Self::Tablet => Some(TABLET_UA),
            Self::Auto | Self::Desktop => None,
        }
    }
}

/// 视口几何计算结果（供 Shell WebView2 bounds+zoom 与 Headless CDP 共用）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ViewportLayout {
    pub preset: ViewportPreset,
    /// WebView2 / 帧画面在窗口里的显示矩形（逻辑像素）
    pub display_x: i64,
    pub display_y: i64,
    pub display_w: i64,
    pub display_h: i64,
    /// 页面实际 CSS 布局视口宽高（用于 Headless 覆盖与状态展示）
    pub logical_w: i64,
    pub logical_h: i64,
    /// WebView2 硬件缩放系数（0.25..=1.0）
    pub zoom: f64,
}

/// 根据 `.web-body` 物理矩形与预设计算显示矩形、CSS 逻辑宽高与缩放系数。
pub(crate) fn compute_layout(
    x: i64,
    y: i64,
    panel_w: i64,
    panel_h: i64,
    preset: ViewportPreset,
) -> ViewportLayout {
    let pw = panel_w.clamp(200, 1600);
    let ph = panel_h.clamp(200, 2400);
    match preset {
        ViewportPreset::Auto => ViewportLayout {
            preset,
            display_x: x,
            display_y: y,
            display_w: pw,
            display_h: ph,
            logical_w: pw,
            logical_h: ph,
            zoom: 1.0,
        },
        ViewportPreset::Desktop => {
            if pw < DESKTOP_LOGICAL_W {
                let zoom = (pw as f64 / DESKTOP_LOGICAL_W as f64).clamp(0.25, 1.0);
                let logical_w = (pw as f64 / zoom).round() as i64;
                let logical_h = (ph as f64 / zoom).round() as i64;
                ViewportLayout {
                    preset,
                    display_x: x,
                    display_y: y,
                    display_w: pw,
                    display_h: ph,
                    logical_w,
                    logical_h,
                    zoom,
                }
            } else {
                ViewportLayout {
                    preset,
                    display_x: x,
                    display_y: y,
                    display_w: pw,
                    display_h: ph,
                    logical_w: pw,
                    logical_h: ph,
                    zoom: 1.0,
                }
            }
        }
        ViewportPreset::Tablet | ViewportPreset::Mobile => {
            let target_w = preset.target_width().unwrap_or(pw);
            if pw <= target_w {
                let zoom = (pw as f64 / target_w as f64).clamp(0.25, 1.0);
                let logical_w = (pw as f64 / zoom).round() as i64;
                let logical_h = (ph as f64 / zoom).round() as i64;
                ViewportLayout {
                    preset,
                    display_x: x,
                    display_y: y,
                    display_w: pw,
                    display_h: ph,
                    logical_w,
                    logical_h,
                    zoom,
                }
            } else {
                let offset_x = (pw - target_w) / 2;
                ViewportLayout {
                    preset,
                    display_x: x + offset_x,
                    display_y: y,
                    display_w: target_w,
                    display_h: ph,
                    logical_w: target_w,
                    logical_h: ph,
                    zoom: 1.0,
                }
            }
        }
    }
}

/// 同步标签页的 CDP 设备仿真（触控 + UA；Headless 下另行设置 DeviceMetricsOverride）。
/// 仅在 preset 变更时发触控/UA CDP，避免面板拖拽缩放时刷屏。
pub(crate) async fn apply_tab_emulation(
    tab: &WebTab,
    layout: ViewportLayout,
    is_shell: bool,
    force_device: bool,
) -> Result<(), String> {
    let prev = *tab.applied_device_preset.lock().await;
    let preset_changed = force_device || prev != Some(layout.preset);

    if preset_changed {
        let _ = tab
            .cdp
            .call(
                "Emulation.setTouchEmulationEnabled",
                json!({
                    "enabled": layout.preset.touch_enabled(),
                    "maxTouchPoints": if layout.preset.touch_enabled() { 5 } else { 1 },
                }),
            )
            .await;

        let ua = layout.preset.user_agent().unwrap_or("");
        let _ = tab
            .cdp
            .call(
                "Emulation.setUserAgentOverride",
                json!({
                    "userAgent": ua,
                    "platform": if layout.preset.is_mobile() { "Android" } else { "" },
                }),
            )
            .await;

        *tab.applied_device_preset.lock().await = Some(layout.preset);
    }

    if !is_shell {
        let dpr = if layout.preset.is_mobile() { 2 } else { 1 };
        tab.cdp
            .call(
                "Emulation.setDeviceMetricsOverride",
                json!({
                    "width": layout.logical_w,
                    "height": layout.logical_h,
                    "deviceScaleFactor": dpr,
                    "mobile": layout.preset.is_mobile(),
                }),
            )
            .await?;
    }

    *tab.viewport.lock().await = Some((layout.logical_w, layout.logical_h));
    *tab.viewport_preset
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = layout.preset;
    *tab.viewport_zoom.lock().unwrap_or_else(|e| e.into_inner()) = layout.zoom;
    Ok(())
}

/// 按会话当前可见态把 `layout` 同步到桌面壳 child webview：
/// 仅当浏览器面板正在显示、未被弹层抑制且该标签页就是当前展示页时才重设屏幕矩形，
/// 防止面板隐藏或用户在看文件/终端时 `set_viewport` 把原生 WebView2 弹到眼前盖住界面；
/// 其余情况仅更新缩放值，等下次展示时自然以新布局呈现。
pub(crate) fn sync_tab_shell_layout(
    session: &BrowserSession,
    tab: &WebTab,
    layout: ViewportLayout,
) {
    let Some(label) = tab.shell_label.as_deref() else {
        return;
    };
    let has_rect = session
        .last_rect
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .is_some();
    if !has_rect {
        return;
    }
    let visible_now = session.showing()
        && !session.shell_suppressed()
        && session.shell_tab().as_deref() == Some(tab.id.as_str());
    if visible_now {
        shell::rect_with_zoom(
            label,
            layout.display_x as f64,
            layout.display_y as f64,
            layout.display_w as f64,
            layout.display_h as f64,
            layout.zoom,
        );
    } else {
        shell::zoom(label, layout.zoom);
    }
}

/// 显式按自定义宽高覆盖视口（供 agent `set_viewport { width, height }` 使用）。
pub(crate) async fn apply_custom_viewport(
    session: &Arc<BrowserSession>,
    tab: &WebTab,
    width: i64,
    height: i64,
    preset: ViewportPreset,
) -> Result<ViewportLayout, String> {
    let w = width.clamp(240, 2560);
    let h = height.clamp(240, 2400);
    let is_shell = session.mode == HostMode::Shell;

    let layout = if is_shell {
        let (rx, ry, pw, ph) = session
            .last_rect
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .unwrap_or((0, 0, w.clamp(200, 1600), h.clamp(200, 2400)));
        if pw <= w {
            let zoom = (pw as f64 / w as f64).clamp(0.25, 1.0);
            ViewportLayout {
                preset,
                display_x: rx,
                display_y: ry,
                display_w: pw,
                display_h: ph,
                logical_w: (pw as f64 / zoom).round() as i64,
                logical_h: (ph as f64 / zoom).round() as i64,
                zoom,
            }
        } else {
            let disp_w = w.clamp(200, pw);
            let disp_h = h.clamp(200, ph);
            ViewportLayout {
                preset,
                display_x: rx + (pw - disp_w) / 2,
                display_y: ry,
                display_w: disp_w,
                display_h: disp_h,
                logical_w: disp_w,
                logical_h: disp_h,
                zoom: 1.0,
            }
        }
    } else {
        ViewportLayout {
            preset,
            display_x: 0,
            display_y: 0,
            display_w: w,
            display_h: h,
            logical_w: w,
            logical_h: h,
            zoom: 1.0,
        }
    };

    apply_tab_emulation(tab, layout, is_shell, true).await?;

    if is_shell {
        sync_tab_shell_layout(session, tab, layout);
    }
    Ok(layout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_parse_and_roundtrip() {
        assert_eq!(ViewportPreset::parse("auto"), Some(ViewportPreset::Auto));
        assert_eq!(
            ViewportPreset::parse("DESKTOP"),
            Some(ViewportPreset::Desktop)
        );
        assert_eq!(
            ViewportPreset::parse("tablet"),
            Some(ViewportPreset::Tablet)
        );
        assert_eq!(ViewportPreset::parse("phone"), Some(ViewportPreset::Mobile));
        assert_eq!(ViewportPreset::parse("unknown"), None);
        assert_eq!(ViewportPreset::Desktop.as_str(), "desktop");
    }

    #[test]
    fn compute_layout_narrow_sidebar_scales_desktop_and_centers_mobile() {
        // 默认 420px 宽侧栏：
        // desktop → 420/1280 ≈ 0.328125，逻辑宽保持 1280
        let d = compute_layout(800, 120, 420, 760, ViewportPreset::Desktop);
        assert_eq!(
            (d.display_x, d.display_y, d.display_w, d.display_h),
            (800, 120, 420, 760)
        );
        assert!((d.zoom - 420.0 / 1280.0).abs() < 1e-6);
        assert_eq!(d.logical_w, 1280);

        // tablet → 420/820 ≈ 0.512，逻辑宽 820
        let t = compute_layout(800, 120, 420, 760, ViewportPreset::Tablet);
        assert_eq!(t.display_w, 420);
        assert_eq!(t.logical_w, 820);
        assert!((t.zoom - 420.0 / 820.0).abs() < 1e-6);

        // mobile → 420 > 390，居中显示 390px、zoom=1.0
        let m = compute_layout(800, 120, 420, 760, ViewportPreset::Mobile);
        assert_eq!(m.display_x, 815);
        assert_eq!(m.display_w, 390);
        assert_eq!(m.logical_w, 390);
        assert_eq!(m.zoom, 1.0);

        // 极窄 300px 侧栏下 mobile 自动缩放至 300/390
        let m_narrow = compute_layout(900, 120, 300, 700, ViewportPreset::Mobile);
        assert_eq!(m_narrow.display_x, 900);
        assert_eq!(m_narrow.display_w, 300);
        assert_eq!(m_narrow.logical_w, 390);
        assert!((m_narrow.zoom - 300.0 / 390.0).abs() < 1e-6);
    }

    #[test]
    fn compute_layout_wide_panel_centers_tablet_and_keeps_desktop_unscaled() {
        let d = compute_layout(100, 100, 1400, 900, ViewportPreset::Desktop);
        assert_eq!(d.zoom, 1.0);
        assert_eq!(d.logical_w, 1400);

        let t = compute_layout(100, 100, 1020, 900, ViewportPreset::Tablet);
        assert_eq!(t.zoom, 1.0);
        assert_eq!(t.display_w, 820);
        assert_eq!(t.display_x, 200);
    }
}
