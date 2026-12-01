//! HTTP helpers (replacement for `WebClient` / `WebConnection` / `HttpClient`).
//! One shared, keep-alive connection pool instead of a new WebClient per request.

use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::path::Path;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

pub type Result<T> = std::result::Result<T, String>;

static AGENT: LazyLock<ureq::Agent> = LazyLock::new(|| {
    let mut b = ureq::AgentBuilder::new()
        .user_agent("ProjectParadise2-Launcher")
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(60))
        .timeout_write(Duration::from_secs(120))
        .max_idle_connections_per_host(8);
    match native_tls::TlsConnector::new() {
        Ok(tls) => b = b.tls_connector(Arc::new(tls)),
        Err(e) => crate::error!("TLS init failed: {e}"),
    }
    b.build()
});

fn err(e: ureq::Error) -> String {
    match e {
        ureq::Error::Status(code, r) => format!("HTTP {code} ({})", r.get_url()),
        other => other.to_string(),
    }
}

/// GET returning the body as UTF-8 text.
pub fn get_string(url: &str, timeout_secs: u64) -> Result<String> {
    let r = AGENT.get(url).timeout(Duration::from_secs(timeout_secs)).call().map_err(err)?;
    let mut buf = Vec::new();
    r.into_reader().take(256 * 1024 * 1024).read_to_end(&mut buf).map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&buf).trim_start_matches('\u{feff}').to_string())
}

/// GET with extra request headers, body as text.
pub fn get_string_with(url: &str, timeout_secs: u64, headers: &[(&str, &str)]) -> Result<String> {
    let mut req = AGENT.get(url).timeout(Duration::from_secs(timeout_secs));
    for (k, v) in headers {
        req = req.set(k, v);
    }
    let r = req.call().map_err(err)?;
    r.into_string().map_err(|e| e.to_string())
}

/// Result of a conditional GET.
pub enum Conditional {
    /// 304: the cached copy is still current.
    NotModified,
    Fresh { body: String, etag: Option<String>, last_modified: Option<String> },
}

/// GET that sends `If-None-Match` / `If-Modified-Since` when a cached copy exists, so an
/// unchanged file costs a few hundred bytes instead of the whole body.
pub fn get_conditional(url: &str, timeout_secs: u64, etag: Option<&str>, last_modified: Option<&str>) -> Result<Conditional> {
    let mut req = AGENT.get(url).timeout(Duration::from_secs(timeout_secs));
    if let Some(e) = etag {
        req = req.set("If-None-Match", e);
    }
    if let Some(l) = last_modified {
        req = req.set("If-Modified-Since", l);
    }
    let r = req.call().map_err(err)?;
    if r.status() == 304 {
        return Ok(Conditional::NotModified);
    }
    let etag = r.header("ETag").map(str::to_string);
    let last_modified = r.header("Last-Modified").map(str::to_string);
    // into_string() stops at 10 MB; some Modpack.json files are several MB, so read directly.
    let mut body = String::new();
    r.into_reader().take(64 * 1024 * 1024).read_to_string(&mut body).map_err(|e| e.to_string())?;
    Ok(Conditional::Fresh { body, etag, last_modified })
}

/// GET returning raw bytes.
pub fn get_bytes(url: &str, timeout_secs: u64) -> Result<Vec<u8>> {
    let r = AGENT.get(url).timeout(Duration::from_secs(timeout_secs)).call().map_err(err)?;
    let mut buf = Vec::new();
    r.into_reader().take(256 * 1024 * 1024).read_to_end(&mut buf).map_err(|e| e.to_string())?;
    Ok(buf)
}

/// Streams `url` into `dest`. `progress(received, total)` is called at most ~10x per second.
pub fn download_to(url: &str, dest: &Path, mut progress: impl FnMut(u64, u64)) -> Result<u64> {
    let r = AGENT.get(url).call().map_err(err)?;
    let total: u64 = r.header("Content-Length").and_then(|v| v.parse().ok()).unwrap_or(0);
    if let Some(parent) = dest.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut out = BufWriter::with_capacity(1 << 20, File::create(dest).map_err(|e| format!("{}: {e}", dest.display()))?);
    let mut reader = r.into_reader();
    let mut buf = vec![0u8; 256 * 1024];
    let mut received = 0u64;
    let mut last = Instant::now() - Duration::from_secs(1);
    loop {
        let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        received += n as u64;
        if last.elapsed() >= Duration::from_millis(100) {
            progress(received, total);
            last = Instant::now();
        }
    }
    out.flush().map_err(|e| e.to_string())?;
    progress(received, total.max(received));
    Ok(received)
}

