//! Headless Chrome screenshot capture over the Chrome DevTools Protocol (CDP).
//! Uses a temporary profile populated from the CLI's saved session cookies; never logs cookie values.
use crate::{auth::Session, protocol::SessionExpired};
use anyhow::{anyhow, bail, Context, Result};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use reqwest::{blocking::Client, header};
use reqwest_cookie_store::CookieStoreMutex;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Arc,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub const DEFAULT_VIEWPORT_WIDTH: u32 = 1920;
pub const DEFAULT_VIEWPORT_HEIGHT: u32 = 1400;
pub const DEFAULT_ZOOM: f64 = 0.5;
pub const DEFAULT_WAIT_MS: u64 = 2_500;

#[derive(Debug, Clone)]
pub struct CaptureOptions {
    pub url: String,
    pub viewport_width: u32,
    pub viewport_height: u32,
    pub zoom: f64,
    pub wait_ms: u64,
    pub chrome_bin: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct CaptureResult {
    pub png_bytes: Vec<u8>,
    pub final_url: String,
    pub title: String,
}

/// Parse `WxH` viewport dimensions, e.g. `1920x1400`.
pub fn parse_viewport(raw: &str) -> Result<(u32, u32)> {
    let trimmed = raw.trim();
    let (w, h) = trimmed.split_once(['x', 'X']).ok_or_else(|| {
        anyhow!("Invalid --viewport {raw:?}: expected WIDTHxHEIGHT (e.g. 1920x1400)")
    })?;
    let width: u32 = w
        .trim()
        .parse()
        .map_err(|_| anyhow!("Invalid viewport width in {raw:?}"))?;
    let height: u32 = h
        .trim()
        .parse()
        .map_err(|_| anyhow!("Invalid viewport height in {raw:?}"))?;
    if !(320..=7680).contains(&width) || !(240..=4320).contains(&height) {
        bail!("--viewport {raw:?} is out of range (width 320..=7680, height 240..=4320)");
    }
    Ok((width, height))
}

/// Validate CSS zoom factor (0.2..=2.0).
pub fn validate_zoom(zoom: f64) -> Result<f64> {
    if !zoom.is_finite() || !(0.2..=2.0).contains(&zoom) {
        bail!("--zoom must be between 0.2 and 2.0 (got {zoom})");
    }
    Ok(zoom)
}

/// Find a Chrome or Chromium executable.
pub fn find_chrome(explicit: Option<&Path>) -> Result<PathBuf> {
    if let Some(path) = explicit {
        if path.is_file() {
            return Ok(path.to_path_buf());
        }
        bail!("Chrome binary not found at {}", path.display());
    }
    if let Ok(env_bin) = std::env::var("GPHOTOS_CHROME_BIN") {
        let trimmed = env_bin.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            if p.is_file() {
                return Ok(p);
            }
            bail!("GPHOTOS_CHROME_BIN points to missing file {}", p.display());
        }
    }

    let path_names: &[&str] = if cfg!(windows) {
        &["chrome.exe", "msedge.exe"]
    } else {
        &[
            "google-chrome",
            "google-chrome-stable",
            "chromium",
            "chromium-browser",
            "chrome",
        ]
    };
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            for name in path_names {
                let candidate = dir.join(name);
                if candidate.is_file() {
                    return Ok(candidate);
                }
            }
        }
    }

    let fallback_paths: Vec<PathBuf> = platform_chrome_paths();
    for candidate in fallback_paths {
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    bail!(
        "Could not find Chrome or Chromium. Install Google Chrome/Chromium or pass --chrome PATH (or set GPHOTOS_CHROME_BIN)"
    )
}

#[cfg(target_os = "macos")]
fn platform_chrome_paths() -> Vec<PathBuf> {
    vec![
        PathBuf::from("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"),
        PathBuf::from("/Applications/Chromium.app/Contents/MacOS/Chromium"),
        PathBuf::from("/Applications/Brave Browser.app/Contents/MacOS/Brave Browser"),
    ]
}

