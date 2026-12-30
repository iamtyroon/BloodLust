//! Carries what the core says to the window, and what the window wants to the core.
//!
//! Work for the veins and the host goes from the core's reader thread straight to them and never
//! waits for the window, which may be hidden or busy. All else goes into an inbox, and the window
//! empties it at the start of its next frame. Nothing here looks at a clock, so a resting app
//! rests.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};

use bloodlust_host::door::{Answer, Door, Knock, Quality};
use bloodlust_host::system::Folders;
use bloodlust_host::{Host, Inside};
use bloodlust_link::protocol::{
    After, Browser, Event, FoundFile, Header, Hello, HostCall, HostReply, Id, Link, Msg, Notice,
    NoticeAction, Request, Tone,
};
use bloodlust_link::{Core, Death, Output, Voice, find_core};
use rune::{LocalTime, Waker};

use crate::desk::is_file_with;
use crate::figures;
use crate::keyring::Keyring;

/// What the window hears.
#[expect(
    clippy::large_enum_variant,
    reason = "the inbox holds a handful, nearly all the large one"
)]
#[derive(Debug)]
pub(crate) enum Incoming {
    Event(Event),
    /// The core is gone. [`Bridge::restart`] brings it back.
    Died(Dead),
    /// The browser, another start of this program or the command line wants something.
    Knock(Knock),
    /// The keyring is asked by this call, and may ask the person.
    Asked(Id),
    /// The answer to that call is there.
    Answered(Id),
    /// What is in the zip that was asked for under this number, or nothing when nobody can tell.
    Inside(u64, Option<Vec<Inside>>),
    /// The files that a page leads to, in the same way.
    Found(u64, Option<Vec<FoundFile>>),
    /// Everything is done, and the person wanted the program to end then.
    Leave,
}

/// The core stopped, and what it said, for a report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Dead {
    pub(crate) message: String,
    pub(crate) detail: String,
}

/// The window's end of the line to the core.
pub(crate) enum Bridge {
    Live(Box<Live>),
    /// Without a core, for tests and pictures.
    Off(Box<Off>),
}

/// It keeps what is sent, and hears what a test says.
#[derive(Default)]
pub(crate) struct Off {
    sent: RefCell<Vec<Msg>>,
    heard: RefCell<VecDeque<Incoming>>,
}

pub(crate) struct Live {
    inbox: Arc<Inbox>,
    folders: Result<Folders, String>,
    core: RefCell<Option<Core>>,
    /// That of the core. It ends with it.
    host: RefCell<Weak<Host>>,
    door: Option<Door>,
    /// What the door for browsers is open with now.
    browser: RefCell<Option<Browser>>,
}

struct Inbox {
    items: Mutex<VecDeque<Incoming>>,
    wake: Waker,
}

impl Bridge {
    /// Starts the core that lies beside this program. When that fails the first thing to come is
    /// [`Incoming::Died`].
    pub(crate) fn start(folders: Result<Folders, String>, wake: Waker) -> Self {
        let inbox = Arc::new(Inbox {
            items: Mutex::default(),
            wake,
        });
        let door = folders.as_ref().ok();
        let door = door.and_then(|folders| open_door(&folders.data, &inbox));
        let live = Live {
            inbox,
            folders,
            core: RefCell::new(None),
            host: RefCell::default(),
            door,
            browser: RefCell::new(None),
        };
        live.start();
        Self::Live(Box::new(live))
    }

    pub(crate) fn off() -> Self {
        Self::Off(Box::default())
    }

    /// What was sent without a core.
    #[cfg(test)]
    pub(crate) fn sent(&self) -> Vec<Msg> {
        match self {
            Self::Live(_) => Vec::new(),
            Self::Off(off) => off.sent.borrow().clone(),
        }
    }

    /// Says something in place of the core and the host.
    #[cfg(test)]
    pub(crate) fn say(&self, incoming: Incoming) {
        if let Self::Off(off) = self {
            off.heard.borrow_mut().push_back(incoming);
        }
    }

    /// Returns at once. A message to a core that is gone is lost.
    pub(crate) fn send(&self, message: Msg) {
        match self {
            Self::Live(live) => {
                if let Some(core) = &*live.core.borrow() {
                    core.send(message);
                }
            }
            Self::Off(off) => off.sent.borrow_mut().push(message),
        }
    }

    /// The next thing that came in. Call it until it gives `None` whenever the window wakes.
    pub(crate) fn poll(&self) -> Option<Incoming> {
        match self {
            Self::Live(live) => lock(&live.inbox.items).pop_front(),
            Self::Off(off) => off.heard.borrow_mut().pop_front(),
        }
    }

