//! The real core with the real veins, against real servers: links go in, and files come out.
//!
//! The core is built by `cargo xtask test`, or alone by `cargo xtask core`.

use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::sleep;
use std::time::{Duration, Instant};

use bloodlust_host::Host;
use bloodlust_link::protocol::{
    Download, Event, Hello, HostCall, HostReply, Link, Msg, Offer, ProxyMode, Status, Trouble,
};
use bloodlust_link::{Core, Output, State, Voice, core_name};
use socket2::{Domain, Socket, Type};

use crate::content;
use crate::server::{Server, Then};

const LONGEST: Duration = Duration::from_secs(60);
const SIZE: u64 = 9_000_001;

/// Folders of its own, and what the core says about them.
struct Whole {
    folder: PathBuf,
    core: Option<Core>,
    events: Receiver<Event>,
    state: State,
}

/// The core that belongs to this build: in the folder that all of it goes to.
fn find_core() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    let mut folders = exe.ancestors().map(|folder| folder.join(core_name()));
    folders
        .find(|core| core.is_file())
        .expect("the core is not built yet: cargo xtask core")
}

fn start(folder: &Path) -> (Core, Receiver<Event>) {
    let (sender, events) = channel();
    let voice: Arc<OnceLock<Voice>> = Arc::default();
    let (reports, answers) = (Arc::clone(&voice), Arc::clone(&voice));
    let host = Host::start(&std::env::temp_dir(), move |report| {
        reports.wait().send(Msg::Vein(report));
    })
    .unwrap();
    let hello = Hello {
        app_version: "1.0.0".into(),
        data_dir: folder.join("data").to_str().unwrap().into(),
        download_dir: folder.join("downloads").to_str().unwrap().into(),
        os: std::env::consts::OS.into(),
        utc_offset: 0,
    };
    let core = Core::start(&find_core(), hello, move |output| match output {
        Output::Event(Event::Vein(order)) => host.order(order),
        Output::Event(Event::Host { id, call }) => {
            let voice = answers.wait().clone();
            if let HostCall::Text { request, .. } = &call
                && !request.url.contains("//localhost:")
            {
                // It asks whether there is a newer version, and a test asks nobody outside.
                let reply = HostReply::Failed(Trouble::default());
                voice.send(Msg::Host { id, reply });
                return;
            }
            host.call(call, move |reply| voice.send(Msg::Host { id, reply }));
        }
        // Nobody listens any more when a test is over.
        Output::Event(event) => drop(sender.send(event)),
        Output::Died(death) => panic!("{death:#?}"),
    })
    .unwrap();
    assert!(voice.set(core.voice()).is_ok());
    (core, events)
}

