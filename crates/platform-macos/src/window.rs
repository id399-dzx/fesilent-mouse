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

/// 把 `ns_view` 所在窗口设为穿越提示浮层：最高显示层级（屏保层，盖过菜单栏、Dock
/// 与全屏应用）、出现在所有桌面空间、鼠标事件完全穿透、无阴影、透明。成功返回 `true`。
///
/// 调用方约定同 [`install_window_material`]：主线程、`ns_view` 为有效内容视图，
/// 窗口已按透明创建。
pub fn configure_overlay(ns_view: *mut c_void) -> bool {
    use objc2_app_kit::{NSColor, NSWindowCollectionBehavior};

    if ns_view.is_null() {
        return false;
    }
    // SAFETY: 按约定，ns_view 为主线程上有效的 NSView*；仅借用不转移所有权。
    let view = unsafe { &*(ns_view as *const NSView) };
    let Some(window) = view.window() else {
        return false;
    };
    /// `NSScreenSaverWindowLevel`（= kCGScreenSaverWindowLevel）。
    const SCREEN_SAVER_LEVEL: isize = 1000;
    window.setLevel(SCREEN_SAVER_LEVEL);
    window.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::Stationary
            | NSWindowCollectionBehavior::FullScreenAuxiliary
            | NSWindowCollectionBehavior::IgnoresCycle,
    );
    window.setIgnoresMouseEvents(true);
    window.setHasShadow(false);
    window.setOpaque(false);
    window.setBackgroundColor(Some(&NSColor::clearColor()));
    true
}

/// 把 `ns_view` 所在窗口设为跨屏拖放的「接收窗口」：与浮层同层级、出现在所有桌面空间、
/// 无阴影，但**接受**鼠标与拖放，背景几乎透明（alpha 0.02，完全透明的像素不参与命中）。
/// 约定同 [`configure_overlay`]。
pub fn configure_drop_catcher(ns_view: *mut c_void) -> bool {
    use objc2_app_kit::{NSColor, NSWindowCollectionBehavior};

    if ns_view.is_null() {
        return false;
    }
    // SAFETY: 按约定，ns_view 为主线程上有效的 NSView*；仅借用不转移所有权。
    let view = unsafe { &*(ns_view as *const NSView) };
    let Some(window) = view.window() else {
        return false;
    };
    const SCREEN_SAVER_LEVEL: isize = 1000;
    window.setLevel(SCREEN_SAVER_LEVEL);
    window.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::Stationary
            | NSWindowCollectionBehavior::FullScreenAuxiliary
            | NSWindowCollectionBehavior::IgnoresCycle,
    );
    window.setIgnoresMouseEvents(false);
    window.setHasShadow(false);
    window.setOpaque(false);
    window.setBackgroundColor(Some(&NSColor::colorWithWhite_alpha(1.0, 0.02)));
    true
}

/// 查询 macOS 当前系统外观是否为深色模式（`NSUserDefaults.AppleInterfaceStyle == "Dark"`）。
pub fn system_prefers_dark() -> bool {
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;

    // SAFETY: AppKit/Foundation 已链接；读取 `NSUserDefaults.standardUserDefaults` 只读键值。
    unsafe {
        let defaults: *mut AnyObject = msg_send![class!(NSUserDefaults), standardUserDefaults];
        if defaults.is_null() {
            return false;
        }
        let key = NSString::from_str("AppleInterfaceStyle");
        let val: *mut NSString = msg_send![defaults, stringForKey: &*key];
        if val.is_null() {
            return false;
        }
        (*val).to_string().eq_ignore_ascii_case("Dark")
    }
}

/// 动态切换指定窗口的浅色/深色原生外观（同步改变底层 `NSVisualEffectView` 的浅/深磨砂玻璃）。
pub fn set_window_appearance_dark(ns_view: *mut c_void, dark: bool) {
    use objc2_app_kit::{
        NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
    };

    if ns_view.is_null() {
        return;
    }
    // SAFETY: 按约定，ns_view 为主线程上有效的 NSView*；NSAppearanceName* 为 AppKit 导出常量。
    unsafe {
        let view = &*(ns_view as *const NSView);
        let Some(window) = view.window() else {
            return;
        };
        let name = if dark {
            NSAppearanceNameDarkAqua
        } else {
            NSAppearanceNameAqua
        };
        if let Some(appearance) = NSAppearance::appearanceNamed(name) {
            window.setAppearance(Some(&appearance));
        }
    }
}

