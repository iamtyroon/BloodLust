//! The queues, against what the core makes of them.

use bloodlust_link::protocol::{Download, Event, Msg, Queue};
use rune::{Key, Mods};

use super::hands::Hands;

const WIDE: (f32, f32) = (1280.0, 1400.0);

impl Hands {
    fn queues(&self) -> &[Queue] {
        &self.0.state.core.queues
    }

    /// Does what the core does with a queue that is saved or removed.
    pub(super) fn answer(&mut self, sent: &[Msg]) {
        let mut queues = self.queues().to_vec();
        for msg in sent {
            match msg {
                Msg::SaveQueue(new) => {
                    let mut new = new.clone();
                    if let Some(old) = queues.iter_mut().find(|old| old.id == new.id) {
                        *old = new;
                    } else {
                        new.id = queues.iter().map(|own| own.id).max().unwrap_or(0) + 1;
                        queues.push(new);
                    }
                }
                Msg::RemoveQueue { id } => queues.retain(|own| own.id != *id),
                _ => {}
            }
        }
        self.0.update(|state, _| {
            state.apply(Event::Queues(queues));
        });
        self.pass();
    }

    /// The one queue that was saved since the last time.
    fn saved(&mut self) -> Queue {
        let sent = self.sent();
        let [Msg::SaveQueue(queue)] = &*sent else {
            panic!("{sent:?}");
        };
        self.answer(&sent);
        queue.clone()
    }
}

#[test]
fn a_queue_is_stopped_and_started() {
    let mut hands = Hands::on("covens", WIDE);
    hands.press("covens/turn");
    assert_eq!(hands.sent(), [Msg::StopQueue { id: 1 }]);
    hands.press("coven/2");
    hands.press("covens/turn");
    assert_eq!(hands.sent(), [Msg::StartQueue { id: 2 }]);
}

#[test]
fn a_new_queue_opens_and_waits_for_its_name() {
    for scene in ["covens", "covens-empty"] {
        let mut hands = Hands::on(scene, WIDE);
        hands.press("covens/new");
        let new = hands.saved();
        assert_eq!(new.id, 0);
        let id = hands.queues().last().unwrap().id;
        assert_eq!(hands.0.state.covens.open(), Some(id));
        // What is written goes into its name at once, over the one it came with.
        for letter in ["D", "u", "s", "k"] {
            hands.key(Key::Text(letter.to_owned()), Mods::NONE);
        }
        assert_eq!(hands.sent(), []);
        hands.enter();
        let named = hands.saved();
        assert_eq!((named.id, &*named.name), (id, "Dusk"));
    }
}

#[test]
fn a_field_is_kept_when_it_is_left_and_not_before() {
    let mut hands = Hands::on("covens", WIDE);
    hands.write("covens/1/limit", "25 MB/s");
    assert_eq!(hands.sent(), []);
    hands.press("covens/1/name");
    assert_eq!(hands.saved().limit, 25_000_000);
    // And so it is when another queue is opened, and it stays with its own.
    hands.write("covens/1/name", "Midnight");
    hands.press("coven/3");
    let queue = hands.saved();
    assert_eq!((queue.id, &*queue.name), (1, "Midnight"));
    assert_eq!(hands.queues()[2].name, "Weekend");
}

#[test]
fn what_cannot_be_is_never_sent_and_stays_to_be_put_right() {
    let mut hands = Hands::on("covens", WIDE);
    hands.write("covens/1/until", "dawn");
    hands.enter();
    hands.press("covens/1/name");
    assert_eq!(hands.sent(), []);
    let field = |hands: &Hands| {
        let all = hands.0.elements();
        let own = all
            .iter()
            .find(|el| el.key.as_deref() == Some("covens/1/until"));
        own.and_then(|el| el.text.clone()).unwrap()
    };
    assert_eq!(field(&hands), "dawn");
    hands.write("covens/1/until", "7");
    hands.enter();
    assert_eq!(hands.saved().schedule.until, Some(420));
    assert_eq!(field(&hands), "07:00");
}

/// An answer of the core to something else comes while a field is written in.
#[test]
fn an_answer_does_not_disturb_whoever_writes() {
    let mut hands = Hands::on("covens", WIDE);
    hands.press("covens/stops");
    let sent = hands.sent();
    hands.write("covens/1/name", "Mid");
    hands.answer(&sent);
    hands.key(Key::Text("night".to_owned()), Mods::NONE);
    hands.enter();
    assert_eq!(hands.saved().name, "Midnight");
}

#[test]
fn the_dial_is_seen_at_once_and_sent_when_it_is_let_go() {
    let mut hands = Hands::on("covens", WIDE);
    // A quarter around the middle, from nine in the evening back to three in the afternoon.
    let way = [[0.0, 0.0], [-31.0, 74.0], [0.0, 148.0]];
    let turned = hands.queues()[0].schedule.clone();
    hands.drag("covens/dial/from", &way);
    let queue = hands.saved();
    assert_eq!(queue.schedule.from, 15 * 60);
    assert_eq!(queue.schedule.until, turned.until);
}

