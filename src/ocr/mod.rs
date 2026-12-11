//! Windows native offline OCR powered by `Windows.Media.Ocr`.

use std::thread;

use windows::core::HSTRING;
use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};

use crate::types::CapturedImage;

/// RAII guard for WinRT multithreaded apartment initialization on a dedicated worker thread.
struct WinRtMtaGuard {
    initialized: bool,
}

impl WinRtMtaGuard {
    fn init() -> Self {
        let initialized = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok();
        Self { initialized }
    }
}

impl Drop for WinRtMtaGuard {
    fn drop(&mut self) {
        if self.initialized {
            unsafe {
                RoUninitialize();
            }
        }
    }
}

/// Recognizes text from a BGRA `CapturedImage` using Windows native offline OCR (`Windows.Media.Ocr`).
///
/// Runs WinRT OCR on a short-lived MTA worker thread so calling from an STA UI thread never
/// deadlocks `IAsyncOperation::get()`.
pub fn recognize_image(img: &CapturedImage, lang_hint: &str) -> Result<String, String> {
    validate_image(img)?;

    let width = img.width;
    let height = img.height;
    let bgra = img.bgra.clone();
    let hint = lang_hint.trim().to_string();

    let handle = thread::spawn(move || recognize_on_mta_thread(width, height, bgra, &hint));
    handle
        .join()
        .map_err(|_| "OCR 识别线程异常终止".to_string())?
}

fn validate_image(img: &CapturedImage) -> Result<(), String> {
    if img.width == 0 || img.height == 0 {
        return Err("图片为空，无法进行 OCR 识别".to_string());
    }
    let expected = img
        .stride()
        .checked_mul(img.height as usize)
        .ok_or_else(|| "图片尺寸溢出，无法进行 OCR 识别".to_string())?;
    if img.bgra.len() != expected {
        return Err(format!(
            "无效的 BGRA 图像缓冲区大小：期望 {expected} 字节，实际 {} 字节",
            img.bgra.len()
        ));
    }
    Ok(())
}

fn recognize_on_mta_thread(
    width: u32,
    height: u32,
    bgra: Vec<u8>,
    lang_hint: &str,
) -> Result<String, String> {
    let _rt = WinRtMtaGuard::init();

    let engine = create_ocr_engine(lang_hint)?;
    let max_dim = OcrEngine::MaxImageDimension().unwrap_or(2600).max(64);

    let (ocr_w, ocr_h, prepared_bgra) = prepare_ocr_bgra(width, height, &bgra, max_dim);

    let writer = DataWriter::new().map_err(|e| format!("创建 WinRT DataWriter 失败: {e}"))?;
    writer
        .WriteBytes(&prepared_bgra)
        .map_err(|e| format!("写入图像字节到 WinRT 缓冲区失败: {e}"))?;
    let buffer = writer
        .DetachBuffer()
        .map_err(|e| format!("获取 WinRT IBuffer 失败: {e}"))?;

    let bitmap = SoftwareBitmap::CreateCopyWithAlphaFromBuffer(
        &buffer,
        BitmapPixelFormat::Bgra8,
        ocr_w as i32,
        ocr_h as i32,
        BitmapAlphaMode::Premultiplied,
    )
    .map_err(|e| format!("创建 WinRT SoftwareBitmap 失败: {e}"))?;

    let async_op = engine
        .RecognizeAsync(&bitmap)
        .map_err(|e| format!("启动 OCR 识别失败: {e}"))?;
    let result = async_op
        .get()
        .map_err(|e| format!("等待 OCR 识别结果失败: {e}"))?;

    let lines = result
        .Lines()
        .map_err(|e| format!("读取 OCR 文本行失败: {e}"))?;
    let count = lines
        .Size()
        .map_err(|e| format!("读取 OCR 文本行数量失败: {e}"))?;

    let mut raw_lines = Vec::with_capacity(count as usize);
    for i in 0..count {
        let line = lines
            .GetAt(i)
            .map_err(|e| format!("读取第 {i} 行 OCR 文本失败: {e}"))?;
        let text = line
            .Text()
            .map_err(|e| format!("提取第 {i} 行 OCR 字符串失败: {e}"))?;
        raw_lines.push(text.to_string());
    }

    Ok(format_ocr_lines(&raw_lines))
}

fn try_engine_for_tag(tag: &str) -> Option<OcrEngine> {
    let lang = Language::CreateLanguage(&HSTRING::from(tag)).ok()?;
    OcrEngine::TryCreateFromLanguage(&lang).ok()
}