/// 查询当前前台应用名称与是否处于全屏独占态（用于全屏/按应用自动防误触锁定）。
///
/// 仅读取公开应用名与在屏窗口几何，不触碰窗口标题或录屏权限。
pub fn foreground_app_state() -> (Option<String>, bool) {
    use core_foundation::array::{CFArrayGetCount, CFArrayGetValueAtIndex, CFArrayRef};
    use core_foundation::base::{CFRelease, TCFType};
    use core_foundation::dictionary::{CFDictionaryGetValueIfPresent, CFDictionaryRef};
    use core_foundation::number::{CFNumberGetValue, CFNumberRef, kCFNumberSInt32Type};
    use core_foundation::string::CFString;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct CGRect {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
    }
    #[allow(clashing_extern_declarations)]
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGMainDisplayID() -> u32;
        fn CGDisplayBounds(display: u32) -> CGRect;
        fn CGWindowListCopyWindowInfo(option: u32, relative_to: u32) -> CFArrayRef;
        fn CGRectMakeWithDictionaryRepresentation(dict: CFDictionaryRef, rect: *mut CGRect)
        -> bool;
    }

    let self_pid = std::process::id() as i32;
    // SAFETY: 读取 NSWorkspace 前台应用名与 PID（只读标量/字符串，不跨线程持有对象）。
    let (name, pid) = unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        if workspace.is_null() {
            return (None, false);
        }
        let app: *mut AnyObject = msg_send![workspace, frontmostApplication];
        if app.is_null() {
            return (None, false);
        }
        let pid: i32 = msg_send![app, processIdentifier];
        let ns_name: *mut NSString = msg_send![app, localizedName];
        let name = if ns_name.is_null() {
            None
        } else {
            Some((*ns_name).to_string())
        };
        (name, pid)
    };
    if pid <= 0 || pid == self_pid {
        return (name, false);
    }
    if name
        .as_deref()
        .is_some_and(|n| n.eq_ignore_ascii_case("Finder") || n.eq_ignore_ascii_case("Dock"))
    {
        return (name, false);
    }

    // kCGWindowListOptionOnScreenOnly (1) | kCGWindowListExcludeDesktopElements (16)
    // SAFETY: CoreGraphics C API，返回的 CFArray 经本函数末尾显式 CFRelease 释放。
    let fullscreen = unsafe {
        let screen = CGDisplayBounds(CGMainDisplayID());
        if screen.w < 300.0 || screen.h < 200.0 {
            false
        } else {
            let list = CGWindowListCopyWindowInfo(1 | 16, 0);
            if list.is_null() {
                false
            } else {
                let k_pid = CFString::new("kCGWindowOwnerPID");
                let k_layer = CFString::new("kCGWindowLayer");
                let k_bounds = CFString::new("kCGWindowBounds");
                let count = CFArrayGetCount(list);
                let mut found = false;
                for i in 0..count {
                    let dict = CFArrayGetValueAtIndex(list, i) as CFDictionaryRef;
                    if dict.is_null() {
                        continue;
                    }
                    let mut v_pid: *const c_void = std::ptr::null();
                    if CFDictionaryGetValueIfPresent(dict, k_pid.as_CFTypeRef(), &mut v_pid) == 0
                        || v_pid.is_null()
                    {
                        continue;
                    }
                    let mut w_pid: i32 = 0;
                    if !CFNumberGetValue(
                        v_pid as CFNumberRef,
                        kCFNumberSInt32Type,
                        (&mut w_pid as *mut i32).cast::<c_void>(),
                    ) || w_pid != pid
                    {
                        continue;
                    }
                    let mut v_layer: *const c_void = std::ptr::null();
                    let mut layer: i32 = 0;
                    if CFDictionaryGetValueIfPresent(dict, k_layer.as_CFTypeRef(), &mut v_layer)
                        != 0
                        && !v_layer.is_null()
                    {
                        let _ = CFNumberGetValue(
                            v_layer as CFNumberRef,
                            kCFNumberSInt32Type,
                            (&mut layer as *mut i32).cast::<c_void>(),
                        );
                    }
                    if layer != 0 {
                        continue;
                    }
                    let mut v_bounds: *const c_void = std::ptr::null();
                    if CFDictionaryGetValueIfPresent(dict, k_bounds.as_CFTypeRef(), &mut v_bounds)
                        != 0
                        && !v_bounds.is_null()
                    {
                        let mut rect = CGRect::default();
                        if CGRectMakeWithDictionaryRepresentation(
                            v_bounds as CFDictionaryRef,
                            &mut rect,
                        ) && rect.w >= screen.w - 2.0
                            && rect.h >= screen.h - 2.0
                        {
                            found = true;
                            break;
                        }
                    }
                }
                CFRelease(list.cast());
                found
            }
        }
    };
    (name, fullscreen)
}

