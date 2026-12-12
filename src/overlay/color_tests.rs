//! 用合成像素和隐藏窗口验证截图快捷键，不发送桌面输入或读写用户剪贴板。

use super::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_C, VK_K};

fn pixel() -> CapturedImage {
    CapturedImage {
        origin_x: 474,
        origin_y: 1080,
        width: 1,
        height: 1,
        bgra: vec![247, 245, 245, 255],
    }
}

#[test]
fn color_before_selection_in_both_modes() {
    let image = pixel();
    let detector = WindowDetector::default();
    let cfg = AppConfig::default();
    for scroll in [false, true] {
        for rgb in [false, true] {
            let written = RefCell::new(Vec::new());
            let copy = |value: &str| {
                written.borrow_mut().push(value.to_string());
                Ok(())
            };
            let mut overlay = OverlayController::new(&image, &detector, &cfg, scroll, &copy);
            if rgb {
                overlay.handle_key(VK_SHIFT, LPARAM(1), false, true, false);
                overlay.on_key_up(VK_SHIFT);
            }
            assert!(
                overlay.handle_key(VK_C, LPARAM(1), false, false, false),
                "scroll={scroll}, rgb={rgb}"
            );
            let Some(OverlayAction::ColorCopied(text)) = overlay.result else {
                panic!("未生成取色请求");
            };
            assert_eq!(text, if rgb { "245, 245, 247" } else { "#F5F5F7" });
            assert_eq!(written.into_inner(), [text]);
        }
    }
}

#[test]
fn color_ime_processed_key_is_resolved_before_translation_only_in_capture() {
    let image = pixel();
    let detector = WindowDetector::default();
    let cfg = AppConfig::default();
    for scroll in [false, true] {
        let mut overlay = OverlayController::new(&image, &detector, &cfg, scroll, &|_| Ok(()));
        let mut msg = MSG {
            hwnd: overlay.hwnd,
            message: WM_KEYDOWN,
            wParam: WPARAM(VK_PROCESSKEY.0.into()),
            lParam: LPARAM(1),
            ..Default::default()
        };
        let mut other = MSG {
            hwnd: HWND(std::ptr::dangling_mut()),
            ..msg
        };
        assert!(overlay.should_translate(&mut other, |_| panic!("不应接管其他窗口")));
        if !scroll {
            overlay.active_tool = AnnotationTool::Text;
            overlay.begin_annotation_at(PointI::new(0, 0));
            assert!(overlay.should_translate(&mut msg, |_| panic!("文字输入应交给 IME")));
            overlay.cancel_text_if_editing();
        }
        assert!(!overlay.should_translate(&mut msg, |_| VK_C.0.into()));
        let key = VIRTUAL_KEY(msg.wParam.0 as u16);
        assert!(overlay.handle_key(key, msg.lParam, false, false, false));
        assert!(matches!(overlay.result, Some(OverlayAction::ColorCopied(s)) if s == "#F5F5F7"));
    }
}

#[test]
fn color_clipboard_failure_preserves_selection_for_retry_or_cancel() {
    let image = pixel();
    let detector = WindowDetector::default();
    let cfg = AppConfig::default();
    for scroll in [false, true] {
        for retry in [false, true] {
            let busy = std::cell::Cell::new(true);
            let copy = |_: &str| {
                if busy.replace(false) {
                    Err("剪贴板被占用，请重试".into())
                } else {
                    Ok(())
                }
            };
            let mut overlay = OverlayController::new(&image, &detector, &cfg, scroll, &copy);
            let selection = (!scroll).then(|| RectI::new(0, 0, 1, 1));
            overlay.selection = selection;
            assert!(overlay.handle_key(VK_C, LPARAM(1), false, false, false));
            assert!(overlay.result.is_none(), "写入失败不应关闭截图层");
            assert_eq!(overlay.selection, selection);
            assert_eq!(overlay.color_error.as_deref(), Some("剪贴板被占用，请重试"));
            if retry {
                assert!(overlay.handle_key(VK_C, LPARAM(1), false, false, false));
                assert!(
                    matches!(overlay.result, Some(OverlayAction::ColorCopied(s)) if s == "#F5F5F7")
                );
            } else {
                assert!(overlay.on_key_down(VK_ESCAPE, LPARAM(1)));
                assert!(matches!(overlay.result, Some(OverlayAction::Cancelled)));
            }
        }
    }
}