#[cfg(windows)]
fn platform_chrome_paths() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for env_key in ["PROGRAMFILES", "PROGRAMFILES(X86)", "LOCALAPPDATA"] {
        if let Some(base) = std::env::var_os(env_key) {
            let base = PathBuf::from(base);
            out.push(base.join(r"Google\Chrome\Application\chrome.exe"));
            out.push(base.join(r"Chromium\Application\chrome.exe"));
        }
    }
    out
}

#[cfg(not(any(target_os = "macos", windows)))]
fn platform_chrome_paths() -> Vec<PathBuf> {
    vec![
        PathBuf::from("/usr/bin/google-chrome"),
        PathBuf::from("/usr/bin/google-chrome-stable"),
        PathBuf::from("/usr/bin/chromium"),
        PathBuf::from("/usr/bin/chromium-browser"),
        PathBuf::from("/snap/bin/chromium"),
    ]
}

/// Convert the CLI's cookie store into CDP `Network.setCookies` objects.
pub fn session_to_cdp_cookies(session: &Session) -> Result<Vec<Value>> {
    let store = session.store()?;
    let mut cookies = Vec::new();
    for c in store.iter_unexpired() {
        let Some(domain) = c.domain.as_cow() else {
            continue;
        };
        let path: &str = c.path.as_ref();
        let secure = c.secure().unwrap_or(true);
        let http_only = c.http_only().unwrap_or(false);
        let mut obj = json!({
            "name": c.name(),
            "value": c.value(),
            "path": path,
            "secure": secure,
            "httpOnly": http_only,
        });
        if let Some(map) = obj.as_object_mut() {
            // photos.fife.usercontent.google.com is on the Public Suffix List (cross-site from
            // photos.google.com), so Secure cookies need SameSite=None to load thumbnails.
            if secure {
                map.insert("sameSite".to_owned(), json!("None"));
            }
            if matches!(c.domain, cookie_store::CookieDomain::HostOnly(_)) {
                map.insert("url".to_owned(), json!(format!("https://{domain}{path}")));
            } else {
                let d = if domain.starts_with('.') {
                    domain.as_ref().to_owned()
                } else {
                    format!(".{domain}")
                };
                map.insert("domain".to_owned(), json!(d));
            }
            if let cookie_store::CookieExpiration::AtUtc(dt) = c.expires {
                let ts = dt.unix_timestamp();
                if ts > 0 {
                    map.insert("expires".to_owned(), json!(ts));
                }
            }
        }
        cookies.push(obj);
    }
    if cookies.is_empty() {
        return Err(SessionExpired.into());
    }
    Ok(cookies)
}

/// Rewrite a `photos.fife.usercontent.google.com` thumbnail URL to `lh3.googleusercontent.com`
/// so it can be fetched with the CLI's `.google.com` session cookies.
pub fn rewrite_fife_url_to_lh3(raw: &str) -> Option<String> {
    let parsed = url::Url::parse(raw).ok()?;
    if parsed.scheme() != "https" || parsed.host_str() != Some("photos.fife.usercontent.google.com")
    {
        return None;
    }
    let mut rewritten = parsed;
    rewritten.set_host(Some("lh3.googleusercontent.com")).ok()?;
    rewritten.set_query(None);
    Some(rewritten.to_string())
}

