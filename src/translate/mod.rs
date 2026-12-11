//! Lightweight native Windows translation engine built directly on WinHTTP (`winhttp.dll`)
//! with zero external HTTP client dependencies.

use std::ffi::c_void;
use std::fmt::Write as _;

use serde_json::{json, Value};
use windows::core::{w, PCWSTR};
use windows::Win32::Networking::WinHttp::{
    WinHttpAddRequestHeaders, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
    WinHttpSendRequest, WinHttpSetTimeouts, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
    WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_ADDREQ_FLAG_ADD, WINHTTP_ADDREQ_FLAG_REPLACE,
    WINHTTP_FLAG_SECURE, WINHTTP_OPEN_REQUEST_FLAGS, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_STATUS_CODE,
};

use crate::config::AppConfig;

/// Maximum response payload accepted from translation APIs (4 MiB).
const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
/// Network timeout for DNS resolve, TCP connect, send, and receive (10 seconds).
const HTTP_TIMEOUT_MS: i32 = 10_000;

/// Successful translation output returned by [`translate_text`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranslationResult {
    pub source_lang: String,
    pub target_lang: String,
    pub translated_text: String,
    pub engine: String,
}

/// RAII wrapper for WinHTTP `HINTERNET` handles.
struct HInternetGuard(*mut c_void);

impl HInternetGuard {
    fn new(handle: *mut c_void) -> Option<Self> {
        if handle.is_null() {
            None
        } else {
            Some(Self(handle))
        }
    }

    fn raw(&self) -> *mut c_void {
        self.0
    }
}

impl Drop for HInternetGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

fn is_cjk_script(c: char) -> bool {
    matches!(
        c as u32,
        0x3400..=0x4DBF
        | 0x4E00..=0x9FFF
        | 0xF900..=0xFAFF
        | 0x3040..=0x309F
        | 0x30A0..=0x30FF
        | 0xAC00..=0xD7AF
        | 0x20000..=0x2FA1F
    )
}

fn is_kana(c: char) -> bool {
    matches!(c as u32, 0x3040..=0x30FF | 0x31F0..=0x31FF)
}

fn is_hangul(c: char) -> bool {
    matches!(c as u32, 0xAC00..=0xD7AF | 0x1100..=0x11FF)
}

/// Determines the target language code (`"zh-CN"`, `"en"`, `"ja"`, or `"ko"`) from user
/// configuration and source text composition.
///
/// When `configured_target` is `"auto"` or empty, Chinese/CJK-dominant text (>= 20% CJK characters,
/// or >= 2 CJK characters in short text) targets `"en"`, and everything else targets `"zh-CN"`.
pub fn detect_target_lang(text: &str, configured_target: &str) -> &'static str {
    match configured_target.trim().to_ascii_lowercase().as_str() {
        "zh" | "zh-cn" | "zh_cn" | "zh-hans" | "zh-hans-cn" | "chinese" => "zh-CN",
        "en" | "en-us" | "en_us" | "en-gb" | "english" => "en",
        "ja" | "jp" | "ja-jp" | "japanese" => "ja",
        "ko" | "kr" | "ko-kr" | "korean" => "ko",
        _ => {
            let non_ws = text.chars().filter(|c| !c.is_whitespace()).count();
            if non_ws == 0 {
                return "zh-CN";
            }
            let cjk = text.chars().filter(|&c| is_cjk_script(c)).count();
            if cjk * 5 >= non_ws || (non_ws <= 12 && cjk >= 2) {
                "en"
            } else {
                "zh-CN"
            }
        }
    }
}

/// Infers an explicit source language tag for APIs (such as MyMemory) that reject `"auto"`.
fn infer_source_lang(text: &str, target_lang: &str) -> &'static str {
    let kana = text.chars().filter(|&c| is_kana(c)).count();
    if kana >= 2 && target_lang != "ja" {
        return "ja";
    }
    let hangul = text.chars().filter(|&c| is_hangul(c)).count();
    if hangul >= 2 && target_lang != "ko" {
        return "ko";
    }
    let non_ws = text.chars().filter(|c| !c.is_whitespace()).count();
    let cjk = text.chars().filter(|&c| is_cjk_script(c)).count();
    if non_ws > 0 && (cjk * 5 >= non_ws || (non_ws <= 12 && cjk >= 2)) {
        if target_lang == "zh-CN" {
            "en"
        } else {
            "zh-CN"
        }
    } else if target_lang == "en" {
        "zh-CN"
    } else {
        "en"
    }
}

