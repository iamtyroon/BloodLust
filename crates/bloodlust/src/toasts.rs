//! Words about what just happened, at the foot of the window. They go by themselves.

use bloodlust_art::widgets::{self, Button, below};
use bloodlust_art::{Breadth, Look, space};
use bloodlust_link::protocol::{Id, Msg, Notice, NoticeAction, Tone, Update, UpdateState};
use rune::{El, Transition, Tx};

use crate::app::{Page, State};
use crate::pages::sanctum::Part;
use crate::words;

/// Seconds that one stays, and that one stays which can be answered.
const STAYS: f64 = 5.0;
const ANSWERED: f64 = 9.0;
const WIDE: f32 = 380.0;
/// The others wait until one of these goes.
const MOST: usize = 2;
/// More than this nobody reads. The oldest that wait go first.
const WAITING: usize = 8;

#[derive(Debug, Default)]
pub(crate) struct Toasts {
    shown: Vec<Toast>,
    count: u64,
    /// The newer version that a person knows of.
    newer: String,
}

#[derive(Debug)]
struct Toast {
    number: u64,
    notice: Notice,
    /// When it goes. `None` until a frame has seen it.
    until: Option<f64>,
}

impl Toasts {
    pub(crate) fn add(&mut self, notice: Notice) {
        // The same word twice is one word that stays longer.
        self.shown.retain(|toast| toast.notice != notice);
        // The core takes back only what was removed last.
        if notice.action == NoticeAction::UndoRemove {
            let old = |toast: &Toast| toast.notice.action == NoticeAction::UndoRemove;
            self.shown.retain(|toast| !old(toast));
        }
        if self.shown.len() == MOST + WAITING {
            self.shown.remove(MOST);
        }
        self.count += 1;
        self.shown.push(Toast {
            number: self.count,
            notice,
            until: None,
        });
    }

    /// Nobody can read them now. Their time begins when somebody can.
    pub(crate) fn wait(&mut self) {
        for toast in &mut self.shown {
            toast.until = None;
        }
    }

    /// Lets those go whose time is over. Whether one did, and when to look again.
    pub(crate) fn pass(&mut self, now: f64) -> (bool, Option<f64>) {
        for toast in self.shown.iter_mut().take(MOST) {
            let stays = match toast.notice.action {
                NoticeAction::None => STAYS,
                NoticeAction::UndoRemove | NoticeAction::Show { .. } => ANSWERED,
            };
            toast.until.get_or_insert(now + stays);
        }
        let before = self.shown.len();
        self.shown
            .retain(|toast| toast.until.is_none_or(|until| until > now));
        if self.shown.len() < before {
            // One that waited begins its time now.
            return (true, self.pass(now).1);
        }
        let next = self
            .shown
            .iter()
            .filter_map(|toast| toast.until)
            .reduce(f64::min);
        (false, next)
    }

    fn dismiss(&mut self, number: u64) {
        self.shown.retain(|toast| toast.number != number);
    }
}

impl State {
    /// Says something of the window's own.
    pub(crate) fn tell(&mut self, tone: Tone, message: &str, hint: &str) {
        self.toasts.add(Notice {
            tone,
            message: message.to_owned(),
            hint: hint.to_owned(),
            action: NoticeAction::None,
        });
    }

    /// Says once that there is a newer version, unless the page that shows it is open.
    pub(crate) fn tell_newer(&mut self, update: &Update) {
        if update.state != UpdateState::Available || self.toasts.newer == update.version {
            return;
        }
        self.toasts.newer.clone_from(&update.version);
        if self.page == Page::Sanctum && self.sanctum.part == Part::About {
            return;
        }
        let message = format!("Version {} is out.", update.version);
        let [settings, _] = words::place(Page::Sanctum, self.plain());
        let hint = format!("See {settings}, under About.");
        self.tell(Tone::Info, &message, &hint);
    }

    /// Goes to a download, wherever it is in the lists.
    pub(crate) fn show(&mut self, id: Id, tx: &mut Tx) {
        if !self.core.downloads.contains_key(&id) {
            self.tell(Tone::Info, "This download is not in the list any more.", "");
            return;
        }
        // It would belong to a page that is not there, and keep all keys for itself.
        self.menu = None;
        self.page = Page::Hunt;
        self.show_all();
        self.selection.only(id);
        self.watch();
        tx.scroll_into_view(format!("row/{id}"));
    }
}

