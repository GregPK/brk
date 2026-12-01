use std::error::Error;
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::config::Webhook;

const MAX_REQUEST_BYTES: usize = 16 * 1024;
const MAX_PAYLOAD_LEN: usize = 256;
const OK_RESP: &[u8] =
    b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\nConnection: close\r\n\r\nmatched\n";
const PROGRESS_RESP: &[u8] =
    b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\nConnection: close\r\n\r\nprogress\n";
const IGNORED_RESP: &[u8] =
    b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\nConnection: close\r\n\r\nignored\n";
const BAD_RESP: &[u8] =
    b"HTTP/1.1 400 Bad Request\r\nContent-Length: 4\r\nConnection: close\r\n\r\nbad\n";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WebhookEvent {
    Complete,
    Progress(u8),
}

/// HTTP listener that reports completion and progress through an mpsc
/// channel when a request body matches the expected payload. Stopped at break
/// end.
pub struct Listener {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
    port: u16,
}

impl Listener {
    #[allow(dead_code)] // used by tests; kept around for future status logging
    pub fn port(&self) -> u16 {
        self.port
    }
}

/// Cleanup is RAII-only: dropping the [`Listener`] stops the thread and
/// joins it. Eager callers `drop(listener)` to release resources at a
/// known program point; otherwise scope-end is enough.
impl Drop for Listener {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            // Wake the (otherwise sleeping) accept loop by connecting.
            let _ = TcpStream::connect(("127.0.0.1", self.port));
            let _ = h.join();
        }
    }
}

pub fn start_listener(
    bind: &str,
    port: u16,
    expected_payload: String,
) -> io::Result<(Listener, Receiver<WebhookEvent>)> {
    let tcp = TcpListener::bind((bind, port))?;
    let actual_port = tcp.local_addr()?.port();
    tcp.set_nonblocking(true)?;

    let stop = Arc::new(AtomicBool::new(false));
    let stop_clone = Arc::clone(&stop);
    let (tx, rx) = mpsc::channel();

    let handle = thread::spawn(move || run_listener(tcp, expected_payload, tx, stop_clone));

    Ok((
        Listener {
            stop,
            handle: Some(handle),
            port: actual_port,
        },
        rx,
    ))
}

fn run_listener(
    listener: TcpListener,
    expected: String,
    tx: Sender<WebhookEvent>,
    stop: Arc<AtomicBool>,
) {
    let expected_trimmed = expected.trim().to_string();
    let mut progress = 0;
    while !stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _)) => {
                if let HandleResult::Event(event) =
                    handle_request(stream, &expected_trimmed, &mut progress)
                {
                    let _ = tx.send(event);
                }
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(50));
            }
            Err(_) => {
                // Best-effort: keep going on transient accept errors.
                thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

enum HandleResult {
    Event(WebhookEvent),
    NoMatch,
    Bad,
}

fn handle_request(mut stream: TcpStream, expected: &str, progress: &mut u8) -> HandleResult {
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));

    let request = match read_request(&mut stream) {
        Ok(request) => request,
        Err(_) => {
            let _ = stream.write_all(BAD_RESP);
            return HandleResult::Bad;
        }
    };

    if request.body.trim() != expected {
        let _ = stream.write_all(IGNORED_RESP);
        return HandleResult::NoMatch;
    }

    let update = match requested_progress(&request.target) {
        Ok(update) => update,
        Err(()) => {
            let _ = stream.write_all(BAD_RESP);
            return HandleResult::Bad;
        }
    };

    let Some(update) = update else {
        let _ = stream.write_all(OK_RESP);
        return HandleResult::Event(WebhookEvent::Complete);
    };
    *progress = match update {
        ProgressUpdate::Set(percent) => percent,
        ProgressUpdate::Increment(increment) => progress.saturating_add(increment).min(100),
    };

    match *progress {
        100 => {
            let _ = stream.write_all(OK_RESP);
            HandleResult::Event(WebhookEvent::Complete)
        }
        percent => {
            let _ = stream.write_all(PROGRESS_RESP);
            HandleResult::Event(WebhookEvent::Progress(percent))
        }
    }
}

struct HttpRequest {
    target: String,
    body: String,
}