impl Whole {
    fn new() -> Self {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let count = COUNT.fetch_add(1, Ordering::Relaxed);
        let name = format!("bloodlust-whole-{}-{count}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(folder.join("downloads")).unwrap();
        let (core, events) = start(&folder);
        let mut whole = Self {
            folder,
            core: Some(core),
            events,
            state: State::default(),
        };
        // The computer that tests run on may have a proxy, and that does not know our servers. Bad
        // days have more bad moments than people like to wait for.
        let mut settings = whole.wait(|state| state.settings.as_deref().cloned());
        settings.network.proxy.mode = ProxyMode::None;
        settings.downloads.retries = 100;
        whole.send(Msg::SetSettings(settings));
        whole
    }

    fn send(&self, message: Msg) {
        self.core.as_ref().unwrap().send(message);
    }

    /// Ends the core as the window does, and starts it over the same files.
    fn again(&mut self) {
        drop(self.core.take());
        let (core, events) = start(&self.folder);
        (self.core, self.events, self.state) = (Some(core), events, State::default());
    }

    fn offer(&self, url: String) {
        self.send(Msg::Offer(Offer {
            links: vec![Link {
                url,
                ..Link::default()
            }],
            quiet: true,
            ..Offer::default()
        }));
    }

    /// What `pick` finds in the state, as soon as it is there.
    fn wait<T>(&mut self, pick: impl Fn(&State) -> Option<T>) -> T {
        let end = Instant::now() + LONGEST;
        loop {
            if let Some(picked) = pick(&self.state) {
                return picked;
            }
            let left = end.saturating_duration_since(Instant::now());
            let Ok(event) = self.events.recv_timeout(left) else {
                panic!("it did not come: {:#?}", self.state);
            };
            self.state.apply(event);
        }
    }

    /// The only download, as soon as it is as wanted.
    fn until(&mut self, wanted: impl Fn(&Download) -> bool) -> Arc<Download> {
        self.wait(|state| {
            let download = state.downloads.values().next()?;
            wanted(download).then(|| Arc::clone(download))
        })
    }

    /// Waits until it is done, and compares the only file that is there.
    fn finishes_as(&mut self, right: &[u8]) {
        let done = self.until(|download| {
            assert_ne!(download.status, Status::Failed, "{:?}", download.fault);
            download.status == Status::Finished
        });
        assert_eq!(
            (done.done, done.size),
            (right.len() as u64, Some(right.len() as u64))
        );
        let file = PathBuf::from(&done.folder).join(&done.name);
        assert!(fs::read(&file).unwrap() == right, "wrong bytes");
        let beside = fs::read_dir(&done.folder).unwrap();
        let names: Vec<_> = beside.map(|entry| entry.unwrap().file_name()).collect();
        assert_eq!(names, [done.name.as_str()], "something was left beside it");
    }
}

impl Drop for Whole {
    fn drop(&mut self) {
        drop(self.core.take());
        let _ = fs::remove_dir_all(&self.folder);
    }
}

/// So slow that a test can do something in between, however many connections there are. And how
/// many bytes it has sent.
fn slow() -> (Server, Arc<AtomicU64>) {
    let sent = Arc::new(AtomicU64::new(0));
    let (counted, turns) = (Arc::clone(&sent), Mutex::new(()));
    let server = Server::start(move |asked, out| {
        let range = out.file_head(asked, SIZE, "ETag: \"one\"")?;
        let mut at = range.start;
        while at < range.end {
            let until = range.end.min(at + 50_000);
            let turn = turns.lock().unwrap();
            sleep(Duration::from_millis(10));
            drop(turn);
            out.bytes(1, at..until)?;
            counted.fetch_add(until - at, Ordering::Relaxed);
            at = until;
        }
        Ok(Then::Keep)
    });
    (server, sent)
}

#[test]
fn a_link_becomes_a_file_over_many_connections() {
    let (server, _) = slow();
    let mut whole = Whole::new();
    whole.offer(server.url("/crypt.iso"));
    whole.finishes_as(&content(1, 0, SIZE));
    assert!(server.connections() > 1);
}

/// The server sends nothing of the file before all of them are there.
#[test]
fn as_many_connections_as_wanted_work_at_the_same_time() {
    const MOST: u32 = 32;
    const LARGE: u64 = MOST as u64 * 2 * 1024 * 1024;
    let there = (Mutex::new(0), Condvar::new());
    let server = Server::start(move |asked, out| {
        let range = out.file_head(asked, LARGE, "ETag: \"one\"")?;
        // The first question is for two bytes.
        if range.end - range.start > 2 {
            let (count, changed) = &there;
            let mut count = count.lock().unwrap();
            *count += 1;
            changed.notify_all();
            let few = |count: &mut u32| *count < MOST;
            let waited = changed.wait_timeout_while(count, LONGEST, few).unwrap();
            if waited.1.timed_out() {
                return Ok(Then::Close);
            }
        }
        out.bytes(1, range)?;
        Ok(Then::Keep)
    });
    let mut whole = Whole::new();
    let mut settings = whole.wait(|state| state.settings.as_deref().cloned());
    settings.network.proxy.mode = ProxyMode::None;
    settings.downloads.connections = MOST;
    whole.send(Msg::SetSettings(settings));
    whole.offer(server.url("/crypt.iso"));
    whole.finishes_as(&content(1, 0, LARGE));
}

#[test]
fn a_server_without_parts_gives_one_as_well() {
    let server = Server::start(|_, out| {
        out.head("200 OK", "Connection: close")?;
        out.bytes(1, 0..SIZE)?;
        Ok(Then::Close)
    });
    let mut whole = Whole::new();
    whole.offer(server.url("/crypt.iso"));
    whole.finishes_as(&content(1, 0, SIZE));
}

/// Cuts, resets and refusals cost time and never a byte.
#[test]
fn a_bad_day_ends_with_the_right_file() {
    let server = Server::start(|asked, out| {
        let mood = if asked.count < 24 { asked.count % 4 } else { 3 };
        match mood {
            0 => out.head("503 Busy", "Content-Length: 0\nRetry-After: 0")?,
            1 => return Ok(Then::Reset),
            2 => {
                let range = out.file_head(asked, SIZE, "ETag: \"one\"")?;
                let half = u64::midpoint(range.start, range.end);
                out.bytes(1, range.start..half)?;
                return Ok(Then::Close);
            }
            _ => return out.file(asked, 1, SIZE),
        }
        Ok(Then::Keep)
    });
    let mut whole = Whole::new();
    whole.offer(server.url("/crypt.iso"));
    whole.finishes_as(&content(1, 0, SIZE));
}

/// It is down for a moment more often than for good.
#[test]
fn a_server_that_does_not_answer_is_asked_again() {
    // Bound and never listened to, so that nobody else can take the port meanwhile.
    let closed = Socket::new(Domain::IPV4, Type::STREAM, None).unwrap();
    let any = SocketAddr::from(([127, 0, 0, 1], 0));
    closed.bind(&any.into()).unwrap();
    let port = closed.local_addr().unwrap().as_socket().unwrap().port();
    let mut whole = Whole::new();
    whole.offer(format!("http://127.0.0.1:{port}/crypt.iso"));
    let waits = whole.until(|download| download.fault.is_some());
    assert_eq!(waits.status, Status::Retrying);
    assert!(waits.retry_at > waits.added);
}

/// What was there before the core left is not asked for again.
#[test]
fn it_goes_on_where_it_was_after_a_new_start() {
    let (server, sent) = slow();
    let mut whole = Whole::new();
    whole.offer(server.url("/crypt.iso"));
    let id = whole.until(|download| download.done > SIZE / 3).id;
    whole.send(Msg::Pause { ids: vec![id] });
    whole.until(|download| download.status == Status::Paused);
    whole.again();
    let kept = whole.until(|_| true);
    assert_eq!(kept.status, Status::Paused);
    assert!(kept.done > SIZE / 3, "{kept:?}");
    whole.send(Msg::Resume { ids: vec![id] });
    whole.finishes_as(&content(1, 0, SIZE));
    // What was on its way when it paused is lost, and that is little.
    let sent = sent.load(Ordering::Relaxed);
    assert!(sent < SIZE + SIZE / 4, "{sent} of {SIZE}");
}

/// The window may be closed in the middle, without a pause.
#[test]
fn it_goes_on_after_the_core_left_in_the_middle() {
    let (server, _) = slow();
    let mut whole = Whole::new();
    whole.offer(server.url("/crypt.iso"));
    whole.until(|download| download.done > SIZE / 3);
    whole.again();
    let kept = whole.until(|_| true);
    assert!(kept.done > SIZE / 4, "{kept:?}");
    whole.send(Msg::ResumeAll);
    whole.finishes_as(&content(1, 0, SIZE));
}

#[test]
fn a_stream_becomes_one_file() {
    let piece = |number: u64| content(number, 0, 100_000 + number);
    let names = (0..12).map(|number| format!("#EXTINF:4,\n{number}\n"));
    let list = format!(
        "#EXTM3U\n#EXT-X-TARGETDURATION:4\n{}#EXT-X-ENDLIST\n",
        names.collect::<String>()
    );
    let server = Server::start(move |asked, out| {
        let number = asked.path.rsplit('/').next().unwrap().parse();
        let (kind, body) = number.map_or_else(
            |_| ("application/vnd.apple.mpegurl", list.clone().into_bytes()),
            |number| ("video/mp2t", piece(number)),
        );
        let length = body.len();
        out.head(
            "200 OK",
            &format!("Content-Length: {length}\nContent-Type: {kind}"),
        )?;
        out.raw(body)?;
        Ok(Then::Keep)
    });
    let mut whole = Whole::new();
    whole.offer(server.url("/live/night.m3u8"));
    let all: Vec<u8> = (0..12).flat_map(piece).collect();
    whole.finishes_as(&all);
}