#[test]
fn a_queue_is_removed_after_a_question_and_the_next_one_comes() {
    let mut hands = Hands::on("covens", WIDE);
    hands.press("covens/remove");
    assert_eq!(hands.sent(), []);
    hands.press("ask/remove");
    let sent = hands.sent();
    assert_eq!(sent, [Msg::RemoveQueue { id: 1 }]);
    hands.answer(&sent);
    assert_eq!(hands.0.state.covens.open(), Some(2));
    for id in [2, 3] {
        hands.answer(&[Msg::RemoveQueue { id }]);
    }
    assert_eq!(hands.0.state.covens.open(), None);
    assert!(hands.has("covens/new"));
}

/// Only what is in the open queue is there, for the eye as for the keys.
#[test]
fn keys_reach_nothing_that_is_not_shown() {
    let all = Mods {
        cmd: true,
        ..Mods::NONE
    };
    let mut hands = Hands::on("covens", WIDE);
    let shown = hands.0.state.list.shown().to_vec();
    assert_eq!(shown, [2, 3, 4, 5, 7, 8]);
    hands.press("coven/2");
    hands.key(Key::Command('a'), all);
    hands.key(Key::Delete, Mods::NONE);
    assert_eq!(hands.sent(), []);
    hands.answer(&[1, 2, 3].map(|id| Msg::RemoveQueue { id }));
    hands.key(Key::Command('a'), all);
    hands.key(Key::Delete, Mods::NONE);
    assert_eq!(hands.sent(), []);
}

/// In a window with one column the rules of a queue take the place of its list. Nothing may be
/// removed there that nobody sees.
#[test]
fn keys_do_nothing_to_a_list_behind_the_rules() {
    let all = Mods {
        cmd: true,
        ..Mods::NONE
    };
    let mut hands = Hands::on("covens-rules", (900.0, 800.0));
    assert!(!hands.has("row/2"));
    hands.key(Key::Command('a'), all);
    hands.key(Key::Down, Mods::NONE);
    hands.key(Key::Delete, Mods::NONE);
    assert_eq!(hands.sent(), []);
    assert_eq!(hands.0.state.selection.len(), 0);
}

#[test]
fn another_queue_is_seen_from_its_top() {
    let mut hands = Hands::on("covens-many", WIDE);
    hands.0.update(|state, _| {
        let all = state.core.downloads.values().filter(|own| own.id > 1000);
        let changed = all.map(|own| Download {
            queue: Some(2),
            ..(**own).clone()
        });
        let (changed, gone) = (changed.collect(), Vec::new());
        state.apply(Event::Downloads { changed, gone });
    });
    hands.pass();
    hands.key(Key::End, Mods::NONE);
    hands.press("coven/2");
    let first = hands.0.state.list.shown()[0];
    assert!(hands.has(&format!("row/{first}")));
}

/// A time that somebody wrote need not lie on a step of the dial.
#[test]
fn a_hand_that_is_only_touched_stays_where_it_is() {
    let mut hands = Hands::on("covens", WIDE);
    hands.write("covens/1/from", "21:33");
    hands.enter();
    let from = |hands: &Hands| hands.queues()[0].schedule.from;
    assert_eq!(from(&hands), 21 * 60 + 33);
    hands.press("covens/dial/from");
    assert_eq!(from(&hands), 21 * 60 + 33);
    hands.drag(
        "covens/dial/from",
        &[[0.0, 0.0], [20.0, -20.0], [40.0, -40.0]],
    );
    assert_eq!(from(&hands) % 5, 0);
}

/// There the whole page scrolls, and what is below its head has a height of its own.
#[test]
fn a_low_window_has_room_for_what_is_in_a_queue() {
    for (scene, key) in [
        ("covens", "row/3"),
        ("covens-rules", "covens/dial"),
        ("covens-empty", "covens/new"),
    ] {
        for size in [(480.0, 420.0), (900.0, 540.0), (1280.0, 540.0)] {
            let mut hands = Hands::on(scene, size);
            hands.0.wheel(size.0 * 0.5, 300.0, -2_000.0);
            hands.pass();
            let all = hands.0.elements();
            let own = all.iter().find(|el| el.key.as_deref() == Some(key));
            let seen = own.map_or(0.0, |el| el.visible[3]);
            assert!(seen > 30.0, "{scene} {size:?}: {seen}");
        }
    }
}

/// Else a second press on Return would be for the first download of the queue.
#[test]
fn the_keys_stay_on_the_button_that_stops_and_starts() {
    let mut hands = Hands::on("covens", WIDE);
    let there = |hands: &Hands| {
        let all = hands.0.elements();
        let own = all.iter().find(|el| el.focused);
        own.and_then(|el| el.label.clone())
    };
    while there(&hands).as_deref() != Some("Stop") {
        hands.key(Key::Tab, Mods::NONE);
    }
    hands.enter();
    assert_eq!(hands.sent(), [Msg::StopQueue { id: 1 }]);
    hands.0.update(|state, _| {
        let mut queues = state.core.queues.to_vec();
        queues[0].running = false;
        state.apply(Event::Queues(queues));
    });
    hands.pass();
    assert_eq!(there(&hands).as_deref(), Some("Start"));
    hands.enter();
    assert_eq!(hands.sent(), [Msg::StartQueue { id: 1 }]);
}