fn read_request(stream: &mut TcpStream) -> Result<HttpRequest, String> {
    let mut buf = Vec::with_capacity(1024);
    let mut tmp = [0u8; 1024];

    // Read until \r\n\r\n (end of headers) or we hit the size cap / EOF.
    loop {
        if buf.len() > MAX_REQUEST_BYTES {
            return Err("request too large".to_string());
        }
        let n = stream.read(&mut tmp).map_err(|e| format!("read: {e}"))?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
        if find_subslice(&buf, b"\r\n\r\n").is_some() {
            break;
        }
    }

    let sep = find_subslice(&buf, b"\r\n\r\n").ok_or("no \\r\\n\\r\\n in request")?;
    let headers_str = std::str::from_utf8(&buf[..sep]).map_err(|_| "non-utf8 headers")?;
    let request_line = headers_str.lines().next().ok_or("missing request line")?;
    let mut request_parts = request_line.split_whitespace();
    let _method = request_parts.next().ok_or("missing method")?;
    let target = request_parts.next().ok_or("missing request target")?;
    let _version = request_parts.next().ok_or("missing HTTP version")?;
    if request_parts.next().is_some() {
        return Err("malformed request line".to_string());
    }

    // Find Content-Length (case-insensitive).
    let content_length: Option<usize> = headers_str.lines().find_map(|l| {
        let mut parts = l.splitn(2, ':');
        let name = parts.next()?.trim();
        let value = parts.next()?.trim();
        if name.eq_ignore_ascii_case("content-length") {
            value.parse().ok()
        } else {
            None
        }
    });

    let body_start = sep + 4;
    let body_so_far = buf.len() - body_start;

    let body = match content_length {
        Some(cl) if cl > MAX_REQUEST_BYTES => return Err("Content-Length exceeds cap".to_string()),
        Some(cl) => {
            let mut body_buf = buf[body_start..].to_vec();
            body_buf.truncate(cl.min(body_so_far));
            while body_buf.len() < cl {
                let remaining = cl - body_buf.len();
                let to_read = remaining.min(tmp.len());
                let n = stream
                    .read(&mut tmp[..to_read])
                    .map_err(|e| format!("read body: {e}"))?;
                if n == 0 {
                    break;
                }
                body_buf.extend_from_slice(&tmp[..n]);
            }
            String::from_utf8(body_buf).map_err(|_| "non-utf8 body")?
        }
        None => String::from_utf8(buf[body_start..].to_vec()).map_err(|_| "non-utf8 body")?,
    };

    Ok(HttpRequest {
        target: target.to_string(),
        body,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProgressUpdate {
    Set(u8),
    Increment(u8),
}

/// Returns an absolute or incremental progress update when present. Unknown
/// query parameters are ignored for backward compatibility with endpoints
/// that already append their own metadata.
fn requested_progress(target: &str) -> Result<Option<ProgressUpdate>, ()> {
    let Some((_, query)) = target.split_once('?') else {
        return Ok(None);
    };
    let mut update = None;
    for parameter in query.split('&') {
        let Some((name, value)) = parameter.split_once('=') else {
            if parameter == "progress" || parameter == "progress_inc" {
                return Err(());
            }
            continue;
        };
        let kind = match name {
            "progress" => ProgressUpdate::Set,
            "progress_inc" => ProgressUpdate::Increment,
            _ => continue,
        };
        if update.is_some() {
            return Err(());
        }
        let value = value.parse::<u8>().map_err(|_| ())?;
        if value > 100 {
            return Err(());
        }
        update = Some(kind(value));
    }
    Ok(update)
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// Parses `payload: message` lines (one per webhook). Returns the list plus
/// diagnostic messages for any lines that were skipped.
pub fn parse_webhook_lines(text: &str) -> (Vec<Webhook>, Vec<String>) {
    let mut out = Vec::new();
    let mut diags = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some((p, m)) = trimmed.split_once(':') else {
            diags.push(format!("line {}: missing ':'", n + 1));
            continue;
        };
        let p = p.trim();
        let m = m.trim();
        if p.is_empty() {
            diags.push(format!("line {}: empty payload", n + 1));
            continue;
        }
        if p.len() > MAX_PAYLOAD_LEN {
            diags.push(format!(
                "line {}: payload longer than {MAX_PAYLOAD_LEN} chars",
                n + 1
            ));
            continue;
        }
        out.push(Webhook {
            payload: p.to_string(),
            message: m.to_string(),
        });
    }
    (out, diags)
}

/// Runs the user-supplied shell command and parses its stdout as webhook
/// lines. Non-zero exit and spawn failure both bubble up as errors; the
/// caller logs and falls back to the static list.
pub fn run_cmd(cmd: &str) -> Result<Vec<Webhook>, Box<dyn Error>> {
    let stdout = crate::cmd::output(cmd).map_err(|e| format!("--webhook-cmd {e}"))?;
    let (webhooks, diags) = parse_webhook_lines(&stdout);
    for d in &diags {
        eprintln!("brk: --webhook-cmd: {d}");
    }
    Ok(webhooks)
}

/// Picks a random index in `0..n` using nanos ^ pid; good enough for
/// per-break selection without pulling in `rand`. Returns 0 for n==0.
pub fn pick_index(n: usize) -> usize {
    if n == 0 {
        return 0;
    }
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as usize)
        .unwrap_or(0);
    let pid = std::process::id() as usize;
    (nanos ^ pid) % n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_single_line() {
        let (w, d) = parse_webhook_lines("drink-water: Drink some water");
        assert!(d.is_empty());
        assert_eq!(
            w,
            vec![Webhook {
                payload: "drink-water".to_string(),
                message: "Drink some water".to_string()
            }]
        );
    }

    #[test]
    fn parse_splits_on_first_colon() {
        let (w, d) = parse_webhook_lines("a:b:c");
        assert!(d.is_empty());
        assert_eq!(w[0].payload, "a");
        assert_eq!(w[0].message, "b:c");
    }

    #[test]
    fn parse_trims_whitespace() {
        let (w, _) = parse_webhook_lines("  foo  :  bar baz  ");
        assert_eq!(w[0].payload, "foo");
        assert_eq!(w[0].message, "bar baz");
    }

    #[test]
    fn parse_skips_blank_and_malformed() {
        let (w, d) = parse_webhook_lines("a:b\n\nc:d\nbad-line\n:empty\ne:f");
        assert_eq!(w.len(), 3);
        assert_eq!(d.len(), 2);
    }

    #[test]
    fn parse_allows_empty_message() {
        let (w, _) = parse_webhook_lines("ping:");
        assert_eq!(w[0].payload, "ping");
        assert_eq!(w[0].message, "");
    }

    #[test]
    fn parse_payload_length_capped() {
        let long = "x".repeat(MAX_PAYLOAD_LEN + 1);
        let line = format!("{long}: msg");
        let (w, d) = parse_webhook_lines(&line);
        assert!(w.is_empty());
        assert_eq!(d.len(), 1);
    }

    fn post_target(port: u16, target: &str, body: &str) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let req = format!(
            "POST {target} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {}\r\n\r\n{}",
            body.len(),
            body
        );
        s.write_all(req.as_bytes()).unwrap();
        let mut resp = String::new();
        s.read_to_string(&mut resp).ok();
        resp
    }

    fn post(port: u16, body: &str) -> String {
        post_target(port, "/", body)
    }

    #[test]
    fn listener_matches_correct_payload() {
        let (l, rx) = start_listener("127.0.0.1", 0, "drink-water".to_string()).unwrap();
        let port = l.port();

        let resp = post(port, "hello");
        assert!(resp.contains("ignored"), "got: {resp}");
        assert!(rx.try_recv().is_err());

        let resp = post(port, "drink-water");
        assert!(resp.contains("matched"), "got: {resp}");
        assert_eq!(
            rx.recv_timeout(Duration::from_millis(100)),
            Ok(WebhookEvent::Complete)
        );

        drop(l);
    }

    #[test]
    fn listener_trims_trailing_newline_in_body() {
        let (l, rx) = start_listener("127.0.0.1", 0, "ping".to_string()).unwrap();
        let port = l.port();
        let resp = post(port, "ping\n");
        assert!(resp.contains("matched"), "got: {resp}");
        assert_eq!(
            rx.recv_timeout(Duration::from_millis(100)),
            Ok(WebhookEvent::Complete)
        );
        drop(l);
    }

    #[test]
    fn listener_reports_progress_without_completing() {
        let (l, rx) = start_listener("127.0.0.1", 0, "hold-position".to_string()).unwrap();
        let port = l.port();

        let resp = post_target(port, "/?progress=42", "hold-position");
        assert!(resp.contains("progress"), "got: {resp}");
        assert_eq!(
            rx.recv_timeout(Duration::from_millis(100)),
            Ok(WebhookEvent::Progress(42))
        );
        assert!(rx.try_recv().is_err());

        drop(l);
    }

    #[test]
    fn progress_increment_accumulates_and_saturates_at_completion() {
        let (l, rx) = start_listener("127.0.0.1", 0, "exercise".to_string()).unwrap();
        let port = l.port();

        let resp = post_target(port, "/?progress_inc=25", "exercise");
        assert!(resp.contains("progress"), "got: {resp}");
        assert_eq!(
            rx.recv_timeout(Duration::from_millis(100)),
            Ok(WebhookEvent::Progress(25))
        );

        let resp = post_target(port, "/?progress_inc=30", "exercise");
        assert!(resp.contains("progress"), "got: {resp}");
        assert_eq!(
            rx.recv_timeout(Duration::from_millis(100)),
            Ok(WebhookEvent::Progress(55))
        );

        let resp = post_target(port, "/?progress=10", "exercise");
        assert!(resp.contains("progress"), "got: {resp}");
        assert_eq!(
            rx.recv_timeout(Duration::from_millis(100)),
            Ok(WebhookEvent::Progress(10))
        );

        let resp = post_target(port, "/?progress_inc=100", "exercise");
        assert!(resp.contains("matched"), "got: {resp}");
        assert_eq!(
            rx.recv_timeout(Duration::from_millis(100)),
            Ok(WebhookEvent::Complete)
        );

        drop(l);
    }

    #[test]
    fn one_hundred_percent_completes() {
        let (l, rx) = start_listener("127.0.0.1", 0, "hold-position".to_string()).unwrap();
        let port = l.port();

        let resp = post_target(port, "/?progress=100", "hold-position");
        assert!(resp.contains("matched"), "got: {resp}");
        assert_eq!(
            rx.recv_timeout(Duration::from_millis(100)),
            Ok(WebhookEvent::Complete)
        );

        drop(l);
    }

    #[test]
    fn invalid_progress_is_rejected() {
        let (l, rx) = start_listener("127.0.0.1", 0, "hold-position".to_string()).unwrap();
        let port = l.port();

        let resp = post_target(port, "/?progress=101", "hold-position");
        assert!(resp.contains("400 Bad Request"), "got: {resp}");
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());

        let resp = post_target(port, "/?progress_inc=101", "hold-position");
        assert!(resp.contains("400 Bad Request"), "got: {resp}");
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());

        let resp = post_target(port, "/?progress=20&progress_inc=10", "hold-position");
        assert!(resp.contains("400 Bad Request"), "got: {resp}");
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());

        drop(l);
    }

    #[test]
    fn progress_still_requires_the_matching_payload() {
        let (l, rx) = start_listener("127.0.0.1", 0, "hold-position".to_string()).unwrap();
        let port = l.port();

        let resp = post_target(port, "/?progress_inc=42", "wrong");
        assert!(resp.contains("ignored"), "got: {resp}");
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());

        let resp = post_target(port, "/?progress_inc=10", "hold-position");
        assert!(resp.contains("progress"), "got: {resp}");
        assert_eq!(
            rx.recv_timeout(Duration::from_millis(100)),
            Ok(WebhookEvent::Progress(10))
        );

        drop(l);
    }

    #[test]
    fn listener_stops_quickly() {
        let (l, _rx) = start_listener("127.0.0.1", 0, "foo".to_string()).unwrap();
        let start = std::time::Instant::now();
        drop(l);
        assert!(
            start.elapsed() < Duration::from_millis(300),
            "stop took {:?}",
            start.elapsed()
        );
    }

    // ---- run_cmd end-to-end (shells out via cmd::output) --------------

    #[test]
    fn run_cmd_parses_multiline_stdout() {
        let webhooks = run_cmd("printf 'drink:Drink water\\nstand:Stand up\\n'").unwrap();
        assert_eq!(webhooks.len(), 2);
        assert_eq!(webhooks[0].payload, "drink");
        assert_eq!(webhooks[0].message, "Drink water");
        assert_eq!(webhooks[1].payload, "stand");
        assert_eq!(webhooks[1].message, "Stand up");
    }

    #[test]
    fn run_cmd_empty_stdout_returns_empty_vec() {
        let webhooks = run_cmd("true").unwrap();
        assert!(webhooks.is_empty());
    }

    #[test]
    fn run_cmd_nonzero_exit_is_error() {
        assert!(run_cmd("echo p:m; exit 1").is_err());
    }

    #[test]
    fn run_cmd_skips_malformed_lines_but_keeps_good_ones() {
        let webhooks = run_cmd("printf 'good:line\\nbad-no-colon\\nalso:good\\n'").unwrap();
        assert_eq!(webhooks.len(), 2);
        assert_eq!(webhooks[0].payload, "good");
        assert_eq!(webhooks[1].payload, "also");
    }

    #[test]
    fn pick_index_in_range() {
        for n in 1..10 {
            for _ in 0..20 {
                assert!(pick_index(n) < n);
                std::thread::sleep(Duration::from_nanos(1));
            }
        }
        assert_eq!(pick_index(0), 0);
    }
}
