//! Local per-job HTTP/CONNECT proxy for `yt-dlp`.
//!
//! Routing media subprocess traffic through this loopback proxy solves three things together:
//! 1. Upstream connections use BloodLust's active `Http` proxy/TLS/timeout settings without putting
//!    proxy credentials on the `yt-dlp` command line.
//! 2. Transferred bytes draw from the job's `veins::Share`, preserving shared global/queue/site
//!    bandwidth caps and live `VeinOrder::Limit` updates.
//! 3. Secret and custom request headers are injected only on same-host HTTP requests and never
//!    forwarded to third-party hosts or across cross-host redirects (CWE-201).

use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use bloodlust_link::protocol::{Header, Request, TroubleKind};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::runtime::Handle;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::sleep_until;

use crate::http::{Address, Dialled, Http, basic, is_harmless, is_secret};
use crate::trouble::{Result, trouble};
use crate::veins::Share;

const MAX_HEAD: usize = 64 * 1024;
const COPY_BUF: usize = 16 * 1024;
const HOP_BY_HOP: [&str; 9] = [
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "proxy-connection",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
];

static COUNTER: AtomicU64 = AtomicU64::new(1);

/// Running loopback proxy bound to `127.0.0.1` for a single `yt-dlp` invocation.
pub(super) struct MediaProxy {
    addr: SocketAddr,
    token: String,
    shutdown: Option<oneshot::Sender<()>>,
    task: JoinHandle<()>,
}

struct Context {
    http: Arc<Http>,
    request: Request,
    origin: Option<Address>,
    share: Option<Share>,
    expected_auth: String,
}

impl MediaProxy {
    pub(super) fn start(
        runtime: &Handle,
        http: Arc<Http>,
        request: Request,
        share: Option<Share>,
    ) -> Result<Self> {
        let token = make_token();
        let expected_auth = basic(&("bl".to_owned(), token.clone()));
        let origin = Address::parse(&request.url).ok();

        let std_listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|err| {
            trouble(
                TroubleKind::Unable,
                format!("cannot start local media proxy: {err}"),
            )
        })?;
        std_listener.set_nonblocking(true).map_err(|err| {
            trouble(
                TroubleKind::Unable,
                format!("cannot configure local media proxy: {err}"),
            )
        })?;
        let addr = std_listener.local_addr().map_err(|err| {
            trouble(
                TroubleKind::Unable,
                format!("cannot inspect local media proxy address: {err}"),
            )
        })?;

        let _guard = runtime.enter();
        let listener = TcpListener::from_std(std_listener).map_err(|err| {
            trouble(
                TroubleKind::Unable,
                format!("cannot register local media proxy: {err}"),
            )
        })?;

        let ctx = Arc::new(Context {
            http,
            request,
            origin,
            share,
            expected_auth,
        });
        let (tx, mut rx) = oneshot::channel();
        let task = runtime.spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut rx => break,
                    accepted = listener.accept() => {
                        let Ok((stream, _)) = accepted else { break };
                        let ctx = Arc::clone(&ctx);
                        tokio::spawn(async move {
                            let _ = handle_client(stream, ctx).await;
                        });
                    }
                }
            }
        });

        Ok(Self {
            addr,
            token,
            shutdown: Some(tx),
            task,
        })
    }

    /// Loopback proxy URL containing the per-job random token (written only to a private config).
    pub(super) fn url(&self) -> String {
        format!("http://bl:{}@{}", self.token, self.addr)
    }
}

impl Drop for MediaProxy {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        self.task.abort();
    }
}

fn make_token() -> String {
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let pid = std::process::id();
    let a = RandomState::new().hash_one((seq, nanos, pid, 1_u8));
    let b = RandomState::new().hash_one((nanos, pid, seq, 2_u8));
    format!("{a:016x}{b:016x}")
}

fn is_home(origin: Option<&Address>, target: &Address) -> bool {
    let Some(first) = origin else {
        return false;
    };
    first.host() == target.host()
        && first.port() == target.port()
        && (target.https() || !first.https())
}