pub(crate) fn toasts(state: &State, look: &Look) -> Option<El> {
    let keyring = state.keyring.asks_the_person();
    if state.toasts.shown.is_empty() && !keyring {
        return None;
    }
    let foot = if look.breadth() == Breadth::Narrow {
        space::RAIL_SLIM
    } else {
        space::HALL
    };
    let all = state
        .toasts
        .shown
        .iter()
        .take(MOST)
        .map(|toast| one(look, toast));
    // It stays as long as the question, and takes no place from the others.
    let keyring = keyring.then(|| {
        let text = "Your system asks whether BloodLust may use its passwords.";
        framed(look, "toast/keyring", widgets::Tone::Plain, text, None)
    });
    Some(
        below(space::SNUG)
            .items_end()
            .key("toasts")
            .pin(None, None, Some(space::HALL), Some(foot))
            // The first toast comes by itself, not with this.
            .transition(Transition::none())
            .children(all)
            .children(keyring),
    )
}

fn one(look: &Look, toast: &Toast) -> El {
    let Toast { number, notice, .. } = toast;
    let number = *number;
    let tone = match notice.tone {
        Tone::Info => widgets::Tone::Plain,
        Tone::Good => widgets::Tone::Good,
        Tone::Bad => widgets::Tone::Bad,
    };
    let press = |label: &str, act: fn(&mut State, Id, &mut Tx), id: Id| {
        Button::quiet(look, format!("toast/{number}/act"), label).on_press(
            move |state: &mut State, tx: &mut Tx| {
                state.toasts.dismiss(number);
                act(state, id, tx);
            },
        )
    };
    let action = match notice.action {
        NoticeAction::None => None,
        NoticeAction::UndoRemove => {
            Some(press("Undo", |state, _, _| state.send(Msg::UndoRemove), 0))
        }
        NoticeAction::Show { id } => Some(press("Show", State::show, id)),
    };
    let words = [&*notice.message, &*notice.hint].join(" ");
    let key = format!("toast/{number}");
    framed(look, &key, tone, words.trim_end(), action)
}

/// One width for all of them, so that nothing jumps when one goes.
fn framed(look: &Look, key: &str, tone: widgets::Tone, text: &str, action: Option<El>) -> El {
    widgets::toast(look, key, tone, text, action).w(WIDE.min(look.width - 2.0 * space::HALL))
}

#[cfg(test)]
mod tests {
    use bloodlust_link::protocol::Event;

    use super::*;

    fn notice(message: &str, action: NoticeAction) -> Notice {
        Notice {
            message: message.to_owned(),
            action,
            ..Notice::default()
        }
    }

    #[test]
    fn words_go_by_themselves_and_nothing_wakes_after_that() {
        let mut toasts = Toasts::default();
        assert_eq!(toasts.pass(0.0), (false, None));
        toasts.add(notice("Paused.", NoticeAction::None));
        toasts.add(notice("Removed.", NoticeAction::UndoRemove));
        assert_eq!(toasts.pass(10.0), (false, Some(10.0 + STAYS)));
        assert_eq!(toasts.pass(10.0 + STAYS), (true, Some(10.0 + ANSWERED)));
        assert_eq!(toasts.pass(10.0 + ANSWERED), (true, None));
    }

    #[test]
    fn one_that_waited_has_its_whole_time() {
        let mut toasts = Toasts::default();
        for message in ["one", "two", "three"] {
            toasts.add(notice(message, NoticeAction::None));
        }
        toasts.pass(0.0);
        assert_eq!(toasts.pass(STAYS), (true, Some(2.0 * STAYS)));
        assert_eq!(toasts.shown.len(), 1);
        assert_eq!(toasts.pass(2.0 * STAYS), (true, None));
    }

    #[test]
    fn a_newer_version_is_told_once_and_not_on_its_own_page() {
        let there = |version: &str| {
            Event::Update(Update {
                state: UpdateState::Available,
                version: version.to_owned(),
                ..Update::default()
            })
        };
        let mut state = State::new();
        state.apply(there("1.1.0"));
        assert_eq!(state.toasts.shown.len(), 1);
        state.toasts.shown.clear();
        // The core looks again every day, and once there was no network.
        state.apply(there("1.1.0"));
        state.apply(Event::Update(Update {
            state: UpdateState::Failed,
            ..Update::default()
        }));
        state.apply(there("1.1.0"));
        assert_eq!(state.toasts.shown.len(), 0);
        state.page = Page::Sanctum;
        state.sanctum.part = Part::About;
        state.apply(there("1.2.0"));
        state.page = Page::Hunt;
        state.apply(there("1.2.0"));
        assert_eq!(state.toasts.shown.len(), 0);
    }

    #[test]
    fn a_flood_does_not_cover_the_window() {
        let mut toasts = Toasts::default();
        for turn in 0..20 {
            toasts.add(notice(&turn.to_string(), NoticeAction::None));
            toasts.add(notice(&turn.to_string(), NoticeAction::None));
        }
        let shown: Vec<&str> = toasts
            .shown
            .iter()
            .map(|toast| &*toast.notice.message)
            .collect();
        assert_eq!(shown.len(), MOST + WAITING);
        assert_eq!((shown[0], shown[1], shown[2]), ("0", "1", "12"));
    }
}