/// Launch headless Chrome with the session's cookies, navigate to `options.url`, zoom out,
/// wait for thumbnails to render, and capture a single-page PNG screenshot.
pub fn capture_photos_screenshot(
    session: &Session,
    options: &CaptureOptions,
) -> Result<CaptureResult> {
    let chrome_bin = find_chrome(options.chrome_bin.as_deref())?;
    let cdp_cookies = session_to_cdp_cookies(session)?;
    let profile_dir = tempfile::tempdir().context("Could not create temporary Chrome profile")?;
    let port = pick_unused_port()?;

    let mut cmd = Command::new(&chrome_bin);
    cmd.args([
        "--headless=new",
        "--disable-gpu",
        "--no-first-run",
        "--no-default-browser-check",
        "--disable-extensions",
        "--disable-background-networking",
        "--disable-sync",
        "--metrics-recording-only",
        "--mute-audio",
        "--hide-scrollbars",
        "--remote-debugging-address=127.0.0.1",
    ])
    .arg(format!("--remote-debugging-port={port}"))
    .arg(format!("--user-data-dir={}", profile_dir.path().display()))
    .arg(format!(
        "--window-size={},{}",
        options.viewport_width, options.viewport_height
    ))
    .arg("about:blank")
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null());

    // On Linux containers/VMs running as root, Chrome requires --no-sandbox.
    #[cfg(target_os = "linux")]
    if is_effective_root() {
        cmd.arg("--no-sandbox");
    }

    let child = cmd
        .spawn()
        .with_context(|| format!("Failed to launch Chrome ({})", chrome_bin.display()))?;
    let _guard = ChildGuard(child);

    let ws_url = wait_for_page_ws_url(port, Duration::from_secs(15))?;
    let mut cdp = CdpClient::connect(&ws_url)?;

    let logical_width = ((options.viewport_width as f64) / options.zoom).round() as u32;
    let logical_height = ((options.viewport_height as f64) / options.zoom).round() as u32;
    let cookie_jar = Arc::new(CookieStoreMutex::new(session.store()?));
    let img_http = Client::builder()
        .cookie_provider(cookie_jar)
        .timeout(Duration::from_secs(10))
        .connect_timeout(Duration::from_secs(5))
        .user_agent("Mozilla/5.0")
        .build()?;

    cdp.call("Network.enable", json!({}))?;
    cdp.call("Page.enable", json!({}))?;
    cdp.call(
        "Fetch.enable",
        json!({
            "patterns": [{
                "urlPattern": "https://photos.fife.usercontent.google.com/*",
                "requestStage": "Request",
            }],
        }),
    )?;
    cdp.call(
        "Emulation.setDeviceMetricsOverride",
        json!({
            "width": logical_width,
            "height": logical_height,
            "deviceScaleFactor": options.zoom,
            "mobile": false,
        }),
    )?;
    cdp.call("Network.setCookies", json!({ "cookies": cdp_cookies }))?;
    cdp.call("Page.navigate", json!({ "url": options.url }))?;

    // Wait for page load, fulfill paused FIFE thumbnail requests via lh3.googleusercontent.com,
    // and wait until tiles become visible (or empty results appear).
    let load_deadline = Instant::now() + Duration::from_secs(25);
    let mut ready_since: Option<Instant> = None;
    let mut last_fulfilled_at: Option<Instant> = None;
    loop {
        if Instant::now() >= load_deadline {
            break;
        }
        let state = eval_json(
            &mut cdp,
            r#"(() => {
                const href = String(location.href || "");
                const ready = document.readyState === "complete";
                const tiles = Array.from(document.querySelectorAll(".RY3tic"));
                const totalTiles = tiles.length;
                const visibleTiles = tiles.filter(el => {
                    const bg = el.getAttribute("data-latest-bg") || getComputedStyle(el).backgroundImage || "";
                    return bg.includes("http") && getComputedStyle(el).opacity !== "0";
                }).length;
                const bodyText = (document.body && document.body.innerText || "").slice(0, 600);
                const empty = /no results|nothing found|no photos/i.test(bodyText);
                return { href, ready, totalTiles, visibleTiles, empty };
            })()"#,
        )?;
        let fulfilled = cdp.flush_paused_requests(&img_http);
        if fulfilled > 0 {
            last_fulfilled_at = Some(Instant::now());
        }
        let href = state.get("href").and_then(Value::as_str).unwrap_or("");
        if is_sign_in_redirect(href) {
            return Err(SessionExpired.into());
        }
        let ready = state.get("ready").and_then(Value::as_bool).unwrap_or(false);
        let total_tiles = state.get("totalTiles").and_then(Value::as_u64).unwrap_or(0);
        let visible_tiles = state
            .get("visibleTiles")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let empty = state.get("empty").and_then(Value::as_bool).unwrap_or(false);
        if ready {
            let first = ready_since.get_or_insert_with(Instant::now);
            let settle_ms = options.wait_ms.max(500);
            let quiet_since_last = last_fulfilled_at
                .map(|t| t.elapsed() >= Duration::from_millis(800))
                .unwrap_or(true);
            if empty && first.elapsed() >= Duration::from_millis(1_500) {
                break;
            }
            if total_tiles > 0
                && visible_tiles > 0
                && quiet_since_last
                && (visible_tiles >= total_tiles
                    || first.elapsed() >= Duration::from_millis(settle_ms + 2_000))
            {
                break;
            }
            if total_tiles == 0 && first.elapsed() >= Duration::from_secs(6) {
                break;
            }
        }
        thread::sleep(Duration::from_millis(200));
    }
    // Drain any final paused requests and give Chrome a moment to composite painted tiles.
    let _ = cdp.flush_paused_requests(&img_http);
    thread::sleep(Duration::from_millis(400));

    let meta = eval_json(
        &mut cdp,
        r#"(() => ({ href: String(location.href || ""), title: String(document.title || "") }))()"#,
    )?;
    let final_url = meta
        .get("href")
        .and_then(Value::as_str)
        .unwrap_or(&options.url)
        .to_owned();
    if is_sign_in_redirect(&final_url) {
        return Err(SessionExpired.into());
    }
    let title = meta
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();

    let shot = cdp.call("Page.captureScreenshot", json!({ "format": "png" }))?;
    let b64 = shot
        .get("data")
        .and_then(Value::as_str)
        .context("Chrome did not return screenshot data")?;
    let png_bytes = BASE64
        .decode(b64)
        .context("Chrome returned invalid base64 screenshot data")?;

    Ok(CaptureResult {
        png_bytes,
        final_url,
        title,
    })
}