async fn handle_client(mut client: TcpStream, ctx: Arc<Context>) -> std::io::Result<()> {
    let _ = client.set_nodelay(true);
    let (head_bytes, leftover) = read_head(&mut client).await?;
    if head_bytes.is_empty() {
        return Ok(());
    }

    let mut headers_buf = [httparse::EMPTY_HEADER; 64];
    let mut parsed = httparse::Request::new(&mut headers_buf);
    let Ok(httparse::Status::Complete(_)) = parsed.parse(&head_bytes) else {
        let _ = client
            .write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n")
            .await;
        return Ok(());
    };

    let Some(method) = parsed.method else {
        return Ok(());
    };
    let Some(path) = parsed.path else {
        return Ok(());
    };

    let mut auth_ok = false;
    let mut content_length: u64 = 0;
    let mut incoming: Vec<(String, String)> = Vec::new();
    for h in parsed.headers {
        let value = String::from_utf8_lossy(h.value).trim().to_owned();
        if h.name.eq_ignore_ascii_case("proxy-authorization") {
            if value == ctx.expected_auth {
                auth_ok = true;
            }
            continue;
        }
        if h.name.eq_ignore_ascii_case("content-length")
            && let Ok(len) = value.parse::<u64>()
        {
            content_length = len;
        }
        incoming.push((h.name.to_owned(), value));
    }

    if !auth_ok {
        let _ = client
            .write_all(
                b"HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Basic realm=\"BloodLust\"\r\nConnection: close\r\n\r\n",
            )
            .await;
        return Ok(());
    }

    if method.eq_ignore_ascii_case("CONNECT") {
        let target_url = format!("https://{path}/");
        let Ok(addr) = Address::parse(&target_url) else {
            let _ = client
                .write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n")
                .await;
            return Ok(());
        };
        let Ok(upstream) = ctx.http.dial_tunnel(&addr).await else {
            let _ = client
                .write_all(b"HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\n\r\n")
                .await;
            return Ok(());
        };
        client
            .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
            .await?;
        client.flush().await?;

        let (mut c_read, mut c_write) = tokio::io::split(client);
        let (mut u_read, mut u_write) = tokio::io::split(upstream);
        if !leftover.is_empty() {
            u_write.write_all(&leftover).await?;
        }
        let mut share = ctx.share.clone();
        let up = async {
            let _ = tokio::io::copy(&mut c_read, &mut u_write).await;
            let _ = u_write.shutdown().await;
        };
        let down = async {
            let _ = copy_throttled(&mut u_read, &mut c_write, share.as_mut()).await;
            let _ = c_write.shutdown().await;
        };
        tokio::join!(up, down);
        return Ok(());
    }

    let Ok(addr) = Address::parse(path) else {
        let _ = client
            .write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n")
            .await;
        return Ok(());
    };
    let Ok(Dialled {
        wire: mut upstream,
        proxy,
    }) = ctx.http.dial_plain(&addr).await
    else {
        let _ = client
            .write_all(b"HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\n\r\n")
            .await;
        return Ok(());
    };

    let home = is_home(ctx.origin.as_ref(), &addr);
    let out_head = build_http_head(
        method,
        &addr,
        proxy.as_deref(),
        &incoming,
        &ctx.request,
        home,
    );
    upstream.write_all(out_head.as_bytes()).await?;
    if !leftover.is_empty() {
        upstream.write_all(&leftover).await?;
    }
    let remaining_body = content_length.saturating_sub(leftover.len() as u64);
    if remaining_body > 0 {
        let mut limited = (&mut client).take(remaining_body);
        let _ = tokio::io::copy(&mut limited, &mut upstream).await;
    }
    upstream.flush().await?;

    let mut share = ctx.share.clone();
    let _ = copy_throttled(&mut upstream, &mut client, share.as_mut()).await;
    let _ = client.shutdown().await;
    Ok(())
}

