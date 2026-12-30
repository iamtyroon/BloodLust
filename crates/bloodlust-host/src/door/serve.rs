//! The other side of the door: takes calls, and lets in who knows the key.

use std::hint::black_box;
use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bloodlust_link::protocol::{Download, Id, Link, Offer, Status, Via};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Semaphore, oneshot};
use tokio::time::{Instant, sleep, timeout};

use super::{Answer, Hear, Knock, Quality};
use crate::lock;
use crate::media::Tools;

/// Who has not said everything in this time is sent away.
const PATIENCE: Duration = Duration::from_secs(10);
/// A site may take its time to say which qualities a video has.
const LONGEST_ANSWER: Duration = Duration::from_secs(60);
/// Calls at the same time. More have to wait.
const MOST: usize = 32;
const LONGEST_HEAD: usize = 16 * 1024;
/// All that a browser sends at once fits in: 2,000 links, each with as many cookies as servers take.
const LONGEST_BODY: usize = 32 * 1024 * 1024;
/// A browser may make so many calls at once, and so many each second after that.
const BURST: f64 = 60.0;
const EACH_SECOND: f64 = 20.0;

pub(super) struct Way {
    /// What `Host` has to say. Anything else is a name that somebody has pointed at this computer.
    hosts: [String; 2],
    /// `Bearer <key>`
    login: String,
    browser: bool,
    hear: Arc<Hear>,
    left: Mutex<(f64, Instant)>,
}

/// What `POST /offer` brings.
#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Offered {
    pub(super) offer: Offer,
    /// The name of a queue.
    pub(super) queue: Option<String>,
}

/// What `POST /pause` and `POST /resume` bring.
#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Which {
    /// All of them when there are none.
    pub(super) ids: Vec<Id>,
}

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Hello {
    pub(super) name: String,
    version: String,
    /// Whether a page with a video may be offered, and not only files.
    #[serde(default)]
    pages: bool,
}

#[derive(Debug, Default)]
struct Call {
    method: String,
    path: String,
    host: String,
    origin: Option<String>,
    login: String,
    length: usize,
    body: Vec<u8>,
}

type Reply = Result<Option<Vec<u8>>, Refusal>;