fn create_ocr_engine(lang_hint: &str) -> Result<OcrEngine, String> {
    let hint = lang_hint.trim();
    if !hint.is_empty() && !hint.eq_ignore_ascii_case("auto") {
        if let Some(engine) = try_engine_for_tag(hint) {
            return Ok(engine);
        }
    }

    if let Ok(engine) = OcrEngine::TryCreateFromUserProfileLanguages() {
        return Ok(engine);
    }

    for fallback in ["zh-Hans-CN", "zh-CN", "en-US"] {
        if let Some(engine) = try_engine_for_tag(fallback) {
            return Ok(engine);
        }
    }

    if let Ok(langs) = OcrEngine::AvailableRecognizerLanguages() {
        let count = langs.Size().unwrap_or(0);
        for i in 0..count {
            if let Ok(lang) = langs.GetAt(i) {
                if let Ok(engine) = OcrEngine::TryCreateFromLanguage(&lang) {
                    return Ok(engine);
                }
            }
        }
    }

    Err(
        "系统未安装可用的 Windows OCR 语言包，请在 Windows 设置 -> 时间和语言 -> 语言 中安装中文或英文语言包"
            .to_string(),
    )
}

/// Composites any transparent BGRA pixels over an opaque white background (valid for
/// `BitmapAlphaMode::Premultiplied` and ideal for OCR contrast) and scales the image down if
/// either dimension exceeds `max_dim`.
pub(crate) fn prepare_ocr_bgra(
    width: u32,
    height: u32,
    bgra: &[u8],
    max_dim: u32,
) -> (u32, u32, Vec<u8>) {
    let max_dim = max_dim.max(1);
    let (dst_w, dst_h) = if width > max_dim || height > max_dim {
        let scale_w = max_dim as f64 / width as f64;
        let scale_h = max_dim as f64 / height as f64;
        let scale = scale_w.min(scale_h);
        (
            ((width as f64 * scale).round() as u32).clamp(1, max_dim),
            ((height as f64 * scale).round() as u32).clamp(1, max_dim),
        )
    } else {
        (width, height)
    };

    let mut out = vec![0u8; (dst_w as usize) * (dst_h as usize) * 4];
    let src_stride = (width as usize) * 4;
    let dst_stride = (dst_w as usize) * 4;

    if dst_w == width && dst_h == height {
        for (src_px, dst_px) in bgra
            .as_chunks::<4>()
            .0
            .iter()
            .zip(out.as_chunks_mut::<4>().0.iter_mut())
        {
            let a = src_px[3] as u16;
            if a == 255 {
                dst_px.copy_from_slice(src_px);
            } else {
                let inv = 255 - a;
                dst_px[0] = ((src_px[0] as u16 * a + 255 * inv + 127) / 255) as u8;
                dst_px[1] = ((src_px[1] as u16 * a + 255 * inv + 127) / 255) as u8;
                dst_px[2] = ((src_px[2] as u16 * a + 255 * inv + 127) / 255) as u8;
                dst_px[3] = 255;
            }
        }
        return (dst_w, dst_h, out);
    }

    for y in 0..dst_h as usize {
        let src_y = ((y as u64 * height as u64) / dst_h as u64).min(height as u64 - 1) as usize;
        let src_row = src_y * src_stride;
        let dst_row = y * dst_stride;
        for x in 0..dst_w as usize {
            let src_x = ((x as u64 * width as u64) / dst_w as u64).min(width as u64 - 1) as usize;
            let s = src_row + src_x * 4;
            let d = dst_row + x * 4;
            let a = bgra[s + 3] as u16;
            if a == 255 {
                out[d..d + 4].copy_from_slice(&bgra[s..s + 4]);
            } else {
                let inv = 255 - a;
                out[d] = ((bgra[s] as u16 * a + 255 * inv + 127) / 255) as u8;
                out[d + 1] = ((bgra[s + 1] as u16 * a + 255 * inv + 127) / 255) as u8;
                out[d + 2] = ((bgra[s + 2] as u16 * a + 255 * inv + 127) / 255) as u8;
                out[d + 3] = 255;
            }
        }
    }

    (dst_w, dst_h, out)
}

/// Returns `true` if `c` is a CJK ideograph, Japanese kana, or Korean Hangul character.
pub(crate) fn is_cjk_char(c: char) -> bool {
    matches!(
        c as u32,
        0x3400..=0x4DBF   // CJK Unified Ideographs Extension A
        | 0x4E00..=0x9FFF // CJK Unified Ideographs
        | 0xF900..=0xFAFF // CJK Compatibility Ideographs
        | 0x3040..=0x309F // Hiragana
        | 0x30A0..=0x30FF // Katakana
        | 0x31F0..=0x31FF // Katakana Phonetic Extensions
        | 0x1100..=0x11FF // Hangul Jamo
        | 0xAC00..=0xD7AF // Hangul Syllables
        | 0x20000..=0x2FA1F // CJK Extensions B..F & Compatibility Supplement
    )
}

/// Returns `true` if `c` is fullwidth CJK punctuation/symbols that should not be separated by
/// artificial OCR spaces from neighboring CJK characters.
fn is_cjk_punct(c: char) -> bool {
    matches!(
        c as u32,
        0x3001..=0x303F   // CJK Symbols and Punctuation (excluding U+3000 ideographic space)
        | 0xFF01..=0xFF60 // Fullwidth ASCII variants & brackets
        | 0xFFE0..=0xFFE6 // Fullwidth symbol variants
    )
}

