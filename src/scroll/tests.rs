//! 使用合成帧与可控输出回调验证会话；不操作系统剪贴板、键盘或用户的桌面内容。

use super::*;

fn frame(offset: u32) -> CapturedImage {
    let mut bgra = Vec::new();
    for y in offset..offset + 96 {
        for x in 0..64 {
            let h = (y ^ (x * 37)).wrapping_mul(0x9e3779b9);
            bgra.extend_from_slice(&[h as u8, (h >> 8) as u8, (h >> 16) as u8, 255]);
        }
    }
    CapturedImage {
        width: 64,
        height: 96,
        bgra,
        origin_x: -300,
        origin_y: 0,
    }
}

fn session() -> Session {
    let mut session = Session::new(RectI::from_xywh(-300, 0, 64, 96));
    session.sample(Some(frame(0)));
    session.sample(Some(frame(40)));
    session
}

#[test]
fn status_recovers_temporarily_and_idle_never_requests_output() {
    let mut session = session();
    for _ in 0..45 {
        assert_eq!(
            session.sample(Some(frame(40))),
            Some(StitchOutcome::Unchanged)
        );
        assert!(session.pending.is_none());
    }
    assert_eq!(session.status, Status::Ready);
    assert!(session.status_text(false).contains("64 × 136"));
    session.sample(None);
    assert_eq!(session.status, Status::Unavailable);
    assert_eq!(session.stitcher.image().unwrap().height, 136);
    session.sample(Some(frame(20)));
    assert!(matches!(session.status, Status::Recovered(_)));
    assert_eq!(session.stitcher.image().unwrap().height, 116);
    let later = Instant::now() + Duration::from_secs(1);
    assert_eq!(
        session.status.next(Some(StitchOutcome::Unchanged), later),
        Status::Ready
    );
    assert_eq!(Status::Lost.color(), Status::Limit.color());
    assert_ne!(Status::Unavailable.color(), Status::Ready.color());
}

#[test]
fn finishing_waits_for_the_last_two_stationary_samples() {
    let mut pending = Pending::new(Command::Copy);
    let mut session = session();
    for end in [40, 55, 55, 58, 58] {
        assert!(!pending.settled(session.sample(Some(frame(end)))));
    }
    assert!(pending.settled(session.sample(Some(frame(58)))));
    assert_eq!(session.stitcher.image().unwrap().height, 154);
}

#[test]
fn partial_output_requires_explicit_confirmation_and_can_resume() {
    let mut session = session();
    session.sample(Some(frame(555)));
    assert_eq!(session.status, Status::Lost);
    for state in [Status::Lost, Status::Unavailable] {
        session.status = state;
        assert!(session
            .attempt(Command::Copy, || false, |_| unreachable!())
            .unwrap()
            .is_none());
        let partial = session
            .attempt(
                Command::Copy,
                || true,
                |output| {
                    let CaptureOutput::CopyToClipboard(img) = output else {
                        panic!()
                    };
                    Ok(Some(Rc::new(img)))
                },
            )
            .unwrap()
            .unwrap();
        assert_eq!(partial.height, 136);
    }
    session.sample(Some(frame(60)));
    assert!(matches!(session.status, Status::Recovered(_)));
    assert_eq!(session.stitcher.image().unwrap().height, 156);
}

#[test]
fn failed_deliveries_and_cancelled_dialog_leave_the_session_intact() {
    let mut session = session();
    let before = session.stitcher.snapshot().unwrap();
    for action in [Command::Save, Command::Pin, Command::Copy] {
        assert!(session
            .attempt(action, || unreachable!(), |_| Err("输出失败".into()))
            .is_err());
        assert_eq!(session.stitcher.snapshot().unwrap(), before);
    }
    assert!(session
        .attempt(Command::Save, || unreachable!(), |_| Ok(None))
        .unwrap()
        .is_none());
    session.sample(Some(frame(14)));
    let delivered = session
        .attempt(
            Command::Pin,
            || unreachable!(),
            |output| {
                let CaptureOutput::PinToScreen {
                    image,
                    screen_x,
                    screen_y,
                } = output
                else {
                    panic!()
                };
                assert_eq!((screen_x, screen_y), (-268, 48));
                Ok(Some(Rc::new(image)))
            },
        )
        .unwrap()
        .unwrap();
    assert_eq!(delivered.height, 110);
    assert!(session
        .attempt(Command::Cancel, || unreachable!(), |_| unreachable!())
        .unwrap()
        .is_none());
}

#[test]
fn empty_gdi_selection_fails_before_desktop_access() {
    use crate::capture::gdi::capture_region_gdi;
    assert!(capture_region_gdi(RectI::new(10, 10, 10, 50)).is_err());
    assert!(capture_region_gdi(RectI::new(10, 50, 50, 50)).is_err());
}

#[test]
fn lost_focus_while_finishing_does_not_open_a_dialog_in_another_app() {
    let mut session = session();
    session.pending = Some(Pending::new(Command::Save));
    session.sample(None);
    assert!(session.pending.is_none());
    assert_eq!(session.status, Status::Unavailable);
    assert_eq!(session.stitcher.image().unwrap().height, 136);
}

#[test]
#[ignore = "短暂显示无焦点窗口，使用合成帧和线程内命令测试长截图会话"]
fn native_session_retries_save_and_shrinks_before_final_delivery() {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        IsWindow, IsWindowVisible, PostMessageW, WM_COMMAND,
    };

    let mut ticks = 0;
    let mut attempts = 0;
    let mut handles = [HWND::default(); 3];
    let delivered = run_session(
        RectI::from_xywh(60, 60, 64, 96),
        Some(frame(0)),
        // 空目标禁用系统快捷键，所有命令只投递到本次测试自己的窗口。
        HWND::default(),
        |windows| {
            handles = windows;
            let bar = windows[1];
            ticks += 1;
            assert!(ticks < 16, "超出测试采样次数");
            assert!(unsafe { IsWindowVisible(bar).as_bool() });
            let send = |id| unsafe {
                PostMessageW(bar, WM_COMMAND, WPARAM(id), LPARAM(0)).unwrap();
            };
            match ticks {
                1 => send(2), // 先尝试保存
                4 => send(1), // 取消保存后改用复制
                _ => {}
            }
            Some(frame(match ticks {
                1..=3 => 40,
                4 => 25,
                _ => 17,
            }))
        },
        |output| {
            attempts += 1;
            match output {
                CaptureOutput::SaveToFile(image) => {
                    assert_eq!(image.height, 136);
                    Ok(None)
                }
                CaptureOutput::CopyToClipboard(image) => Ok(Some(Rc::new(image))),
                _ => unreachable!(),
            }
        },
    )
    .unwrap()
    .unwrap();
    assert_eq!(delivered.height, 113);
    assert_eq!(attempts, 2);
    for window in handles {
        assert!(!unsafe { IsWindow(window).as_bool() });
    }
}