fn build_http_head(
    method: &str,
    addr: &Address,
    proxy_login: Option<&str>,
    incoming: &[(String, String)],
    request: &Request,
    home: bool,
) -> String {
    let mut head = String::with_capacity(512);
    if let Some(login) = proxy_login {
        let whole = addr.as_str().split('#').next().unwrap_or_default();
        head.push_str(method);
        head.push(' ');
        head.push_str(whole);
        head.push_str(" HTTP/1.1\r\n");
        if !login.is_empty() {
            head.push_str("Proxy-Authorization: ");
            head.push_str(login);
            head.push_str("\r\n");
        }
    } else {
        head.push_str(method);
        head.push(' ');
        head.push_str(&addr.target());
        head.push_str(" HTTP/1.1\r\n");
    }

    let mut has_host = false;
    let mut forwarded_names: Vec<String> = Vec::new();
    for (name, value) in incoming {
        if HOP_BY_HOP.iter().any(|hop| name.eq_ignore_ascii_case(hop)) {
            continue;
        }
        if !home && is_secret(name) {
            continue;
        }
        if name.eq_ignore_ascii_case("host") {
            has_host = true;
        }
        if valid_header(name, value) {
            head.push_str(name);
            head.push_str(": ");
            head.push_str(value);
            head.push_str("\r\n");
            forwarded_names.push(name.to_ascii_lowercase());
        }
    }

    if !has_host {
        head.push_str("Host: ");
        head.push_str(&addr.authority());
        head.push_str("\r\n");
    }

    if home {
        let has_login = !request.user.is_empty();
        if has_login && !forwarded_names.iter().any(|n| n == "authorization") {
            let auth = basic(&(request.user.clone(), request.password.clone()));
            head.push_str("Authorization: ");
            head.push_str(&auth);
            head.push_str("\r\n");
            forwarded_names.push("authorization".to_owned());
        }
        for Header { name, value } in &request.headers {
            let lower = name.to_ascii_lowercase();
            if HOP_BY_HOP.iter().any(|hop| lower == *hop)
                || matches!(
                    lower.as_str(),
                    "host"
                        | "range"
                        | "if-range"
                        | "content-length"
                        | "accept-encoding"
                        | "expect"
                        | "user-agent"
                        | "referer"
                )
                || (has_login && lower == "authorization")
                || forwarded_names.iter().any(|n| n == &lower)
            {
                continue;
            }
            if !is_harmless(name) && valid_header(name, value) {
                head.push_str(name);
                head.push_str(": ");
                head.push_str(value);
                head.push_str("\r\n");
                forwarded_names.push(lower);
            }
        }
    }

    head.push_str("Connection: close\r\n\r\n");
    head
}

fn valid_header(name: &str, value: &str) -> bool {
    !value.is_empty()
        && !value.contains(['\r', '\n', '\0'])
        && !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.!#$%&'*+^`|~".contains(&byte))
}

async fn read_head(stream: &mut TcpStream) -> std::io::Result<(Vec<u8>, Vec<u8>)> {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0_u8; 2048];
    loop {
        if let Some(pos) = find_header_end(&buf) {
            let leftover = buf.split_off(pos);
            return Ok((buf, leftover));
        }
        if buf.len() >= MAX_HEAD {
            return Ok((Vec::new(), Vec::new()));
        }
        let n = stream.read(&mut chunk).await?;
        if n == 0 {
            return Ok((Vec::new(), Vec::new()));
        }
        if let Some(slice) = chunk.get(..n) {
            buf.extend_from_slice(slice);
        }
    }
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4)
}