/// Percent-encodes UTF-8 bytes according to RFC 3986 unreserved characters (`A-Z a-z 0-9 - _ . ~`).
pub fn url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 3 / 2);
    for byte in input.as_bytes() {
        match *byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char);
            }
            b => {
                let _ = write!(&mut out, "%{b:02X}");
            }
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedUrl {
    is_https: bool,
    host: String,
    port: u16,
    path_and_query: String,
}

fn parse_url(url: &str) -> Result<ParsedUrl, String> {
    let trimmed = url.trim();
    let (is_https, rest) = if let Some(r) = trimmed.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        (false, r)
    } else {
        return Err(format!("不支持的 URL 协议: {trimmed}"));
    };

    let (authority, path_and_query) = match rest.find('/') {
        Some(idx) => (&rest[..idx], rest[idx..].to_string()),
        None => (rest, "/".to_string()),
    };

    if authority.is_empty() {
        return Err(format!("URL 缺少主机名: {trimmed}"));
    }

    let default_port = if is_https { 443 } else { 80 };
    let (host, port) = if let Some(bracket_end) = authority.rfind(']') {
        // IPv6 literal like [::1]:8080
        let host_part = &authority[..=bracket_end];
        let port_part = &authority[bracket_end + 1..];
        if let Some(p) = port_part.strip_prefix(':') {
            let parsed = p
                .parse::<u16>()
                .map_err(|_| format!("无效的端口号: {p}"))?;
            (host_part.to_string(), parsed)
        } else {
            (host_part.to_string(), default_port)
        }
    } else if let Some(colon) = authority.rfind(':') {
        let host_part = &authority[..colon];
        let port_str = &authority[colon + 1..];
        let parsed = port_str
            .parse::<u16>()
            .map_err(|_| format!("无效的端口号: {port_str}"))?;
        (host_part.to_string(), parsed)
    } else {
        (authority.to_string(), default_port)
    };

    if host.is_empty() {
        return Err(format!("URL 主机名为空: {trimmed}"));
    }

    Ok(ParsedUrl {
        is_https,
        host,
        port,
        path_and_query,
    })
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn http_request(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
) -> Result<(u32, Vec<u8>), String> {
    let parsed = parse_url(url)?;

    let session_raw = unsafe {
        let h = WinHttpOpen(
            w!("HG-Jietu/1.2"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if h.is_null() {
            WinHttpOpen(
                w!("HG-Jietu/1.2"),
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            )
        } else {
            h
        }
    };
    let session = HInternetGuard::new(session_raw)
        .ok_or_else(|| "WinHttpOpen 初始化网络会话失败".to_string())?;

    unsafe {
        let _ = WinHttpSetTimeouts(
            session.raw(),
            HTTP_TIMEOUT_MS,
            HTTP_TIMEOUT_MS,
            HTTP_TIMEOUT_MS,
            HTTP_TIMEOUT_MS,
        );
    }

    let host_wide = to_wide_null(&parsed.host);
    let connect_raw =
        unsafe { WinHttpConnect(session.raw(), PCWSTR(host_wide.as_ptr()), parsed.port, 0) };
    let connect = HInternetGuard::new(connect_raw)
        .ok_or_else(|| format!("无法连接到主机 {}", parsed.host))?;

    let method_wide = to_wide_null(method);
    let path_wide = to_wide_null(&parsed.path_and_query);
    let flags = if parsed.is_https {
        WINHTTP_FLAG_SECURE
    } else {
        WINHTTP_OPEN_REQUEST_FLAGS(0)
    };

    let request_raw = unsafe {
        WinHttpOpenRequest(
            connect.raw(),
            PCWSTR(method_wide.as_ptr()),
            PCWSTR(path_wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        )
    };
    let request = HInternetGuard::new(request_raw)
        .ok_or_else(|| format!("创建 HTTP 请求失败: {}", parsed.host))?;

    for &(k, v) in headers {
        let header_line = format!("{k}: {v}\r\n");
        let header_utf16: Vec<u16> = header_line.encode_utf16().collect();
        unsafe {
            WinHttpAddRequestHeaders(
                request.raw(),
                &header_utf16,
                WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE,
            )
            .map_err(|e| format!("设置 HTTP 请求头 {k} 失败: {e}"))?;
        }
    }

    let (opt_ptr, opt_len) = match body {
        Some(bytes) if !bytes.is_empty() => (Some(bytes.as_ptr() as *const c_void), bytes.len() as u32),
        _ => (None, 0u32),
    };

    unsafe {
        WinHttpSendRequest(request.raw(), None, opt_ptr, opt_len, opt_len, 0)
            .map_err(|e| format!("发送 HTTP 请求失败: {e}"))?;
        WinHttpReceiveResponse(request.raw(), std::ptr::null_mut())
            .map_err(|e| format!("接收 HTTP 响应超时或失败: {e}"))?;
    }

    let mut status_code: u32 = 0;
    let mut status_len = std::mem::size_of::<u32>() as u32;
    unsafe {
        WinHttpQueryHeaders(
            request.raw(),
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status_code as *mut u32) as *mut c_void),
            &mut status_len,
            std::ptr::null_mut(),
        )
        .map_err(|e| format!("读取 HTTP 状态码失败: {e}"))?;
    }

    let mut response_bytes = Vec::new();
    loop {
        let mut available: u32 = 0;
        unsafe {
            WinHttpQueryDataAvailable(request.raw(), &mut available)
                .map_err(|e| format!("查询 HTTP 响应数据失败: {e}"))?;
        }
        if available == 0 {
            break;
        }
        let to_read = (available as usize).min(64 * 1024);
        if response_bytes.len().saturating_add(to_read) > MAX_RESPONSE_BYTES {
            return Err("翻译接口响应体积超出安全上限".to_string());
        }
        let mut chunk = vec![0u8; to_read];
        let mut bytes_read: u32 = 0;
        unsafe {
            WinHttpReadData(
                request.raw(),
                chunk.as_mut_ptr() as *mut c_void,
                to_read as u32,
                &mut bytes_read,
            )
            .map_err(|e| format!("读取 HTTP 响应体失败: {e}"))?;
        }
        if bytes_read == 0 {
            break;
        }
        response_bytes.extend_from_slice(&chunk[..bytes_read as usize]);
    }

    Ok((status_code, response_bytes))
}

/// Parses the nested JSON array returned by Google Translate's `translate_a/single` endpoint.
pub fn parse_google_response(body: &str, target_lang: &str) -> Result<TranslationResult, String> {
    let root: Value =
        serde_json::from_str(body).map_err(|e| format!("解析 Google 翻译响应失败: {e}"))?;
    let segments = root
        .as_array()
        .and_then(|arr| arr.first())
        .and_then(|v| v.as_array())
        .ok_or_else(|| "Google 翻译响应缺少译文分段".to_string())?;

    let mut translated = String::new();
    for seg in segments {
        if let Some(piece) = seg.as_array().and_then(|s| s.first()).and_then(|v| v.as_str()) {
            translated.push_str(piece);
        }
    }

    let translated = translated.trim().to_string();
    if translated.is_empty() {
        return Err("Google 翻译返回空译文".to_string());
    }

    let source_lang = root
        .as_array()
        .and_then(|arr| arr.get(2))
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("auto")
        .to_string();

    Ok(TranslationResult {
        source_lang,
        target_lang: target_lang.to_string(),
        translated_text: translated,
        engine: "Google".to_string(),
    })
}

/// Parses the JSON object returned by MyMemory's `/get` translation endpoint.
pub fn parse_mymemory_response(
    body: &str,
    source_lang: &str,
    target_lang: &str,
) -> Result<TranslationResult, String> {
    let root: Value =
        serde_json::from_str(body).map_err(|e| format!("解析 MyMemory 响应失败: {e}"))?;

    if let Some(status) = root.get("responseStatus") {
        let ok = status
            .as_i64()
            .map(|code| code == 200)
            .or_else(|| status.as_str().map(|s| s == "200"))
            .unwrap_or(false);
        if !ok {
            let detail = root
                .get("responseDetails")
                .and_then(|v| v.as_str())
                .unwrap_or("未知错误");
            return Err(format!("MyMemory 接口返回错误: {detail}"));
        }
    }

    let translated = root
        .get("responseData")
        .and_then(|d| d.get("translatedText"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "MyMemory 响应缺少 translatedText".to_string())?;

    if translated.starts_with("MYMEMORY WARNING:") || translated.starts_with("QUERY LENGTH LIMIT") {
        return Err(format!("MyMemory 限制提示: {translated}"));
    }

    Ok(TranslationResult {
        source_lang: source_lang.to_string(),
        target_lang: target_lang.to_string(),
        translated_text: translated.to_string(),
        engine: "MyMemory".to_string(),
    })
}

/// Parses the JSON object returned by a Lingva translation instance (`{"translation": "..."}`).
pub fn parse_lingva_response(body: &str, target_lang: &str) -> Result<TranslationResult, String> {
    let root: Value =
        serde_json::from_str(body).map_err(|e| format!("解析 Lingva 响应失败: {e}"))?;
    let translated = root
        .get("translation")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Lingva 响应缺少 translation 字段".to_string())?;

    let source_lang = root
        .get("info")
        .and_then(|i| i.get("detectedSource"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("auto")
        .to_string();

    Ok(TranslationResult {
        source_lang,
        target_lang: target_lang.to_string(),
        translated_text: translated.to_string(),
        engine: "Lingva".to_string(),
    })
}

/// Parses an OpenAI-compatible `/chat/completions` JSON response.
pub fn parse_openai_response(body: &str, target_lang: &str) -> Result<TranslationResult, String> {
    let root: Value =
        serde_json::from_str(body).map_err(|e| format!("解析自定义翻译 API 响应失败: {e}"))?;

    if let Some(err_msg) = root
        .get("error")
        .and_then(|e| e.get("message"))
        .and_then(|m| m.as_str())
    {
        return Err(format!("自定义翻译 API 错误: {err_msg}"));
    }

    let content = root
        .get("choices")
        .and_then(|c| c.as_array())
        .and_then(|arr| arr.first())
        .and_then(|choice| choice.get("message"))
        .and_then(|msg| msg.get("content"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "自定义翻译 API 响应缺少 choices[0].message.content".to_string())?;

    Ok(TranslationResult {
        source_lang: "auto".to_string(),
        target_lang: target_lang.to_string(),
        translated_text: content.to_string(),
        engine: "OpenAI-Compatible".to_string(),
    })
}

fn target_lang_prompt_name(target_lang: &str) -> &'static str {
    match target_lang {
        "zh-CN" => "Simplified Chinese",
        "en" => "English",
        "ja" => "Japanese",
        "ko" => "Korean",
        _ => "Simplified Chinese",
    }
}

fn normalize_openai_url(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.ends_with("/chat/completions") {
        trimmed.to_string()
    } else if trimmed.ends_with("/v1") {
        format!("{trimmed}/chat/completions")
    } else {
        trimmed.to_string()
    }
}

fn translate_via_openai(
    text: &str,
    api_url: &str,
    api_key: &str,
    target_lang: &str,
) -> Result<TranslationResult, String> {
    let endpoint = normalize_openai_url(api_url);
    let target_name = target_lang_prompt_name(target_lang);
    let payload = json!({
        "model": "gpt-4o-mini",
        "temperature": 0.2,
        "messages": [
            {
                "role": "system",
                "content": format!(
                    "You are an accurate translator. Translate the user's text into {target_name}. Preserve line breaks and output ONLY the translated text with no extra commentary."
                )
            },
            {
                "role": "user",
                "content": text
            }
        ]
    });
    let body_bytes =
        serde_json::to_vec(&payload).map_err(|e| format!("序列化翻译请求 JSON 失败: {e}"))?;

    let mut headers: Vec<(&str, String)> = vec![
        ("Content-Type", "application/json; charset=utf-8".to_string()),
        ("Accept", "application/json".to_string()),
    ];
    let key = api_key.trim();
    if !key.is_empty() {
        headers.push(("Authorization", format!("Bearer {key}")));
    }
    let header_refs: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (*k, v.as_str())).collect();

    let (status, bytes) = http_request("POST", &endpoint, &header_refs, Some(&body_bytes))?;
    let body_str = String::from_utf8_lossy(&bytes);
    if !(200..300).contains(&status) {
        return Err(format!("自定义翻译接口返回 HTTP {status}"));
    }
    parse_openai_response(&body_str, target_lang)
}

fn translate_via_google(text: &str, target_lang: &str) -> Result<TranslationResult, String> {
    let encoded = url_encode(text);
    let url = format!(
        "https://translate.googleapis.com/translate_a/single?client=gtx&sl=auto&tl={target_lang}&dt=t&q={encoded}"
    );
    let (status, bytes) = http_request("GET", &url, &[("Accept", "application/json")], None)?;
    if !(200..300).contains(&status) {
        return Err(format!("Google 返回 HTTP {status}"));
    }
    let body_str = String::from_utf8_lossy(&bytes);
    parse_google_response(&body_str, target_lang)
}

fn translate_via_mymemory(text: &str, target_lang: &str) -> Result<TranslationResult, String> {
    let src = infer_source_lang(text, target_lang);
    let encoded = url_encode(text);
    let pair = url_encode(&format!("{src}|{target_lang}"));
    let url = format!("https://api.mymemory.translated.net/get?q={encoded}&langpair={pair}");
    let (status, bytes) = http_request("GET", &url, &[("Accept", "application/json")], None)?;
    if !(200..300).contains(&status) {
        return Err(format!("MyMemory 返回 HTTP {status}"));
    }
    let body_str = String::from_utf8_lossy(&bytes);
    parse_mymemory_response(&body_str, src, target_lang)
}

fn translate_via_lingva(text: &str, target_lang: &str) -> Result<TranslationResult, String> {
    let lingva_target = if target_lang.eq_ignore_ascii_case("zh-CN") {
        "zh"
    } else {
        target_lang
    };
    let encoded = url_encode(text);
    let url = format!("https://lingva.ml/api/v1/auto/{lingva_target}/{encoded}");
    let (status, bytes) = http_request("GET", &url, &[("Accept", "application/json")], None)?;
    if !(200..300).contains(&status) {
        return Err(format!("Lingva 返回 HTTP {status}"));
    }
    let body_str = String::from_utf8_lossy(&bytes);
    parse_lingva_response(&body_str, target_lang)
}

/// Translates `text` using either the user-configured OpenAI-compatible API or the zero-config
/// public fallback chain (`Google -> MyMemory -> Lingva`) over native Windows WinHTTP.
pub fn translate_text(
    text: &str,
    config: &AppConfig,
    target_override: Option<&str>,
) -> Result<TranslationResult, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("没有可翻译的文本".to_string());
    }

    let configured_or_override = target_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&config.translate_target_lang);
    let target_lang = detect_target_lang(trimmed, configured_or_override);

    if !config.translate_api_url.trim().is_empty() {
        return translate_via_openai(
            trimmed,
            &config.translate_api_url,
            &config.translate_api_key,
            target_lang,
        )
        .map_err(|e| format!("自定义翻译服务失败：{e}"));
    }

    let mut errors = Vec::new();
    match translate_via_google(trimmed, target_lang) {
        Ok(res) => return Ok(res),
        Err(e) => errors.push(format!("Google: {e}")),
    }

    match translate_via_mymemory(trimmed, target_lang) {
        Ok(res) => return Ok(res),
        Err(e) => errors.push(format!("MyMemory: {e}")),
    }

    match translate_via_lingva(trimmed, target_lang) {
        Ok(res) => return Ok(res),
        Err(e) => errors.push(format!("Lingva: {e}")),
    }

    Err(format!(
        "翻译失败：所有在线翻译服务均不可达（{}）。请检查网络或系统代理，或在 config.toml 中配置 translate_api_url。",
        errors.join("；")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_target_lang_respects_explicit_and_auto_rules() {
        assert_eq!(detect_target_lang("Hello world", "zh"), "zh-CN");
        assert_eq!(detect_target_lang("Hello world", "zh-CN"), "zh-CN");
        assert_eq!(detect_target_lang("你好世界", "en"), "en");
        assert_eq!(detect_target_lang("Hello", "ja"), "ja");
        assert_eq!(detect_target_lang("Hello", "ko"), "ko");

        // Auto detection: Chinese -> en, English -> zh-CN
        assert_eq!(detect_target_lang("你好，欢迎使用截图工具", "auto"), "en");
        assert_eq!(detect_target_lang("你好", ""), "en");
        assert_eq!(detect_target_lang("API v1.2 设置", "auto"), "en");
        assert_eq!(
            detect_target_lang("Hello world, this is a screenshot tool", "auto"),
            "zh-CN"
        );
        assert_eq!(
            detect_target_lang(
                "Hello world, this is a long English paragraph with just 1 中文 word.",
                "auto"
            ),
            "zh-CN"
        );
        assert_eq!(detect_target_lang("   ", "auto"), "zh-CN");
    }

    #[test]
    fn url_encode_handles_ascii_reserved_and_utf8() {
        assert_eq!(url_encode("abc-123_456.789~"), "abc-123_456.789~");
        assert_eq!(url_encode("hello world!"), "hello%20world%21");
        assert_eq!(url_encode("a+b=c&d"), "a%2Bb%3Dc%26d");
        assert_eq!(url_encode("你好"), "%E4%BD%A0%E5%A5%BD");
        assert_eq!(url_encode("zh-CN|en"), "zh-CN%7Cen");
    }

    #[test]
    fn parse_url_supports_https_http_and_ports() {
        let u1 = parse_url("https://translate.googleapis.com/translate_a/single?client=gtx")
            .expect("valid https url");
        assert!(u1.is_https);
        assert_eq!(u1.host, "translate.googleapis.com");
        assert_eq!(u1.port, 443);
        assert_eq!(u1.path_and_query, "/translate_a/single?client=gtx");

        let u2 = parse_url("http://127.0.0.1:8080/v1/chat/completions").expect("valid http url");
        assert!(!u2.is_https);
        assert_eq!(u2.host, "127.0.0.1");
        assert_eq!(u2.port, 8080);
        assert_eq!(u2.path_and_query, "/v1/chat/completions");

        assert!(parse_url("ftp://example.com/a").is_err());
        assert!(parse_url("https://").is_err());
    }

    #[test]
    fn parse_google_response_joins_multi_segment_payload() {
        let sample = r#"[[["Hello, ", "你好，", null, null, 10], ["world!", "世界！", null, null, 10]], null, "zh-CN", null, null, null, 1.0]"#;
        let res = parse_google_response(sample, "en").expect("parse google");
        assert_eq!(
            res,
            TranslationResult {
                source_lang: "zh-CN".to_string(),
                target_lang: "en".to_string(),
                translated_text: "Hello, world!".to_string(),
                engine: "Google".to_string(),
            }
        );

        assert!(parse_google_response("{}", "en").is_err());
        assert!(parse_google_response("[[[]]]", "en").is_err());
    }

    #[test]
    fn parse_mymemory_response_handles_success_and_errors() {
        let ok_json = r#"{"responseData":{"translatedText":"你好世界","match":1},"responseStatus":200,"responseDetails":""}"#;
        let res = parse_mymemory_response(ok_json, "en", "zh-CN").expect("parse mymemory");
        assert_eq!(
            res,
            TranslationResult {
                source_lang: "en".to_string(),
                target_lang: "zh-CN".to_string(),
                translated_text: "你好世界".to_string(),
                engine: "MyMemory".to_string(),
            }
        );

        let err_json = r#"{"responseData":{"translatedText":"PLEASE SELECT TWO DISTINCT LANGUAGES"},"responseStatus":403,"responseDetails":"INVALID LANGUAGE PAIR"}"#;
        assert!(parse_mymemory_response(err_json, "en", "en").is_err());

        let warn_json = r#"{"responseData":{"translatedText":"MYMEMORY WARNING: YOU USED ALL AVAILABLE FREE TRANSLATIONS"},"responseStatus":200}"#;
        assert!(parse_mymemory_response(warn_json, "en", "zh-CN").is_err());
    }

    #[test]
    fn parse_openai_response_extracts_message_content() {
        let ok_json = r#"{
            "id": "chatcmpl-123",
            "choices": [
                {
                    "index": 0,
                    "message": {
                        "role": "assistant",
                        "content": "  这是翻译后的文本。\n第二行。  "
                    }
                }
            ]
        }"#;
        let res = parse_openai_response(ok_json, "zh-CN").expect("parse openai");
        assert_eq!(
            res,
            TranslationResult {
                source_lang: "auto".to_string(),
                target_lang: "zh-CN".to_string(),
                translated_text: "这是翻译后的文本。\n第二行。".to_string(),
                engine: "OpenAI-Compatible".to_string(),
            }
        );

        let api_err = r#"{"error":{"message":"Invalid API key"}}"#;
        let err = parse_openai_response(api_err, "zh-CN").unwrap_err();
        assert!(err.contains("Invalid API key"));
    }

    #[test]
    fn parse_lingva_response_extracts_translation() {
        let ok_json = r#"{"translation":"Hello world","info":{"detectedSource":"zh"}}"#;
        let res = parse_lingva_response(ok_json, "en").expect("parse lingva");
        assert_eq!(res.source_lang, "zh");
        assert_eq!(res.target_lang, "en");
        assert_eq!(res.translated_text, "Hello world");
        assert_eq!(res.engine, "Lingva");
    }

    #[test]
    fn translate_text_rejects_empty_input() {
        let cfg = AppConfig::default();
        assert!(translate_text("   \n\t ", &cfg, None).is_err());
    }
}
