//! 窗口显示辅助（T-611）：置顶显示但不抢键盘焦点。
//!
//! winit 的 `set_visible(true)` 在 macOS 上是 `makeKeyAndOrderFront`——窗口必成
//! key window。设置窗一显示就捕获（注入的）键盘输入：对端控制本机时按键全进面板、
//! 无法向其他应用输入。本模块用 `orderFrontRegardless` 只置顶不夺 key，用户点击
//! 面板时系统再自然给焦点。

use std::ffi::c_void;

use objc2_app_kit::NSView;

/// 把 `ns_view`（winit `AppKitWindowHandle::ns_view`，窗口内容视图指针）所在的
/// NSWindow 置顶显示，但**不**设为 key window。
///
/// 调用方约定：`ns_view` 必须是有效存活的 `NSView*`，且在主线程调用
/// （winit 窗口事件回调即主线程）。
pub fn order_front_without_focus(ns_view: *mut c_void) {
    if ns_view.is_null() {
        return;
    }
    // SAFETY: 按上述约定，ns_view 为主线程上有效的 NSView*；仅借用不转移所有权。
    let view = unsafe { &*(ns_view as *const NSView) };
    if let Some(w) = view.window() {
        w.orderFrontRegardless();
    }
}

/// 查询 macOS 系统“减弱动态效果”（辅助功能 → 显示 → 减弱动态效果）。
///
/// 须在主线程调用（GUI 渲染线程即主线程）。
pub fn prefers_reduced_motion() -> bool {
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send};

    // SAFETY: AppKit 已由进程链接，NSWorkspace.sharedWorkspace 返回进程生命周期内有效的单例，
    // accessibilityDisplayShouldReduceMotion 为只读 BOOL 属性（macOS 10.12+，本项目最低 11.0）。
    unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        if workspace.is_null() {
            return false;
        }
        let reduce: Bool = msg_send![workspace, accessibilityDisplayShouldReduceMotion];
        reduce.as_bool()
    }
}

/// 在窗口内容之下铺一层系统原生毛玻璃（`NSVisualEffectView`，透出窗口背后的桌面），
/// 标题栏一并透出材质，外观固定为浅色以匹配应用主题。成功返回 `true`。
///
/// 调用方约定：`ns_view` 为窗口的内容视图（winit `AppKitWindowHandle::ns_view`），
/// 窗口已按透明创建（winit `with_transparent(true)` + 透明 GL 表面），且在主线程调用。
/// 效果视图插入内容视图的父视图（窗口框架视图）并位于内容视图之下，
/// 不替换 winit 持有的内容视图。
pub fn install_window_material(ns_view: *mut c_void) -> bool {
    use objc2::rc::Retained;
    use objc2::{MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::{
        NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAutoresizingMaskOptions,
        NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState,
        NSVisualEffectView, NSWindowOrderingMode,
    };

    if ns_view.is_null() {
        return false;
    }
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    // SAFETY: 按上述约定，ns_view 为主线程上有效的 NSView*；仅借用不转移所有权。
    let view = unsafe { &*(ns_view as *const NSView) };
    let Some(window) = view.window() else {
        return false;
    };
    // SAFETY: 主线程读取内容视图的父视图（窗口框架视图），返回自动管理引用计数的对象。
    let Some(frame_view) = (unsafe { view.superview() }) else {
        return false;
    };
    let effect: Retained<NSVisualEffectView> =
        NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), frame_view.bounds());
    // 浅色侧栏材质：随桌面内容微微透色；始终保持激活态，窗口不在前台时也不变灰。
    effect.setMaterial(NSVisualEffectMaterial::Sidebar);
    effect.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
    effect.setState(NSVisualEffectState::Active);
    effect.setAutoresizingMask(
        NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable,
    );
    frame_view.addSubview_positioned_relativeTo(&effect, NSWindowOrderingMode::Below, Some(view));
    window.setTitlebarAppearsTransparent(true);
    // 透明标题栏下系统标题会压在红绿灯按钮上；内容顶部已有品牌栏，隐藏系统标题文字。
    window.setTitleVisibility(objc2_app_kit::NSWindowTitleVisibility::Hidden);
    // SAFETY: NSAppearanceNameAqua 为 AppKit 导出的常量字符串，进程生命周期内有效。
    let aqua = unsafe { NSAppearanceNameAqua };
    if let Some(appearance) = NSAppearance::appearanceNamed(aqua) {
        window.setAppearance(Some(&appearance));
    }
    true
}

/// 系统是否开启「降低透明度」（辅助功能 → 显示）。开启时应用保持不透明背景。
pub fn prefers_reduced_transparency() -> bool {
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send};

    // SAFETY: 同 prefers_reduced_motion：NSWorkspace 单例的只读 BOOL 属性（macOS 10.10+）。
    unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        if workspace.is_null() {
            return false;
        }
        let reduce: Bool = msg_send![workspace, accessibilityDisplayShouldReduceTransparency];
        reduce.as_bool()
    }
}