    /// Finds out what there is of a video, while the browser waits. Nothing is an answer, too.
    pub(crate) fn qualities(&self, link: Link, answer: Answer<Vec<Quality>>) {
        let Some(host) = self.host() else {
            return;
        };
        let stream = link.stream;
        let request = request_of(link);
        if stream || is_playlist(&request.url) {
            // The list that the browser has played says it all, and faster than anybody else.
            let limit = MOST_OF_A_LIST;
            host.call(HostCall::Text { request, limit }, move |reply| {
                answer.send(match reply {
                    HostReply::Text { body, .. } => lines_of(&body),
                    _ => Vec::new(),
                });
            });
            return;
        }
        host.call(HostCall::ProbeMedia { request }, move |reply| {
            let formats = match reply {
                HostReply::Media(info) => info.formats,
                _ => Vec::new(),
            };
            let all = formats.into_iter().map(|own| Quality {
                label: own.label,
                size: own.size,
            });
            answer.send(all.collect());
        });
    }

    fn host(&self) -> Option<Arc<Host>> {
        match self {
            Self::Live(live) => live.host.borrow().upgrade(),
            Self::Off(_) => None,
        }
    }

    /// Starts the core again after [`Incoming::Died`].
    pub(crate) fn restart(&self) {
        if let Self::Live(live) = self {
            live.start();
        }
    }

    /// Opens, moves or closes the door for browsers, as the settings have it. The error is for the
    /// person: most often the port is taken.
    pub(crate) fn let_browsers_in(&self, settings: &Browser) -> Result<(), String> {
        let Self::Live(live) = self else {
            return Ok(());
        };
        let Some(door) = &live.door else {
            return Ok(());
        };
        let browser = &live.browser;
        let new = |old: &Browser| {
            (old.on, old.port, &old.key) != (settings.on, settings.port, &settings.key)
        };
        if browser.borrow().as_ref().is_none_or(new) {
            browser.replace(Some(settings.clone()));
            let way = settings.on.then_some((settings.port, &*settings.key));
            return door.browser(way).map_err(|error| error.to_string());
        }
        Ok(())
    }
}

impl Live {
    fn start(&self) {
        // The old one closes its files first. Two would write over each other.
        drop(self.core.take());
        // What the old one said is over. Who knocks wants the new one as well.
        lock(&self.inbox.items).retain(|item| matches!(item, Incoming::Knock(_)));
        match self.start_core() {
            Ok(core) => {
                self.core.replace(Some(core));
            }
            Err(message) => self.inbox.put(Incoming::Died(Dead {
                message,
                detail: String::new(),
            })),
        }
    }

    /// Each core has a host of its own, so that nothing of an old one reaches the next, which
    /// counts its requests from the start again. The host ends with the reader thread, after the
    /// core has had its files closed.
    fn start_core(&self) -> Result<Core, String> {
        let folders = self.folders.as_ref().map_err(String::clone)?;
        let exe = std::env::current_exe().map_err(|error| format!("{error}."))?;
        let path: PathBuf =
            find_core(&exe).ok_or("A part of BloodLust is missing. Install BloodLust again.")?;
        // The veins report to the core, and the core gives work to the veins. One of them has to be
        // there first, and nothing is reported before there was work.
        let voice: Arc<OnceLock<Voice>> = Arc::default();
        let reports = Arc::clone(&voice);
        let host = Arc::new(
            Host::start(&folders.data, move |report| {
                if let Some(voice) = reports.get() {
                    voice.send(Msg::Vein(report));
                }
            })
            .map_err(|error| format!("The network could not be set up: {error}."))?,
        );
        self.host.replace(Arc::downgrade(&host));
        let inbox = Arc::clone(&self.inbox);
        let answers = Arc::clone(&voice);
        let core = Core::start(&path, hello(folders), move |output| match output {
            Output::Event(Event::Vein(order)) => host.order(order),
            Output::Event(Event::Host { id, call }) => {
                // It may be faster than the line below that fills it.
                let voice = answers.wait().clone();
                let answer = move |reply| voice.send(Msg::Host { id, reply });
                if let HostCall::Leave { after: After::Quit } = call {
                    answer(HostReply::Done);
                    inbox.put(Incoming::Leave);
                } else if let HostCall::LookInside { number, request } = call {
                    let inbox = Arc::clone(&inbox);
                    host.look_inside(request, move |files| {
                        inbox.put(Incoming::Inside(number, files));
                    });
                    answer(HostReply::Done);
                } else if let HostCall::FindFiles {
                    number,
                    request,
                    deep,
                    endings,
                } = call
                {
                    let inbox = Arc::clone(&inbox);
                    let is_file = move |link: &str| is_file_with(link, &endings);
                    host.find_files(request, deep, is_file, move |files| {
                        inbox.put(Incoming::Found(number, files));
                    });
                    answer(HostReply::Done);
                } else if Keyring::is_for(&call) {
                    host.call(call, watched(&inbox, id, answer));
                } else {
                    host.call(call, answer);
                }
            }
            Output::Event(event) => inbox.put(Incoming::Event(event)),
            Output::Died(Death { status, log }) => inbox.put(Incoming::Died(Dead {
                message: "The part of BloodLust that downloads has stopped.".to_owned(),
                detail: format!("{status}\n{}", log.join("\n")),
            })),
        })
        .map_err(|error| format!("A part of BloodLust could not be started: {error}."))?;
        let _ = voice.set(core.voice());
        Ok(core)
    }
}