/// 隐藏浮层（`orderOut`），不影响其他窗口与焦点。主线程调用，约定同上。
pub fn order_out(ns_view: *mut c_void) {
    if ns_view.is_null() {
        return;
    }
    // SAFETY: 按约定，ns_view 为主线程上有效的 NSView*；仅借用不转移所有权。
    let view = unsafe { &*(ns_view as *const NSView) };
    if let Some(window) = view.window() {
        window.orderOut(None);
    }
}

/// 记录展开顶部状态胶囊之前的前台应用 PID，收起或一键直贴时把键盘焦点交回原应用。
static PREV_FRONT_PID: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

/// 把 `ns_view` 所在窗口设为顶部磨砂玻璃状态胶囊：
/// 浮动在常规窗口之上（`NSStatusWindowLevel`）、所有桌面空间可见、透明、接受鼠标交互，
/// 并在内容视图下方铺设带圆角遮罩的原生 `NSVisualEffectView` 实时磨砂模糊与原生柔和投影。
/// 主线程调用，约定同 [`configure_overlay`]。
pub fn configure_capsule(ns_view: *mut c_void) -> bool {
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{MainThreadMarker, MainThreadOnly, msg_send};
    use objc2_app_kit::{
        NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAutoresizingMaskOptions,
        NSColor, NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState,
        NSVisualEffectView, NSWindowCollectionBehavior, NSWindowOrderingMode,
    };

    if ns_view.is_null() {
        return false;
    }
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    // SAFETY: 按约定，ns_view 为主线程上有效的 NSView*；仅借用不转移所有权。
    let view = unsafe { &*(ns_view as *const NSView) };
    let Some(window) = view.window() else {
        return false;
    };
    /// `NSStatusWindowLevel`（= 25）：位于常规窗口之上，贴合顶部状态区。
    const STATUS_LEVEL: isize = 25;
    window.setLevel(STATUS_LEVEL);
    window.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::Stationary
            | NSWindowCollectionBehavior::FullScreenAuxiliary
            | NSWindowCollectionBehavior::IgnoresCycle,
    );
    window.setIgnoresMouseEvents(false);
    window.setOpaque(false);
    window.setBackgroundColor(Some(&NSColor::clearColor()));
    window.setHasShadow(true);

    // 铺设原生实时液态磨砂玻璃背景并裁切为圆角（Sidebar + 0.72 透明度，比 Popover 更清透）
    // SAFETY: 主线程读取内容视图的父视图并向其插入原生效果视图与设置 CALayer 圆角。
    if let Some(frame_view) = unsafe { view.superview() } {
        let effect: Retained<NSVisualEffectView> =
            NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), frame_view.bounds());
        effect.setMaterial(NSVisualEffectMaterial::Sidebar);
        effect.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
        effect.setState(NSVisualEffectState::Active);
        effect.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        // SAFETY: `setAlphaValue:`、`setWantsLayer:` 与 `layer` 属性均为 AppKit/QuartzCore 标准接口。
        unsafe {
            let eff_obj: *mut AnyObject = Retained::as_ptr(&effect) as *mut AnyObject;
            let _: () = msg_send![eff_obj, setAlphaValue: 0.72_f64];
            let _: () = msg_send![eff_obj, setWantsLayer: Bool::YES];
            let layer: *mut AnyObject = msg_send![eff_obj, layer];
            if !layer.is_null() {
                let _: () = msg_send![layer, setCornerRadius: 16.0_f64];
                let _: () = msg_send![layer, setMasksToBounds: Bool::YES];
            }
        }
        frame_view.addSubview_positioned_relativeTo(
            &effect,
            NSWindowOrderingMode::Below,
            Some(view),
        );
        // SAFETY: NSAppearanceNameAqua 为 AppKit 导出的全局常量，进程生命周期内有效。
        let aqua = unsafe { NSAppearanceNameAqua };
        if let Some(appearance) = NSAppearance::appearanceNamed(aqua) {
            window.setAppearance(Some(&appearance));
        }
    }
    true
}

/// 设置 `ns_view` 所在窗口的整体透明度（0–1），连原生毛玻璃与阴影一起，由窗口服务器合成。
/// 主线程调用，约定同 [`configure_overlay`]。
pub fn set_window_alpha(ns_view: *mut c_void, alpha: f64) {
    if ns_view.is_null() {
        return;
    }
    // SAFETY: 按约定，ns_view 为主线程上有效的 NSView*；仅借用不转移所有权。
    let view = unsafe { &*(ns_view as *const NSView) };
    if let Some(window) = view.window() {
        window.setAlphaValue(alpha.clamp(0.0, 1.0));
    }
}

