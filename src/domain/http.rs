//! Sends a built request over the network and turns the reply into a `ResponseData`.

use crate::domain::json_display::pretty_json_if_possible;
use crate::domain::model::{FieldKind, FormField, ResponseData, SendResult};
use crate::domain::request::{OutgoingBody, OutgoingRequest};
use reqwest::blocking::multipart::Form;
use std::io::Read;
use std::sync::{Arc, Mutex, mpsc::Sender};
use std::time::Instant;

/// Bodies larger than this are cut off: they'd otherwise be held in memory
/// and laid out by the UI in full, which freezes the window.
pub const MAX_BODY_BYTES: u64 = 10 * 1024 * 1024;
const MAX_REDIRECTS: usize = 10;

pub fn send_request(req: OutgoingRequest, tx: Sender<SendResult>) {
    std::thread::spawn(move || {
        let _ = tx.send(execute(req));
    });
}

/// reqwest's own message is just "error sending request for url (...)"; the
/// useful part (refused, DNS failure, bad certificate, timeout) is in the
/// source chain, so join it all together.
fn describe_error(err: &(dyn std::error::Error + 'static)) -> String {
    let mut parts = vec![err.to_string()];
    let mut source = err.source();
    while let Some(e) = source {
        let msg = e.to_string();
        if parts.last() != Some(&msg) {
            parts.push(msg);
        }
        source = e.source();
    }
    parts.join(": ")
}

fn multipart_form(fields: Vec<FormField>) -> Result<Form, String> {
    let mut form = Form::new();
    for f in fields {
        form = match f.kind {
            FieldKind::Text => form.text(f.key, f.value),
            FieldKind::File => {
                if f.value.trim().is_empty() {
                    return Err(format!("Field \"{}\" is a file field but no file is chosen.", f.key));
                }
                form.file(f.key, &f.value)
                    .map_err(|e| format!("Could not read file \"{}\": {e}", f.value))?
            }
        };
    }
    Ok(form)
}

pub fn execute(req: OutgoingRequest) -> SendResult {
    let request_size_bytes = match &req.body {
        OutgoingBody::None => Some(0),
        OutgoingBody::Text(text) => Some(text.len()),
        // Multipart is streamed by reqwest; its encoded wire size is not exposed here.
        OutgoingBody::Multipart(_) => None,
    };
    let redirect_chain = Arc::new(Mutex::new(Vec::new()));
    let redirect = if req.follow_redirects {
        let chain = Arc::clone(&redirect_chain);
        reqwest::redirect::Policy::custom(move |attempt| {
            if attempt.previous().len() >= MAX_REDIRECTS {
                return attempt.error("too many redirects");
            }
            if let Ok(mut chain) = chain.lock() {
                chain.push((attempt.status().as_u16(), attempt.url().to_string()));
            }
            attempt.follow()
        })
    } else {
        reqwest::redirect::Policy::none()
    };
    // reqwest is built without a TLS provider (its default one is large); install ring, once.
    static TLS_PROVIDER: std::sync::Once = std::sync::Once::new();
    TLS_PROVIDER.call_once(|| {
        // ring is deprecated from rustls 0.23.48 for lacking post-quantum key exchange; the replacement
        // (aws-lc-rs) needs a C toolchain and makes the program much larger, so ring stays for now.
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
    let client = reqwest::blocking::Client::builder()
        .timeout(req.timeout)
        .redirect(redirect)
        .danger_accept_invalid_certs(req.insecure_tls)
        .build()
        .map_err(|e| e.to_string())?;

    let method = reqwest::Method::from_bytes(req.method.as_bytes()).map_err(|_| "Invalid HTTP method".to_string())?;

    let mut builder = client.request(method, &req.url);
    for (k, v) in &req.headers {
        builder = builder.header(k, v);
    }
    builder = match req.body {
        OutgoingBody::None => builder,
        OutgoingBody::Text(text) => builder.body(text),
        OutgoingBody::Multipart(fields) => builder.multipart(multipart_form(fields)?),
    };

    let sent_at = time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default();
    let start = Instant::now();
    let res = builder.send().map_err(|e| describe_error(&e))?;
    let ttfb_ms = start.elapsed().as_millis();

    let status = res.status().as_u16();
    let status_text = res.status().canonical_reason().unwrap_or("").to_string();
    let headers: Vec<(String, String)> = res
        .headers()
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_str().unwrap_or("<binary>").to_string()))
        .collect();
    let content_type = res
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();

    // Read raw bytes (capped) so the reported size is the real payload size
    // even when the body isn't valid UTF-8; decode lossily only for display.
    let total_size = res.content_length();
    let mut bytes = Vec::new();
    res.take(MAX_BODY_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    let truncated = bytes.len() as u64 > MAX_BODY_BYTES;
    if truncated {
        bytes.truncate(MAX_BODY_BYTES as usize);
    }
    let size_bytes = bytes.len();
    let binary = is_binary(&bytes, &content_type, truncated);
    let text = if binary { String::new() } else { decode_text(&bytes, &content_type) };
    let binary = binary.then_some(bytes);
    let elapsed_ms = start.elapsed().as_millis();

    let trimmed = text.trim_start();
    let looks_json = content_type.contains("json") || trimmed.starts_with('{') || trimmed.starts_with('[');
    let (body, json_value, raw_text) = if looks_json {
        let (pretty, value) = pretty_json_if_possible(&text);
        if value.is_some() {
            (pretty, value, Some(text))
        } else {
            (pretty, None, None)
        }
    } else {
        (text, None, None)
    };

    let (json_display, json_nodes) = match json_value.as_ref().and_then(crate::domain::json_display::limit_for_display) {
        Some((shown, total)) => (Some(shown), total),
        None => (None, 0),
    };

    Ok(ResponseData {
        sent_at,
        status,
        status_text,
        ttfb_ms,
        elapsed_ms,
        size_bytes,
        request_size_bytes,
        headers,
        redirect_chain: redirect_chain.lock().map(|chain| chain.clone()).unwrap_or_default(),
        body,
        raw_text,
        json_value,
        truncated,
        total_size,
        binary,
        json_display,
        json_nodes,
    })
}

/// Decodes a text body. UTF-8 unless the server declares a Latin-1 family charset, which
/// browsers read as windows-1252; without this an old page's accents show as replacement marks.
fn decode_text(bytes: &[u8], content_type: &str) -> String {
    let ct = content_type.to_ascii_lowercase();
    let charset = ct.split(';').skip(1).find_map(|p| p.trim().strip_prefix("charset=")).map(|c| c.trim_matches(|ch| ch == '"' || ch == '\''));
    if !matches!(charset, Some("iso-8859-1" | "latin1" | "latin-1" | "windows-1252" | "cp1252" | "us-ascii")) {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    const HIGH: [char; 32] = [
        '\u{20AC}', '\u{81}', '\u{201A}', '\u{192}', '\u{201E}', '\u{2026}', '\u{2020}', '\u{2021}', '\u{2C6}', '\u{2030}', '\u{160}',
        '\u{2039}', '\u{152}', '\u{8D}', '\u{17D}', '\u{8F}', '\u{90}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}',
        '\u{2013}', '\u{2014}', '\u{2DC}', '\u{2122}', '\u{161}', '\u{203A}', '\u{153}', '\u{9D}', '\u{17E}', '\u{178}',
    ];
    bytes
        .iter()
        .map(|&b| if (0x80..0xA0).contains(&b) { HIGH[(b - 0x80) as usize] } else { b as char })
        .collect()
}

/// A body is binary when it holds a NUL byte, or isn't valid UTF-8 and the server
/// didn't say it is text (a Latin-1 page is still text). A body cut at the read
/// limit may end in half a character; that alone doesn't make it binary.
fn is_binary(bytes: &[u8], content_type: &str, truncated: bool) -> bool {
    if bytes.iter().take(8192).any(|b| *b == 0) {
        return true;
    }
    let ct = content_type.to_ascii_lowercase();
    if ct.starts_with("text/") || ["json", "xml", "javascript", "x-www-form-urlencoded"].iter().any(|t| ct.contains(t)) {
        return false;
    }
    match std::str::from_utf8(bytes) {
        Ok(_) => false,
        Err(e) => !(truncated && e.error_len().is_none()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::model::{BodyMode, PersistedState};
    use crate::domain::request::build_request;
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::mpsc;
    use std::time::Duration;

    fn state() -> PersistedState {
        PersistedState {
            method: "POST".into(),
            url: "api.example.com/x".into(),
            ..Default::default()
        }
    }

    fn build(s: &PersistedState, bearer: &str) -> OutgoingRequest {
        build_request(s, bearer).unwrap()
    }

    fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
        haystack.windows(needle.len()).position(|w| w == needle)
    }

    /// Serves one canned response and reports the raw request it received.
    fn serve_once(head: String, body: Vec<u8>, stall: Option<Duration>) -> (String, mpsc::Receiver<Vec<u8>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut data = Vec::new();
            let mut buf = [0u8; 8192];
            loop {
                let n = stream.read(&mut buf).unwrap_or(0);
                if n == 0 {
                    break;
                }
                data.extend_from_slice(&buf[..n]);
                if let Some(pos) = find(&data, b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&data[..pos]).to_lowercase();
                    let content_length = head
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length:"))
                        .and_then(|v| v.trim().parse::<usize>().ok());
                    let done = match content_length {
                        Some(cl) => data.len() >= pos + 4 + cl,
                        None if head.contains("transfer-encoding: chunked") => data.ends_with(b"0\r\n\r\n"),
                        None => true,
                    };
                    if done {
                        break;
                    }
                }
            }
            let _ = tx.send(data);
            if let Some(d) = stall {
                std::thread::sleep(d);
            }
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
        });
        (format!("http://127.0.0.1:{port}/"), rx)
    }

    fn ok_head(len: usize) -> String {
        format!("HTTP/1.1 200 OK\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n")
    }

    fn req(url: String) -> OutgoingRequest {
        let mut r = build(&state(), "");
        r.method = "GET".into();
        r.url = url;
        r
    }


    #[test]
    fn execute_parses_a_json_response() {
        let (url, _) = serve_once(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 7\r\nConnection: close\r\n\r\n".into(),
            br#"{"a":1}"#.to_vec(),
            None,
        );
        let r = execute(req(url)).unwrap();
        assert_eq!(r.status, 200);
        assert_eq!(r.size_bytes, 7);
        assert!(r.json_value.is_some() && !r.truncated);
    }

    #[test]
    fn execute_truncates_oversized_bodies() {
        let total = MAX_BODY_BYTES as usize + 100;
        let head = format!("HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {total}\r\nConnection: close\r\n\r\n");
        let (url, _) = serve_once(head, vec![b'a'; total], None);
        let r = execute(req(url)).unwrap();
        assert!(r.truncated);
        assert_eq!(r.size_bytes as u64, MAX_BODY_BYTES);
        assert_eq!(r.total_size, Some(total as u64));
    }

    #[test]
    fn execute_can_stop_at_a_redirect() {
        let (url, _) = serve_once(
            "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/never\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into(),
            vec![],
            None,
        );
        let mut r = req(url);
        r.follow_redirects = false;
        assert_eq!(execute(r).unwrap().status, 302);
    }

    #[test]
    fn execute_times_out() {
        let (url, _) = serve_once(ok_head(0), vec![], Some(Duration::from_secs(4)));
        let mut r = req(url);
        r.timeout = Duration::from_secs(1);
        let started = Instant::now();
        assert!(execute(r).is_err());
        assert!(started.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn execute_reports_the_underlying_cause_not_just_a_generic_error() {
        let err = execute(req("http://127.0.0.1:1/".into())).err().unwrap();
        // reqwest alone says only "error sending request for url (...)".
        assert!(err.contains("error sending request") && err.contains("(Connect)"), "{err}");
    }

    #[test]
    fn execute_reports_text_request_body_size() {
        let (url, _) = serve_once(ok_head(2), b"ok".to_vec(), None);
        let mut r = req(url);
        r.method = "POST".into();
        r.body = OutgoingBody::Text("hello".into());
        assert_eq!(execute(r).unwrap().request_size_bytes, Some(5));
    }

    #[test]
    fn execute_leaves_streamed_multipart_size_unknown() {
        let (url, _) = serve_once(ok_head(2), b"ok".to_vec(), None);
        let mut r = req(url);
        r.method = "POST".into();
        r.body = OutgoingBody::Multipart(vec![FormField {
            key: "title".into(),
            kind: FieldKind::Text,
            value: "hello".into(),
            enabled: true,
        }]);
        assert_eq!(execute(r).unwrap().request_size_bytes, None);
    }

    #[test]
    fn multipart_upload_sends_text_and_file_parts_with_a_boundary() {
        let path = std::env::temp_dir().join(format!("mat-upload-{}.txt", std::process::id()));
        std::fs::write(&path, "FILEDATA-123").unwrap();

        let mut s = state();
        s.body_mode = BodyMode::Multipart;
        s.headers_text = "Content-Type: application/json".into();
        s.multipart_fields = vec![
            FormField { key: "title".into(), kind: FieldKind::Text, value: "hello".into(), enabled: true },
            FormField { key: "doc".into(), kind: FieldKind::File, value: path.to_string_lossy().into_owned(), enabled: true },
        ];
        let (url, rx) = serve_once(ok_head(2), b"ok".to_vec(), None);
        let mut r = build(&s, "");
        r.url = url;
        assert_eq!(execute(r).unwrap().status, 200);

        let raw = String::from_utf8_lossy(&rx.recv().unwrap()).into_owned();
        let lower = raw.to_lowercase();
        assert!(lower.contains("content-type: multipart/form-data; boundary="), "{raw}");
        assert_eq!(lower.matches("content-type: multipart/form-data").count(), 1);
        assert!(!lower.contains("application/json"), "{raw}");
        assert!(raw.contains("name=\"title\"") && raw.contains("hello"));
        let file_name = path.file_name().unwrap().to_string_lossy();
        assert!(raw.contains(&format!("name=\"doc\"; filename=\"{file_name}\"")), "{raw}");
        assert!(raw.contains("FILEDATA-123"));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn multipart_reports_a_missing_or_unchosen_file() {
        let mut s = state();
        s.body_mode = BodyMode::Multipart;
        s.multipart_fields = vec![FormField {
            key: "doc".into(),
            kind: FieldKind::File,
            value: "Z:/definitely/not/here.bin".into(),
            enabled: true,
        }];
        let err = execute(build(&s, "")).err().unwrap();
        assert!(err.contains("Could not read file"), "{err}");

        s.multipart_fields[0].value = String::new();
        let err = execute(build(&s, "")).err().unwrap();
        assert!(err.contains("no file is chosen"), "{err}");
    }


    #[test]
    fn binary_bodies_are_told_apart_from_text() {
        assert!(is_binary(&[0x89, b'P', b'N', b'G', 0, 1], "image/png", false));
        assert!(is_binary(&[0xff, 0xfe, 0xfd], "application/octet-stream", false));
        assert!(!is_binary(&[], "", false));
        assert!(!is_binary("héllo".as_bytes(), "", false));
        // Latin-1 declared as text stays text even though it is not UTF-8.
        assert!(!is_binary(&[0x63, 0x61, 0x66, 0xe9], "text/html; charset=iso-8859-1", false));
        // Cut in the middle of a multi-byte character by the read limit: still text.
        let cut = &"é".as_bytes()[..1];
        assert!(!is_binary(cut, "", true));
        assert!(is_binary(cut, "", false));
    }

    #[test]
    fn a_declared_latin1_charset_is_decoded_like_a_browser_would() {
        assert_eq!(decode_text(&[0x63, 0x61, 0x66, 0xe9, 0x20, 0xf1], "text/html; charset=iso-8859-1"), "café ñ");
        assert_eq!(decode_text(&[0x80, 0x93, 0x94], "text/plain; charset=\"windows-1252\""), "€\u{201C}\u{201D}");
        // No charset, or UTF-8: read as UTF-8.
        assert_eq!(decode_text("café".as_bytes(), "text/html"), "café");
        assert_eq!(decode_text("café".as_bytes(), "text/html; charset=utf-8"), "café");
    }
}