/// What the browser would have sent for this link.
/// The core reads the same list again, and with more care, before anything is loaded.
const MOST_OF_A_LIST: u64 = 1024 * 1024;

fn is_playlist(url: &str) -> bool {
    let path = url.split(['?', '#']).next().unwrap_or_default();
    path.to_ascii_lowercase().ends_with(".m3u8")
}

/// The qualities in the list of a stream, the best first. None when it has only one.
fn lines_of(list: &str) -> Vec<Quality> {
    let mut all: Vec<u32> = list
        .lines()
        .filter_map(|line| line.trim().strip_prefix("#EXT-X-STREAM-INF:"))
        .filter_map(|line| line.split_once("RESOLUTION="))
        .filter_map(|(_, size)| {
            let (_, height) = size.split(',').next()?.split_once('x')?;
            height.trim().parse().ok()
        })
        .collect();
    all.sort_unstable_by(|one, other| other.cmp(one));
    all.dedup();
    let named = |height| Quality {
        label: format!("{height}p"),
        size: None,
    };
    all.into_iter().map(named).collect()
}

/// Without a door nobody can reach us, and a person who sends a link would wonder why.
fn open_door(data: &Path, inbox: &Arc<Inbox>) -> Option<Door> {
    let hears = Arc::clone(inbox);
    let door = Door::open(data, move |knock| hears.put(Incoming::Knock(knock)));
    let closed = |error| {
        let notice = Notice {
            tone: Tone::Bad,
            message: "Browsers and the command line cannot reach this window.".to_owned(),
            hint: format!("The system says: {error}."),
            action: NoticeAction::None,
        };
        inbox.put(Incoming::Event(Event::Notice(notice)));
    };
    door.map_err(closed).ok()
}

/// The window hears that the keyring is asked now, and that it has answered.
fn watched(
    inbox: &Arc<Inbox>,
    id: Id,
    answer: impl FnOnce(HostReply) + Send + 'static,
) -> impl FnOnce(HostReply) + Send + 'static {
    inbox.put(Incoming::Asked(id));
    let inbox = Arc::clone(inbox);
    move |reply| {
        answer(reply);
        inbox.put(Incoming::Answered(id));
    }
}

fn hello(folders: &Folders) -> Hello {
    Hello {
        app_version: env!("CARGO_PKG_VERSION").to_owned(),
        data_dir: folders.data.to_string_lossy().into_owned(),
        download_dir: folders.downloads.to_string_lossy().into_owned(),
        os: std::env::consts::OS.to_owned(),
        utc_offset: LocalTime::at(figures::now()).offset / 60,
    }
}

impl Inbox {
    /// What says everything that an older one said takes its place, so a window that sleeps for an
    /// hour wakes to a handful of things.
    fn put(&self, new: Incoming) {
        let mut items = lock(&self.items);
        if let Incoming::Event(new) = &new {
            items.retain(|old| match old {
                Incoming::Event(old) => !replaces(new, old),
                _ => true,
            });
        }
        items.push_back(new);
        drop(items);
        (self.wake)();
    }
}