/// 胶囊在收起态/微提示态/展开态之间切换时，同步更新底层磨砂玻璃的圆角半径并刷新系统投影。
pub fn set_capsule_corner_radius(ns_view: *mut c_void, radius: f64) {
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send};

    if ns_view.is_null() {
        return;
    }
    // SAFETY: 按约定，ns_view 为主线程上有效的 NSView*；遍历其父视图中的 NSVisualEffectView 更新圆角。
    unsafe {
        let view = &*(ns_view as *const NSView);
        let Some(window) = view.window() else {
            return;
        };
        let Some(frame_view) = view.superview() else {
            return;
        };
        let subviews = frame_view.subviews();
        let vev_class = class!(NSVisualEffectView);
        for i in 0..subviews.count() {
            let sub = subviews.objectAtIndex(i);
            let sub_ptr: *const NSView = objc2::rc::Retained::as_ptr(&sub);
            let sub_obj = sub_ptr as *mut AnyObject;
            let is_vev: Bool = msg_send![sub_obj, isKindOfClass: vev_class];
            if is_vev.as_bool() {
                let _: () = msg_send![sub_obj, setWantsLayer: Bool::YES];
                let layer: *mut AnyObject = msg_send![sub_obj, layer];
                if !layer.is_null() {
                    let _: () = msg_send![layer, setCornerRadius: radius];
                    let _: () = msg_send![layer, setMasksToBounds: Bool::YES];
                }
            }
        }
        let win_ptr: *const objc2_app_kit::NSWindow = objc2::rc::Retained::as_ptr(&window);
        let _: () = msg_send![win_ptr as *mut AnyObject, invalidateShadow];
    }
}

/// 捕获展开胶囊之前的前台应用 PID（忽略本进程自身）。须在主线程调用。
pub fn capture_previous_app() {
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};

    let self_pid = std::process::id() as i32;
    // SAFETY: AppKit 已链接；`NSWorkspace.sharedWorkspace.frontmostApplication` 为只读对象指针，
    // 在本次调用内读取其 `processIdentifier` 标量，不跨线程或长期持有指针。
    unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        if workspace.is_null() {
            return;
        }
        let app: *mut AnyObject = msg_send![workspace, frontmostApplication];
        if app.is_null() {
            return;
        }
        let pid: i32 = msg_send![app, processIdentifier];
        if pid > 0 && pid != self_pid {
            PREV_FRONT_PID.store(pid, std::sync::atomic::Ordering::Release);
        }
    }
}

/// 激活胶囊窗口以接收键盘输入（搜索框打字 / 方向键导航 / Esc 收起）。须在主线程调用。
pub fn focus_capsule(ns_view: *mut c_void) {
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send};

    if ns_view.is_null() {
        return;
    }
    capture_previous_app();
    // SAFETY: 按约定，ns_view 为主线程上有效的 NSView*；激活本应用并将胶囊窗置为 key window。
    unsafe {
        let ns_app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        if !ns_app.is_null() {
            let _: () = msg_send![ns_app, activateIgnoringOtherApps: Bool::YES];
        }
        let view = &*(ns_view as *const NSView);
        if let Some(window) = view.window() {
            window.makeKeyAndOrderFront(None);
        }
    }
}

/// 把键盘焦点归还给展开胶囊前的前台应用（用于收起与一键直贴）。须在主线程调用。
pub fn restore_previous_app() {
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send};

    let pid = PREV_FRONT_PID.swap(0, std::sync::atomic::Ordering::AcqRel);
    if pid <= 0 {
        return;
    }
    // SAFETY: `NSRunningApplication.runningApplicationWithProcessIdentifier:` 按系统 PID 查找，
    // 返回空指针时跳过；`NSApplicationActivateIgnoringOtherApps = 1 << 1`。
    unsafe {
        let app: *mut AnyObject = msg_send![
            class!(NSRunningApplication),
            runningApplicationWithProcessIdentifier: pid
        ];
        if !app.is_null() {
            let opts: usize = 1 << 1;
            let _: Bool = msg_send![app, activateWithOptions: opts];
        }
    }
}

/// 当前鼠标光标位置（全局点坐标，左上原点，与 winit 逻辑坐标一致）。
pub fn cursor_position() -> Option<(f64, f64)> {
    use std::ffi::c_void as Void;

    #[repr(C)]
    struct CGPoint {
        x: f64,
        y: f64,
    }
    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn CGEventCreate(source: *const Void) -> *mut Void;
        fn CGEventGetLocation(event: *mut Void) -> CGPoint;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(cf: *const Void);
    }
    // SAFETY: 传空事件源创建一个空事件只用来读取当前光标位置；非空才读取，
    // 读取后立即 CFRelease 释放本函数持有的唯一引用。
    unsafe {
        let event = CGEventCreate(std::ptr::null());
        if event.is_null() {
            return None;
        }
        let p = CGEventGetLocation(event);
        CFRelease(event);
        (p.x.is_finite() && p.y.is_finite()).then_some((p.x, p.y))
    }
}