fn eval_json(cdp: &mut CdpClient, expression: &str) -> Result<Value> {
    let reply = cdp.call(
        "Runtime.evaluate",
        json!({
            "expression": expression,
            "returnByValue": true,
            "awaitPromise": true,
        }),
    )?;
    Ok(reply
        .get("result")
        .and_then(|r| r.get("value"))
        .cloned()
        .unwrap_or(Value::Null))
}

fn is_sign_in_redirect(url_str: &str) -> bool {
    url::Url::parse(url_str)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .is_some_and(|h| h == "accounts.google.com")
}

fn pick_unused_port() -> Result<u16> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .context("Could not bind a local port for Chrome DevTools")?;
    Ok(listener.local_addr()?.port())
}

#[cfg(target_os = "linux")]
fn is_effective_root() -> bool {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("Uid:"))
                .and_then(|l| l.split_whitespace().nth(2))
                .map(|euid| euid == "0")
        })
        .unwrap_or(false)
}

fn wait_for_page_ws_url(port: u16, timeout: Duration) -> Result<String> {
    let http = Client::builder().timeout(Duration::from_secs(2)).build()?;
    let list_url = format!("http://127.0.0.1:{port}/json/list");
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Ok(resp) = http.get(&list_url).send() {
            if let Ok(targets) = resp.json::<Vec<Value>>() {
                if let Some(ws) = targets
                    .iter()
                    .find(|t| t.get("type").and_then(Value::as_str) == Some("page"))
                    .and_then(|t| t.get("webSocketDebuggerUrl"))
                    .and_then(Value::as_str)
                {
                    return Ok(ws.to_owned());
                }
            }
        }
        thread::sleep(Duration::from_millis(150));
    }
    bail!("Chrome DevTools did not become reachable on 127.0.0.1:{port}")
}

struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Minimal RFC 6455 WebSocket client for local Chrome DevTools Protocol communication.
struct CdpClient {
    stream: TcpStream,
    buf: Vec<u8>,
    next_id: u64,
    mask_counter: u64,
    paused_requests: Vec<(String, String)>,
}

impl CdpClient {
    fn connect(ws_url: &str) -> Result<Self> {
        let parsed = url::Url::parse(ws_url).context("Invalid DevTools WebSocket URL")?;
        let host = parsed.host_str().unwrap_or("");
        if host != "127.0.0.1" && host != "localhost" {
            bail!("Refusing non-local Chrome DevTools endpoint");
        }
        let port = parsed
            .port()
            .context("DevTools WebSocket URL is missing a port")?;
        let path = match parsed.query() {
            Some(q) => format!("{}?{q}", parsed.path()),
            None => parsed.path().to_owned(),
        };

        let mut stream = TcpStream::connect((host, port))
            .context("Could not connect to Chrome DevTools WebSocket")?;
        stream.set_read_timeout(Some(Duration::from_secs(30)))?;
        stream.set_write_timeout(Some(Duration::from_secs(15)))?;

        let key_bytes = pseudo_random_bytes(16, 0);
        let ws_key = BASE64.encode(key_bytes);
        let req = format!(
            "GET {path} HTTP/1.1\r\nHost: {host}:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {ws_key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        stream.write_all(req.as_bytes())?;

        let mut buf = Vec::new();
        let mut tmp = [0u8; 4096];
        let header_end = loop {
            let n = stream.read(&mut tmp)?;
            if n == 0 {
                bail!("Chrome DevTools closed the connection during WebSocket handshake");
            }
            buf.extend_from_slice(&tmp[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
            if buf.len() > 64 * 1024 {
                bail!("Chrome DevTools handshake response too large");
            }
        };
        let status_line = String::from_utf8_lossy(&buf[..header_end])
            .lines()
            .next()
            .unwrap_or("")
            .to_owned();
        if !status_line.contains(" 101 ") {
            bail!("Chrome DevTools refused WebSocket upgrade: {status_line}");
        }
        let leftover = buf.split_off(header_end);
        Ok(Self {
            stream,
            buf: leftover,
            next_id: 1,
            mask_counter: 1,
            paused_requests: Vec::new(),
        })
    }

    fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id;
        self.next_id += 1;
        let payload = serde_json::to_vec(&json!({
            "id": id,
            "method": method,
            "params": params,
        }))?;
        self.send_frame(0x1, &payload)?;
        loop {
            let msg = self.recv_json()?;
            if msg.get("method").and_then(Value::as_str) == Some("Fetch.requestPaused") {
                if let (Some(req_id), Some(url)) = (
                    msg.get("params")
                        .and_then(|p| p.get("requestId"))
                        .and_then(Value::as_str),
                    msg.get("params")
                        .and_then(|p| p.get("request"))
                        .and_then(|r| r.get("url"))
                        .and_then(Value::as_str),
                ) {
                    self.paused_requests
                        .push((req_id.to_owned(), url.to_owned()));
                }
                continue;
            }
            if msg.get("id").and_then(Value::as_u64) == Some(id) {
                if let Some(err) = msg.get("error") {
                    let message = err
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown CDP error");
                    bail!("Chrome DevTools {method} failed: {message}");
                }
                return Ok(msg.get("result").cloned().unwrap_or(Value::Null));
            }
        }
    }

    fn flush_paused_requests(&mut self, http: &Client) -> usize {
        if self.paused_requests.is_empty() {
            return 0;
        }
        type FetchedTile = (String, Option<(String, Vec<u8>)>);
        let batch = std::mem::take(&mut self.paused_requests);
        let count = batch.len();
        for chunk in batch.chunks(12) {
            let fetched: Vec<FetchedTile> = thread::scope(|scope| {
                let handles: Vec<_> = chunk
                    .iter()
                    .map(|(req_id, url)| {
                        scope.spawn(move || {
                            let Some(lh3) = rewrite_fife_url_to_lh3(url) else {
                                return (req_id.clone(), None);
                            };
                            let fetched = http
                                .get(&lh3)
                                .send()
                                .ok()
                                .filter(|r| r.status().is_success())
                                .and_then(|r| {
                                    let ct = r
                                        .headers()
                                        .get(header::CONTENT_TYPE)
                                        .and_then(|v| v.to_str().ok())
                                        .unwrap_or("image/jpeg")
                                        .to_owned();
                                    if !ct.starts_with("image/") {
                                        return None;
                                    }
                                    let bytes = r.bytes().ok()?.to_vec();
                                    Some((ct, bytes))
                                });
                            (req_id.clone(), fetched)
                        })
                    })
                    .collect();
                handles.into_iter().filter_map(|h| h.join().ok()).collect()
            });
            for (req_id, outcome) in fetched {
                match outcome {
                    Some((content_type, bytes)) => {
                        let _ = self.call(
                            "Fetch.fulfillRequest",
                            json!({
                                "requestId": req_id,
                                "responseCode": 200,
                                "responseHeaders": [
                                    { "name": "Content-Type", "value": content_type },
                                    { "name": "Access-Control-Allow-Origin", "value": "https://photos.google.com" },
                                    { "name": "Access-Control-Allow-Credentials", "value": "true" },
                                    { "name": "Cross-Origin-Resource-Policy", "value": "cross-origin" },
                                ],
                                "body": BASE64.encode(&bytes),
                            }),
                        );
                    }
                    None => {
                        let _ = self.call(
                            "Fetch.failRequest",
                            json!({
                                "requestId": req_id,
                                "errorReason": "Failed",
                            }),
                        );
                    }
                }
            }
        }
        count
    }

    fn send_frame(&mut self, opcode: u8, data: &[u8]) -> Result<()> {
        let mut frame = Vec::with_capacity(data.len() + 14);
        frame.push(0x80 | (opcode & 0x0F));
        let len = data.len();
        if len < 126 {
            frame.push(0x80 | (len as u8));
        } else if len < 65536 {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            frame.push(0x80 | 127);
            frame.extend_from_slice(&(len as u64).to_be_bytes());
        }
        self.mask_counter += 1;
        let mask_vec = pseudo_random_bytes(4, self.mask_counter);
        let mask = [mask_vec[0], mask_vec[1], mask_vec[2], mask_vec[3]];
        frame.extend_from_slice(&mask);
        for (i, b) in data.iter().enumerate() {
            frame.push(b ^ mask[i % 4]);
        }
        self.stream.write_all(&frame)?;
        Ok(())
    }

    fn read_exact_buf(&mut self, n: usize) -> Result<Vec<u8>> {
        let mut tmp = [0u8; 65536];
        while self.buf.len() < n {
            let read = self.stream.read(&mut tmp)?;
            if read == 0 {
                bail!("Chrome DevTools closed the WebSocket connection");
            }
            self.buf.extend_from_slice(&tmp[..read]);
        }
        let rest = self.buf.split_off(n);
        let out = std::mem::replace(&mut self.buf, rest);
        Ok(out)
    }

    fn recv_json(&mut self) -> Result<Value> {
        let mut message = Vec::new();
        loop {
            let hdr = self.read_exact_buf(2)?;
            let fin = (hdr[0] & 0x80) != 0;
            let opcode = hdr[0] & 0x0F;
            let masked = (hdr[1] & 0x80) != 0;
            let mut len = (hdr[1] & 0x7F) as usize;
            if len == 126 {
                let ext = self.read_exact_buf(2)?;
                len = u16::from_be_bytes([ext[0], ext[1]]) as usize;
            } else if len == 127 {
                let ext = self.read_exact_buf(8)?;
                len = u64::from_be_bytes([
                    ext[0], ext[1], ext[2], ext[3], ext[4], ext[5], ext[6], ext[7],
                ]) as usize;
            }
            let mask = if masked {
                Some(self.read_exact_buf(4)?)
            } else {
                None
            };
            let mut payload = self.read_exact_buf(len)?;
            if let Some(m) = mask {
                for (i, b) in payload.iter_mut().enumerate() {
                    *b ^= m[i % 4];
                }
            }
            match opcode {
                0x8 => bail!("Chrome DevTools closed the WebSocket connection"),
                0x9 => {
                    self.send_frame(0xA, &payload)?;
                    continue;
                }
                0xA => continue,
                _ => {
                    message.extend_from_slice(&payload);
                    if fin {
                        return serde_json::from_slice(&message)
                            .context("Invalid JSON frame from Chrome DevTools");
                    }
                }
            }
        }
    }
}

fn pseudo_random_bytes(len: usize, salt: u64) -> Vec<u8> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut hasher = Sha256::new();
    hasher.update(nanos.to_le_bytes());
    hasher.update(std::process::id().to_le_bytes());
    hasher.update(salt.to_le_bytes());
    let digest = hasher.finalize();
    digest[..len.min(digest.len())].to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest_cookie_store::CookieStore;

    #[test]
    fn parses_valid_and_rejects_invalid_viewports() {
        assert_eq!(parse_viewport("1920x1400").unwrap(), (1920, 1400));
        assert_eq!(parse_viewport("1600X1200").unwrap(), (1600, 1200));
        for bad in ["", "1920", "100x100", "99999x1000", "abcxdef", "1920x0"] {
            assert!(parse_viewport(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn validates_zoom_bounds() {
        assert_eq!(validate_zoom(0.5).unwrap(), 0.5);
        assert_eq!(validate_zoom(1.0).unwrap(), 1.0);
        assert!(validate_zoom(0.1).is_err());
        assert!(validate_zoom(2.5).is_err());
        assert!(validate_zoom(f64::NAN).is_err());
    }

    #[test]
    fn converts_session_cookies_preserving_domain_vs_host_only() {
        let mut store = CookieStore::default();
        let origin = url::Url::parse("https://photos.google.com/").unwrap();
        store
            .parse(
                "SID=abc; Domain=.google.com; Path=/; Secure; HttpOnly",
                &origin,
            )
            .unwrap();
        store
            .parse("__Host-GAPS=xyz; Path=/; Secure", &origin)
            .unwrap();
        let session = Session::new(&store, 0, None).unwrap();
        let cookies = session_to_cdp_cookies(&session).unwrap();
        assert_eq!(cookies.len(), 2);
        let sid = cookies.iter().find(|c| c["name"] == "SID").unwrap();
        assert_eq!(sid["domain"], ".google.com");
        assert_eq!(sid["secure"], true);
        assert_eq!(sid["httpOnly"], true);
        assert_eq!(sid["sameSite"], "None");
        assert!(sid.get("url").is_none());

        let gaps = cookies.iter().find(|c| c["name"] == "__Host-GAPS").unwrap();
        assert_eq!(gaps["url"], "https://photos.google.com/");
        assert!(gaps.get("domain").is_none());
    }

    #[test]
    fn rewrites_fife_thumbnail_urls_to_lh3_only() {
        assert_eq!(
            rewrite_fife_url_to_lh3(
                "https://photos.fife.usercontent.google.com/pw/ABC=w300-h400?authuser=0"
            )
            .as_deref(),
            Some("https://lh3.googleusercontent.com/pw/ABC=w300-h400")
        );
        assert!(rewrite_fife_url_to_lh3("https://evil.example/pw/ABC").is_none());
        assert!(
            rewrite_fife_url_to_lh3("http://photos.fife.usercontent.google.com/pw/ABC").is_none()
        );
    }

    #[test]
    fn detects_google_sign_in_redirect() {
        assert!(is_sign_in_redirect(
            "https://accounts.google.com/ServiceLogin?service=lh2"
        ));
        assert!(!is_sign_in_redirect(
            "https://photos.google.com/u/0/search/December%202005"
        ));
    }
}