fn replaces(new: &Event, old: &Event) -> bool {
    matches!(
        (new, old),
        (Event::Pulse(_), Event::Pulse(_))
            | (Event::Detail(_), Event::Detail(_))
            | (Event::Draft(_), Event::Draft(_))
            | (Event::Queues(_), Event::Queues(_))
            | (Event::Categories(_), Event::Categories(_))
            | (Event::Sites(_), Event::Sites(_))
            | (Event::Settings(_), Event::Settings(_))
            | (Event::Countdown(_), Event::Countdown(_))
            | (Event::Update(_), Event::Update(_))
    )
}

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the browser would send along for this link.
fn request_of(link: Link) -> Request {
    let is_agent = |own: &Header| own.name.eq_ignore_ascii_case("user-agent");
    let (agent, headers): (Vec<Header>, Vec<Header>) = link.headers.into_iter().partition(is_agent);
    Request {
        url: link.url,
        headers,
        user_agent: agent.into_iter().next().unwrap_or_default().value,
        referrer: link.page,
        ..Request::default()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use bloodlust_link::protocol::Pulse;

    use super::*;

    fn inbox() -> (Inbox, Arc<AtomicUsize>) {
        let woken = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&woken);
        let wake: Waker = Arc::new(move || {
            count.fetch_add(1, Ordering::Relaxed);
        });
        let items = Mutex::default();
        (Inbox { items, wake }, woken)
    }

    #[test]
    fn the_qualities_of_a_stream_are_read_from_its_list() {
        let list = "#EXTM3U\r\n\
            #EXT-X-STREAM-INF:BANDWIDTH=1,RESOLUTION=1280x720,CODECS=\"avc1,mp4a\"\r\na.m3u8\r\n\
            #EXT-X-STREAM-INF:BANDWIDTH=3,RESOLUTION=1920x1080\r\nb.m3u8\r\n\
            #EXT-X-STREAM-INF:BANDWIDTH=2,RESOLUTION=1280x720\r\nc.m3u8\r\n\
            #EXT-X-STREAM-INF:BANDWIDTH=1\r\nd.m3u8\r\n";
        let labels = |list: &str| -> Vec<String> {
            lines_of(list).into_iter().map(|own| own.label).collect()
        };
        assert_eq!(labels(list), ["1080p", "720p"]);
        assert_eq!(labels("#EXTM3U\n#EXTINF:4,\na.ts\n"), [""; 0]);
        assert!(is_playlist("https://a.org/Master.M3U8?key=1"));
        assert!(!is_playlist("https://a.org/film.mp4?from=a.m3u8"));
    }

    #[test]
    fn a_door_that_does_not_open_is_told_once() {
        let inbox = Arc::new(inbox().0);
        let nowhere = std::env::temp_dir().join("bloodlust-that-is-not-there");
        assert!(open_door(&nowhere, &inbox).is_none());
        let told: Vec<Incoming> = lock(&inbox.items).drain(..).collect();
        assert!(matches!(
            &*told,
            [Incoming::Event(Event::Notice(notice))] if notice.tone == Tone::Bad
        ));
    }

    #[test]
    fn the_window_hears_of_a_question_before_there_is_an_answer() {
        let (inbox, _) = inbox();
        let inbox = Arc::new(inbox);
        let core = Arc::new(Mutex::new(None));
        let told = Arc::clone(&core);
        let answer = watched(&inbox, 7, move |reply| *lock(&told) = Some(reply));
        assert!(matches!(
            lock(&inbox.items).pop_front(),
            Some(Incoming::Asked(7))
        ));
        assert!(lock(&inbox.items).is_empty());
        answer(HostReply::Done);
        assert_eq!(*lock(&core), Some(HostReply::Done));
        assert!(matches!(
            lock(&inbox.items).pop_front(),
            Some(Incoming::Answered(7))
        ));
    }

    /// Five pulses a second for a night are one when the window is opened in the morning, and what
    /// is said only once stays, all of it in its order.
    #[test]
    fn a_window_that_sleeps_wakes_to_a_handful() {
        let (inbox, woken) = inbox();
        let notice = |message: &str| {
            Event::Notice(Notice {
                message: message.to_owned(),
                ..Notice::default()
            })
        };
        let changed = |gone| Event::Downloads {
            changed: Vec::new(),
            gone: vec![gone],
        };
        inbox.put(Incoming::Event(notice("one")));
        inbox.put(Incoming::Event(changed(1)));
        for speed in 0..1000 {
            let pulse = Pulse {
                speed,
                ..Pulse::default()
            };
            inbox.put(Incoming::Event(Event::Pulse(pulse)));
        }
        inbox.put(Incoming::Event(changed(2)));
        inbox.put(Incoming::Event(notice("two")));
        assert_eq!(woken.load(Ordering::Relaxed), 1004);
        let left: Vec<Event> = lock(&inbox.items)
            .drain(..)
            .filter_map(|item| match item {
                Incoming::Event(event) => Some(event),
                _ => None,
            })
            .collect();
        let last = Event::Pulse(Pulse {
            speed: 999,
            ..Pulse::default()
        });
        assert_eq!(
            left,
            [notice("one"), changed(1), last, changed(2), notice("two")]
        );
    }
}