async fn copy_throttled<R, W>(
    reader: &mut R,
    writer: &mut W,
    mut share: Option<&mut Share>,
) -> std::io::Result<u64>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut total: u64 = 0;
    let mut buf = vec![0_u8; COPY_BUF];
    let mut granted: usize = 0;

    loop {
        let mut cap = buf.len();
        if let Some(share_ref) = share.as_deref_mut()
            && share_ref.is_limited()
        {
            while granted == 0 {
                if !share_ref.is_limited() {
                    break;
                }
                let (at, bytes) = share_ref.take();
                tokio::select! {
                    () = sleep_until(at) => {
                        granted = bytes;
                    }
                    () = share_ref.changed() => {}
                }
            }
            if granted > 0 {
                cap = cap.min(granted);
            }
        } else {
            granted = 0;
        }

        let Some(target) = buf.get_mut(..cap) else {
            break;
        };
        let n = reader.read(target).await?;
        if n == 0 {
            break;
        }
        granted = granted.saturating_sub(n);
        if let Some(slice) = buf.get(..n) {
            writer.write_all(slice).await?;
        }
        total = total.saturating_add(n as u64);
    }
    writer.flush().await?;
    Ok(total)
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use bloodlust_link::protocol::{Network, Proxy, ProxyMode};

    use super::*;

    async fn start_recording_server(
        body: &'static str,
        status_line: &'static str,
        extra_header: Option<String>,
    ) -> std::io::Result<(SocketAddr, Arc<Mutex<Vec<String>>>, JoinHandle<()>)> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen_bg = Arc::clone(&seen);
        let task = tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let seen_bg = Arc::clone(&seen_bg);
                let extra_header = extra_header.clone();
                tokio::spawn(async move {
                    let Ok((head, _)) = read_head(&mut sock).await else {
                        return;
                    };
                    let text = String::from_utf8_lossy(&head).into_owned();
                    if let Ok(mut guard) = seen_bg.lock() {
                        guard.push(text);
                    }
                    let mut resp = format!(
                        "{status_line}\r\nContent-Length: {}\r\nConnection: close\r\n",
                        body.len()
                    );
                    if let Some(h) = extra_header {
                        resp.push_str(&h);
                        resp.push_str("\r\n");
                    }
                    resp.push_str("\r\n");
                    resp.push_str(body);
                    let _ = sock.write_all(resp.as_bytes()).await;
                    let _ = sock.shutdown().await;
                });
            }
        });
        Ok((addr, seen, task))
    }

    async fn proxy_get(proxy_url: &str, target_url: &str) -> std::io::Result<String> {
        let parsed = Address::parse(proxy_url).map_err(|e| std::io::Error::other(e.detail))?;
        let mut stream = TcpStream::connect((parsed.host(), parsed.port())).await?;
        let auth = parsed.login().map_or_default(|login| basic(&login));
        let req = format!(
            "GET {target_url} HTTP/1.1\r\nHost: example\r\nProxy-Authorization: {auth}\r\nConnection: close\r\n\r\n"
        );
        stream.write_all(req.as_bytes()).await?;
        stream.flush().await?;
        let mut out = Vec::new();
        stream.read_to_end(&mut out).await?;
        Ok(String::from_utf8_lossy(&out).into_owned())
    }

    #[tokio::test]
    async fn authorization_stays_on_owning_host_across_media_and_redirect() -> std::io::Result<()> {
        let (host_b_addr, seen_b, task_b) =
            start_recording_server("MEDIA_BYTES", "HTTP/1.1 200 OK", None).await?;
        let media_url = format!("http://localhost:{}/video.mp4", host_b_addr.port());

        let (host_a_addr, seen_a, task_a) =
            start_recording_server("<html>page</html>", "HTTP/1.1 200 OK", None).await?;
        let (redir_addr, seen_redir, task_redir) = start_recording_server(
            "",
            "HTTP/1.1 302 Found",
            Some(format!("Location: {media_url}")),
        )
        .await?;

        let http = Arc::new(Http::new(Network {
            user_agent: String::new(),
            proxy: Proxy {
                mode: ProxyMode::None,
                ..Proxy::default()
            },
            patience: 10,
            trust_all: false,
        }));

        // Case 1: Page on host A references media on host B.
        let page_url = format!("http://127.0.0.1:{}/watch", host_a_addr.port());
        let request = Request {
            url: page_url.clone(),
            headers: vec![Header {
                name: "Authorization".to_owned(),
                value: "Bearer dummy-secret-token".to_owned(),
            }],
            user_agent: String::new(),
            referrer: String::new(),
            user: String::new(),
            password: String::new(),
            same_as: String::new(),
        };
        let proxy = MediaProxy::start(&Handle::current(), Arc::clone(&http), request, None)
            .map_err(|e| std::io::Error::other(e.detail))?;

        let resp_a = proxy_get(&proxy.url(), &page_url).await?;
        assert!(resp_a.contains("<html>page</html>"));
        let resp_b = proxy_get(&proxy.url(), &media_url).await?;
        assert!(resp_b.contains("MEDIA_BYTES"));

        // Case 2: Redirect from host A' to host B.
        let redir_url = format!("http://127.0.0.1:{}/go", redir_addr.port());
        let redir_req = Request {
            url: redir_url.clone(),
            headers: vec![Header {
                name: "Authorization".to_owned(),
                value: "Bearer redirect-secret-token".to_owned(),
            }],
            user_agent: String::new(),
            referrer: String::new(),
            user: String::new(),
            password: String::new(),
            same_as: String::new(),
        };
        let redir_proxy = MediaProxy::start(&Handle::current(), http, redir_req, None)
            .map_err(|e| std::io::Error::other(e.detail))?;

        let resp_redir = proxy_get(&redir_proxy.url(), &redir_url).await?;
        assert!(resp_redir.contains("302 Found"));
        let resp_after = proxy_get(&redir_proxy.url(), &media_url).await?;
        assert!(resp_after.contains("MEDIA_BYTES"));

        if let Ok(guard) = seen_a.lock() {
            assert!(
                guard
                    .iter()
                    .any(|h| h.contains("Authorization: Bearer dummy-secret-token"))
            );
        }
        if let Ok(guard) = seen_redir.lock() {
            assert!(
                guard
                    .iter()
                    .any(|h| h.contains("Authorization: Bearer redirect-secret-token"))
            );
        }
        if let Ok(guard) = seen_b.lock() {
            assert_eq!(guard.len(), 2);
            for req_head in guard.iter() {
                assert!(!req_head.to_ascii_lowercase().contains("authorization:"));
                assert!(!req_head.contains("dummy-secret-token"));
                assert!(!req_head.contains("redirect-secret-token"));
            }
        }

        task_a.abort();
        task_b.abort();
        task_redir.abort();
        Ok(())
    }
}
