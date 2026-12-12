//! 普通截图和滚动长截图共用的输出流程。只有输出成功的最终图像才能成为下一次贴图的来源。
use crate::platform::tray;
use crate::types::CapturedImage;
use std::path::PathBuf;
use std::rc::Rc;

pub enum CaptureOutput {
    Cancelled,
    CopyToClipboard(CapturedImage),
    SaveToFile(CapturedImage),
    PinToScreen {
        image: CapturedImage,
        screen_x: i32,
        screen_y: i32,
    },
}

impl CaptureOutput {
    /// 只执行选中的输出操作；返回成功交付的图像。取消返回 `Ok(None)`，写入失败保留错误供重试提示。
    /// 直接贴图时，窗口与最近截图共享同一份像素，避免复制整张长图。
    pub fn deliver(
        self,
        jpeg_quality: u8,
        choose_path: impl FnOnce() -> Option<PathBuf>,
        copy: impl FnOnce(&CapturedImage) -> Result<(), String>,
        pin: impl FnOnce(Rc<CapturedImage>, i32, i32) -> Result<(), String>,
    ) -> Result<Option<Rc<CapturedImage>>, String> {
        let image = match self {
            Self::Cancelled => return Ok(None),
            Self::SaveToFile(image) => {
                let Some(path) = choose_path() else {
                    return Ok(None);
                };
                tray::save_image_to_file(&image, &path, jpeg_quality)?;
                image
            }
            Self::CopyToClipboard(image) => {
                copy(&image)?;
                image
            }
            Self::PinToScreen {
                image,
                screen_x,
                screen_y,
            } => {
                let image = Rc::new(image);
                pin(Rc::clone(&image), screen_x, screen_y)?;
                return Ok(Some(image));
            }
        };
        Ok(Some(Rc::new(image)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn pixel() -> CapturedImage {
        CapturedImage {
            origin_x: 0,
            origin_y: 0,
            width: 1,
            height: 1,
            bgra: vec![120, 64, 220, 255],
        }
    }

    #[test]
    fn shutter_requires_a_written_image() {
        let dir = std::env::temp_dir().join(format!("glimpt_save_{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("pixel.png");
        let save = |selection| {
            CaptureOutput::SaveToFile(pixel()).deliver(
                92,
                || selection,
                |_| unreachable!(),
                |_, _, _| unreachable!(),
            )
        };
        assert_eq!(save(Some(path.clone())).unwrap().as_deref(), Some(&pixel()));
        let saved = CapturedImage::decode_png(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved.bgra, pixel().bgra);
        assert_eq!(save(None), Ok(None));
        assert!(save(Some(dir.clone())).is_err());
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn shutter_tracks_the_clipboard_result() {
        for (result, delivered) in [(Ok(()), true), (Err("clipboard busy".into()), false)] {
            let copied = CaptureOutput::CopyToClipboard(pixel()).deliver(
                92,
                || unreachable!(),
                |image| {
                    assert_eq!(image.bgra, pixel().bgra);
                    result
                },
                |_, _, _| unreachable!(),
            );
            assert_eq!(copied.is_ok(), delivered);
            assert_eq!(
                copied.ok().flatten().as_deref(),
                delivered.then_some(&pixel())
            );
        }
    }

    #[test]
    fn shutter_requires_a_new_pin_at_the_requested_position() {
        for (result, delivered) in [(Ok(()), true), (Err("window unavailable".into()), false)] {
            let mut window_image = None;
            let pinned = CaptureOutput::PinToScreen {
                image: pixel(),
                screen_x: -120,
                screen_y: 48,
            }
            .deliver(
                92,
                || unreachable!(),
                |_| unreachable!(),
                |image, x, y| {
                    assert_eq!(image.bgra, pixel().bgra);
                    assert_eq!((x, y), (-120, 48));
                    window_image = Some(image);
                    result
                },
            );
            assert_eq!(pinned.is_ok(), delivered);
            if let Ok(Some(image)) = pinned {
                assert!(Rc::ptr_eq(&image, &window_image.unwrap()));
            }
        }
    }

    #[test]
    fn cancellation_skips_output_and_feedback() {
        assert!(CaptureOutput::Cancelled
            .deliver(
                92,
                || unreachable!(),
                |_| unreachable!(),
                |_, _, _| unreachable!(),
            )
            .unwrap()
            .is_none());
    }
}