fn is_cjk_or_punct(c: char) -> bool {
    is_cjk_char(c) || is_cjk_punct(c)
}

/// Cleans a single OCR line by collapsing whitespace runs and removing bogus spaces inserted by
/// Windows OCR between adjacent CJK characters / CJK punctuation while preserving spaces between
/// Latin words and mixed CJK-Latin boundaries.
pub fn clean_ocr_line(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut prev_non_ws: Option<char> = None;
    let mut pending_space = false;

    for ch in line.chars() {
        if ch.is_whitespace() {
            if prev_non_ws.is_some() {
                pending_space = true;
            }
            continue;
        }

        if pending_space {
            if let Some(prev) = prev_non_ws {
                let drop_space = is_cjk_or_punct(prev) && is_cjk_or_punct(ch);
                if !drop_space {
                    out.push(' ');
                }
            }
            pending_space = false;
        }

        out.push(ch);
        prev_non_ws = Some(ch);
    }

    out
}

/// Formats OCR output lines cleanly with smart CJK word-spacing and blank-line removal.
pub fn format_ocr_lines<S: AsRef<str>>(lines: &[S]) -> String {
    let mut cleaned = Vec::with_capacity(lines.len());
    for line in lines {
        let s = clean_ocr_line(line.as_ref());
        if !s.is_empty() {
            cleaned.push(s);
        }
    }
    cleaned.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_ocr_lines_strips_bogus_cjk_spaces() {
        let lines = vec![
            "你 好 世 界".to_string(),
            "这 是 一 段 测 试 文 本 ， 包 含 标 点 ！".to_string(),
        ];
        assert_eq!(
            format_ocr_lines(&lines),
            "你好世界\n这是一段测试文本，包含标点！"
        );
    }

    #[test]
    fn format_ocr_lines_preserves_latin_and_mixed_spacing() {
        let lines = vec![
            "Hello   world   from   Rust".to_string(),
            "欢 迎 使 用 HG Jietu 截 图 工 具".to_string(),
            "  版 本 v1.2 已 发 布  ".to_string(),
        ];
        assert_eq!(
            format_ocr_lines(&lines),
            "Hello world from Rust\n欢迎使用 HG Jietu 截图工具\n版本 v1.2 已发布"
        );
    }

    #[test]
    fn format_ocr_lines_handles_japanese_korean_and_empty_lines() {
        let lines = vec![
            "   ".to_string(),
            "".to_string(),
            "こ ん に ち は 世 界".to_string(),
            "\t\n".to_string(),
            "안 녕 하 세 요".to_string(),
        ];
        assert_eq!(format_ocr_lines(&lines), "こんにちは世界\n안녕하세요");

        let empty: Vec<String> = Vec::new();
        assert_eq!(format_ocr_lines(&empty), "");
    }

    #[test]
    fn recognize_image_rejects_empty_and_malformed_images() {
        let zero_w = CapturedImage {
            origin_x: 0,
            origin_y: 0,
            width: 0,
            height: 10,
            bgra: Vec::new(),
        };
        assert!(recognize_image(&zero_w, "auto").is_err());

        let zero_h = CapturedImage {
            origin_x: 0,
            origin_y: 0,
            width: 10,
            height: 0,
            bgra: Vec::new(),
        };
        assert!(recognize_image(&zero_h, "auto").is_err());

        let malformed = CapturedImage {
            origin_x: 0,
            origin_y: 0,
            width: 4,
            height: 4,
            bgra: vec![0u8; 10],
        };
        assert!(recognize_image(&malformed, "zh-CN").is_err());
    }

    #[test]
    fn prepare_ocr_bgra_composites_alpha_and_downscales() {
        // 2x1: first pixel fully transparent black -> becomes opaque white; second opaque red -> unchanged.
        let src = vec![0, 0, 0, 0, 0, 0, 255, 255];
        let (w, h, out) = prepare_ocr_bgra(2, 1, &src, 2600);
        assert_eq!((w, h), (2, 1));
        assert_eq!(&out[0..4], &[255, 255, 255, 255]);
        assert_eq!(&out[4..8], &[0, 0, 255, 255]);

        // 4000x2000 downscaled to max_dim=2000 -> 2000x1000
        let big = vec![255u8; 40 * 20 * 4];
        let (dw, dh, dout) = prepare_ocr_bgra(40, 20, &big, 20);
        assert_eq!((dw, dh), (20, 10));
        assert_eq!(dout.len(), 20 * 10 * 4);
    }

    #[test]
    fn recognize_image_blank_image_completes_without_deadlock() {
        let blank = CapturedImage {
            origin_x: 0,
            origin_y: 0,
            width: 64,
            height: 32,
            bgra: vec![255u8; 64 * 32 * 4],
        };
        match recognize_image(&blank, "auto") {
            Ok(text) => assert!(text.trim().is_empty()),
            Err(msg) => assert!(!msg.is_empty()),
        }
    }
}