#[test]
fn color_failure_while_selecting_does_not_start_scrolling_on_release() {
    let image = CapturedImage {
        width: 4,
        height: 4,
        bgra: vec![255; 64],
        ..pixel()
    };
    let detector = WindowDetector::default();
    let cfg = AppConfig::default();
    let mut overlay =
        OverlayController::new(&image, &detector, &cfg, true, &|_| Err("请重试".into()));
    let rect = RectI::new(0, 0, 3, 3);
    overlay.selection = Some(rect);
    overlay.drag_mode = DragMode::Selecting {
        anchor: PointI::new(0, 0),
        moved: true,
    };
    overlay.handle_key(VK_C, LPARAM(1), false, false, false);
    overlay.on_lbutton_up(PointI::new(3, 3));
    assert!(
        overlay.result.is_none(),
        "取色失败后松开鼠标不应自动进入拼接"
    );
    assert_eq!(overlay.selection, Some(rect));
    overlay.handle_key(VK_RETURN, LPARAM(1), false, false, false);
    assert!(matches!(
        overlay.result,
        Some(OverlayAction::StartScrollCapture { .. })
    ));
}

#[test]
fn color_binding_is_exact_and_does_not_change_image_copy() {
    let image = pixel();
    let detector = WindowDetector::default();
    let cfg = AppConfig {
        copy_color_hotkey: "Shift+K".into(),
        ..Default::default()
    };
    for scroll in [false, true] {
        let mut overlay = OverlayController::new(&image, &detector, &cfg, scroll, &|_| Ok(()));
        assert!(!overlay.handle_key(VK_C, LPARAM(1), false, false, false));
        assert!(!overlay.handle_key(VK_K, LPARAM(1), false, false, false));
        overlay.handle_key(VK_SHIFT, LPARAM(1), false, true, false);
        assert!(overlay.handle_key(VK_K, LPARAM(1), false, true, false));
        assert!(matches!(overlay.result, Some(OverlayAction::ColorCopied(s)) if s == "#F5F5F7"));
    }
    let cfg = AppConfig::default();
    let mut overlay =
        OverlayController::new(&image, &detector, &cfg, false, &|_| panic!("不应取色"));
    overlay.selection = Some(RectI::new(0, 0, 1, 1));
    assert!(overlay.handle_key(VK_C, LPARAM(1), true, false, false));
    assert!(matches!(
        overlay.result,
        Some(OverlayAction::Output(CaptureOutput::CopyToClipboard(_)))
    ));
}

fn has_ime(hwnd: HWND) -> bool {
    let imm = imm32_api().unwrap();
    unsafe {
        let context = (imm.get_context)(hwnd);
        if context == 0 {
            return false;
        }
        (imm.release_context)(hwnd, context);
        true
    }
}

#[test]
fn color_shortcut_has_no_ime_outside_text_editing() {
    let image = pixel();
    let detector = WindowDetector::default();
    let cfg = AppConfig::default();
    let overlay = RefCell::new(OverlayController::new(
        &image,
        &detector,
        &cfg,
        false,
        &|_| Ok(()),
    ));
    // 不显示窗口或获取焦点。只对测试线程上的实际截图窗口过程检查输入上下文。
    let hwnd = unsafe {
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(overlay_wnd_proc),
            hInstance: GetModuleHandleW(None).unwrap().into(),
            lpszClassName: w!("GlimptColorImeTest"),
            ..Default::default()
        };
        assert_ne!(RegisterClassExW(&class), 0);
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class.lpszClassName,
            None,
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            class.hInstance,
            Some(std::ptr::from_ref(&overlay).cast()),
        )
        .unwrap()
    };
    let mut ctrl = overlay.borrow_mut();
    assert_eq!(ctrl.hwnd, hwnd);
    let has_default_ime = ctrl.detached_ime.is_some_and(|ctx| ctx != 0);
    let before = has_ime(hwnd);
    ctrl.active_tool = AnnotationTool::Text;
    ctrl.begin_annotation_at(PointI::new(0, 0));
    let typing = has_ime(hwnd);
    let intercepted = ctrl.on_key_down(VK_C, LPARAM(1));
    ctrl.on_char('c' as u32);
    ctrl.on_char('色' as u32);
    let entered = matches!(ctrl.doc.active().map(|a| &a.kind), Some(AnnotationKind::Text { text, .. }) if text == "c色");
    ctrl.commit_text_if_editing();
    let after = has_ime(hwnd);
    drop(ctrl);
    unsafe { DestroyWindow(hwnd).unwrap() };
    assert!(
        !before && !after,
        "取色时存在 IME 上下文：编辑前={before}, 编辑时={typing}, 编辑后={after}"
    );
    assert_eq!(typing, has_default_ime, "编辑文字时应恢复原输入上下文");
    assert!(!intercepted && entered);
}