/// Status and reason.
#[derive(Clone, Copy, Debug)]
struct Refusal(u16, &'static str);

const BAD: Refusal = Refusal(400, "Bad Request");
const NO_KEY: Refusal = Refusal(401, "Unauthorized");
const FOREIGN: Refusal = Refusal(403, "Forbidden");
const NOT_FOUND: Refusal = Refusal(404, "Not Found");
const LARGE: Refusal = Refusal(413, "Content Too Large");
const TOO_MANY: Refusal = Refusal(429, "Too Many Requests");
const NOBODY: Refusal = Refusal(503, "Service Unavailable");

pub(super) async fn serve(listener: TcpListener, way: Arc<Way>) {
    let places = Arc::new(Semaphore::new(MOST));
    loop {
        let Ok(place) = Arc::clone(&places).acquire_owned().await else {
            return;
        };
        match listener.accept().await {
            Ok((stream, _)) => {
                let way = Arc::clone(&way);
                tokio::spawn(async move {
                    // Slow or gone: either way there is nobody to tell.
                    let _ = way.attend(stream).await;
                    drop(place);
                });
            }
            // The system is out of something. It may have more in a moment.
            Err(_) => sleep(Duration::from_millis(200)).await,
        }
    }
}

impl Way {
    pub(super) fn new(port: u16, key: &str, browser: bool, hear: Arc<Hear>) -> Self {
        Self {
            hosts: [format!("127.0.0.1:{port}"), format!("localhost:{port}")],
            login: format!("Bearer {key}"),
            browser,
            hear,
            left: Mutex::new((BURST, Instant::now())),
        }
    }

    async fn attend(&self, mut stream: TcpStream) -> io::Result<()> {
        let (heard, origin) = timeout(PATIENCE, self.hear_out(&mut stream)).await??;
        let reply = match heard {
            Ok(call) if call.method == "OPTIONS" => Ok(None),
            Ok(call) => timeout(LONGEST_ANSWER, self.answer(call))
                .await
                .unwrap_or(Err(NOBODY)),
            Err(refusal) => Err(refusal),
        };
        let answered = async {
            stream.write_all(&spell(&reply, origin.as_deref())).await?;
            stream.shutdown().await?;
            // What was not read would make the system throw the answer away.
            let mut rest = stream.take(LONGEST_BODY as u64);
            tokio::io::copy(&mut rest, &mut tokio::io::sink()).await
        };
        timeout(PATIENCE, answered).await??;
        Ok(())
    }

    /// Reads a call to its end, or refuses it before that. With it comes the extension that has to
    /// be told that it may read the answer.
    async fn hear_out(
        &self,
        stream: &mut TcpStream,
    ) -> io::Result<(Result<Call, Refusal>, Option<String>)> {
        let mut call = match read_head(stream, &mut Vec::new()).await? {
            Ok(call) => call,
            Err(refusal) => return Ok((Err(refusal), None)),
        };
        let origin = call.origin.take_if(|origin| self.may_ask(origin));
        if let Err(refusal) = self.check(&call) {
            return Ok((Err(refusal), origin));
        }
        if call.method != "OPTIONS" {
            read_body(stream, &mut call).await?;
        }
        Ok((Ok(call), origin))
    }

    /// Only an extension of a browser may say where it comes from.
    fn may_ask(&self, origin: &str) -> bool {
        self.browser
            && (origin.starts_with("chrome-extension://") || origin.starts_with("moz-extension://"))
    }

    /// Everything that can be said before the body is read. An origin that is still there is
    /// foreign.
    fn check(&self, call: &Call) -> Result<(), Refusal> {
        if !self.hosts.contains(&call.host) || call.origin.is_some() {
            return Err(FOREIGN);
        }
        if call.length > LONGEST_BODY {
            return Err(LARGE);
        }
        // A browser asks this without the key, and gives nothing away with it. Nothing comes with it
        // either: whoever has no key may not fill the memory.
        let open = call.method == "OPTIONS" || (call.method == "GET" && call.path == "/");
        if open {
            return if call.length == 0 { Ok(()) } else { Err(LARGE) };
        }
        if !same(call.login.as_bytes(), self.login.as_bytes()) {
            return Err(NO_KEY);
        }
        if self.browser && !self.has_calls_left() {
            return Err(TOO_MANY);
        }
        Ok(())
    }

    fn has_calls_left(&self) -> bool {
        let mut left = lock(&self.left);
        let now = Instant::now();
        let more = now.duration_since(left.1).as_secs_f64() * EACH_SECOND;
        *left = ((left.0 + more).min(BURST), now);
        let some = left.0 >= 1.0;
        if some {
            left.0 -= 1.0;
        }
        some
    }

    async fn answer(&self, call: Call) -> Reply {
        let knock = match (call.method.as_str(), call.path.as_str()) {
            ("GET", "/") => {
                return json(&Hello {
                    name: "BloodLust".into(),
                    version: env!("CARGO_PKG_VERSION").into(),
                    pages: Tools::can_load_pages(),
                });
            }
            ("GET", "/downloads") => return self.downloads().await,
            ("GET", "/queues") if !self.browser => return json(&self.ask(Knock::Queues).await?),
            ("POST", "/qualities") if self.browser => {
                let link: Link = parse(&call.body)?;
                let list: Vec<Quality> = self
                    .ask(|answer| Knock::Qualities { link, answer })
                    .await?;
                return json(&list);
            }
            ("POST", "/offer") => {
                let Offered { mut offer, queue } = parse(&call.body)?;
                offer.via = if self.browser {
                    Via::Browser
                } else {
                    Via::Command
                };
                Knock::Offer {
                    offer,
                    queue,
                    browser: self.browser,
                }
            }
            ("POST", "/pause") => Knock::Pause(parse::<Which>(&call.body)?.ids),
            ("POST", "/resume") => Knock::Resume(parse::<Which>(&call.body)?.ids),
            ("POST", "/show") => Knock::Show,
            _ => return Err(NOT_FOUND),
        };
        (self.hear)(knock);
        Ok(None)
    }

    /// Hands the question on, and waits until somebody answers it.
    async fn ask<T>(&self, question: impl FnOnce(Answer<T>) -> Knock) -> Result<T, Refusal> {
        let (answer, answered) = oneshot::channel();
        (self.hear)(question(Answer(answer)));
        answered.await.map_err(|_| NOBODY)
    }

    async fn downloads(&self) -> Reply {
        let mut downloads: Vec<Download> = self.ask(Knock::Downloads).await?;
        if self.browser {
            // Its popup asks each second, and shows only what is not over.
            downloads.retain(|download| download.status != Status::Finished);
        }
        for download in &mut downloads {
            // Cookies and logins are nobody's business out there.
            download.headers.clear();
            download.user.clear();
        }
        json(&downloads)
    }
}

/// Compares without telling by the time it takes how much of it was right.
fn same(one: &[u8], other: &[u8]) -> bool {
    let differ = one
        .iter()
        .zip(other)
        .fold(0, |differ, (a, b)| black_box(differ | (a ^ b)));
    one.len() == other.len() && differ == 0
}

fn parse<'a, T: Deserialize<'a>>(body: &'a [u8]) -> Result<T, Refusal> {
    serde_json::from_slice(body).map_err(|_| BAD)
}

fn json(value: &impl Serialize) -> Reply {
    serde_json::to_vec(value).map(Some).map_err(|_| NOBODY)
}

/// Fails when the other side is gone, and refuses what is no call.
async fn read_head(
    stream: &mut TcpStream,
    bytes: &mut Vec<u8>,
) -> io::Result<Result<Call, Refusal>> {
    loop {
        if stream.read_buf(bytes).await? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let mut fields = [httparse::EMPTY_HEADER; 64];
        let mut request = httparse::Request::new(&mut fields);
        match request.parse(bytes) {
            Ok(httparse::Status::Complete(length)) => {
                let mut call = Call::read(&request);
                if let Ok(call) = &mut call {
                    call.body = bytes.split_off(length);
                }
                return Ok(call);
            }
            Ok(httparse::Status::Partial) if bytes.len() < LONGEST_HEAD => {}
            _ => return Ok(Err(BAD)),
        }
    }
}

async fn read_body(stream: &mut TcpStream, call: &mut Call) -> io::Result<()> {
    let missing = call.length.saturating_sub(call.body.len()) as u64;
    stream.take(missing).read_to_end(&mut call.body).await?;
    if call.body.len() < call.length {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    call.body.truncate(call.length);
    Ok(())
}

impl Call {
    fn read(request: &httparse::Request<'_, '_>) -> Result<Self, Refusal> {
        let mut call = Self {
            method: request.method.unwrap_or_default().to_owned(),
            path: request.path.unwrap_or_default().to_owned(),
            ..Self::default()
        };
        for field in request.headers.iter() {
            let value = str::from_utf8(field.value).map_err(|_| BAD)?.to_owned();
            match field.name.to_ascii_lowercase().as_str() {
                "host" => call.host = value,
                "origin" => call.origin = Some(value),
                "authorization" => call.login = value,
                "content-length" => call.length = value.parse().map_err(|_| BAD)?,
                "transfer-encoding" => return Err(BAD),
                _ => {}
            }
        }
        Ok(call)
    }
}

/// `origin` is an extension that needs to be told that it may read this.
fn spell(reply: &Reply, origin: Option<&str>) -> Vec<u8> {
    let (status, reason, body) = match reply {
        Ok(Some(body)) => (200, "OK", body.as_slice()),
        Ok(None) => (204, "No Content", [].as_slice()),
        Err(Refusal(status, reason)) => (*status, *reason, [].as_slice()),
    };
    let kind = if status == 204 {
        String::new()
    } else {
        let length = body.len();
        format!("Content-Type: application/json\r\nContent-Length: {length}\r\n")
    };
    let sharing = origin.map_or_default(|origin| {
        format!(
            "Access-Control-Allow-Origin: {origin}\r\nVary: Origin\r\n\
             Access-Control-Allow-Headers: Authorization, Content-Type\r\n\
             Access-Control-Allow-Methods: GET, POST\r\n\
             Access-Control-Allow-Private-Network: true\r\n"
        )
    });
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nConnection: close\r\nCache-Control: no-store\r\n\
         {kind}{sharing}\r\n"
    );
    [head.as_bytes(), body].concat()
}