/// Multipart upload of a single file in field `field`, with upload progress.
pub fn upload_file(url: &str, field: &str, path: &Path, mut progress: impl FnMut(u64, u64) + Send) -> Result<()> {
    let total = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    let boundary = format!("----PP2Boundary{:016x}", fastrand::u64(..));
    let fname = path.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_else(|| "file".into());
    let head = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"{field}\"; filename=\"{fname}\"\r\nContent-Type: application/octet-stream\r\n\r\n"
    );
    let tail = format!("\r\n--{boundary}--\r\n");
    let len = head.len() as u64 + total + tail.len() as u64;

    struct Progress<R, F> {
        inner: R,
        sent: u64,
        total: u64,
        cb: F,
        last: Instant,
    }
    impl<R: Read, F: FnMut(u64, u64)> Read for Progress<R, F> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = self.inner.read(buf)?;
            self.sent += n as u64;
            if self.last.elapsed() >= Duration::from_millis(100) || n == 0 {
                (self.cb)(self.sent.min(self.total), self.total);
                self.last = Instant::now();
            }
            Ok(n)
        }
    }

    let file = File::open(path).map_err(|e| e.to_string())?;
    let body = std::io::Cursor::new(head.into_bytes())
        .chain(std::io::BufReader::with_capacity(1 << 20, file))
        .chain(std::io::Cursor::new(tail.into_bytes()));
    let reader = Progress { inner: body, sent: 0, total: len, cb: &mut progress, last: Instant::now() };
    AGENT
        .post(url)
        .set("Content-Type", &format!("multipart/form-data; boundary={boundary}"))
        .set("Content-Length", &len.to_string())
        .send(reader)
        .map_err(err)?;
    Ok(())
}

/// Percent-encodes a query value the way `System.Uri` does for the original launcher
/// (reserved chars `+ / =` of base64 are left as-is on purpose, the server expects that).
pub fn query_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'+' | b'/' | b'=' | b'@' | b'!' | b'*' | b'(' | b')' | b'\'' | b',' | b';' | b':' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Full percent-encoding (`Uri.EscapeDataString`).
pub fn escape_data(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// "0.##" style byte formatting used throughout the launcher (`Utils.FormatBytes`).
pub fn format_bytes(bytes: i64) -> String {
    if bytes < 0 {
        return String::new();
    }
    const SUF: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut size = bytes as f64;
    let mut i = 0;
    while size >= 1024.0 && i < SUF.len() - 1 {
        size /= 1024.0;
        i += 1;
    }
    format!("{} {}", trim_num(size), SUF[i])
}

/// `ServiceView.FormatFileSize` ("Bytes" instead of "B").
pub fn format_file_size(bytes: i64) -> String {
    const SUF: [&str; 7] = ["Bytes", "KB", "MB", "GB", "TB", "PB", "EB"];
    let mut size = bytes.max(0) as f64;
    let mut i = 0;
    while size >= 1024.0 && i < SUF.len() - 1 {
        size /= 1024.0;
        i += 1;
    }
    format!("{} {}", trim_num(size), SUF[i])
}

fn trim_num(v: f64) -> String {
    let s = format!("{v:.2}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    s.to_string()
}

/// "1h:02m:03s.004ms" like the original elapsed-time output.
pub fn format_elapsed(d: Duration) -> String {
    let total = d.as_millis() as u64;
    let (h, m, s, ms) = (total / 3_600_000, (total / 60_000) % 60, (total / 1000) % 60, total % 1000);
    let mut out = String::new();
    if h > 0 {
        out += &format!("{h}h:");
    }
    if m > 0 || h > 0 {
        out += &format!("{m:02}m:");
    }
    out += &format!("{s:02}s.{ms:03}ms");
    out
}

/// Compare dotted version strings numerically (`System.Version`).
pub fn version_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let parse = |s: &str| -> Vec<u64> { s.trim().split('.').map(|p| p.trim().parse().unwrap_or(0)).collect() };
    let (mut x, mut y) = (parse(a), parse(b));
    let n = x.len().max(y.len());
    x.resize(n, 0);
    y.resize(n, 0);
    x.cmp(&y)
}
