//! What the core says while the person does something else, and what neither may lose.

use bloodlust_art::Tide;
use bloodlust_link::protocol::{
    Download, DraftEdit, Event, Id, Msg, Offer, Settings, Site, Status,
};
use rune::a11y::Toggled;
use rune::{Key, Mods, QuitReason, RenderTier, Tx};

use super::hands::Hands;
use super::{nothing_runs, settle};
use crate::app::{Menu, Page, State};
use crate::bridge::{Dead, Incoming};
use crate::dialogs::{Ask, site};
use crate::keys::Command;
use crate::list::{Filter, Sort};

const LARGE: (f32, f32) = (1600.0, 1000.0);

fn remove(state: &mut State, gone: Vec<Id>) {
    let changed = Vec::new();
    state.apply(Event::Downloads { changed, gone });
}

fn knock() -> bloodlust_host::door::Knock {
    bloodlust_host::door::Knock::Offer {
        offer: Offer {
            text: "https://a.example.org/moon.iso".to_owned(),
            ..Offer::default()
        },
        queue: None,
        browser: true,
    }
}

/// The browser has been told that the link was taken, so it may not be lost.
#[test]
fn a_link_waits_until_there_is_a_core_again() {
    let mut hands = Hands::on("hunt", LARGE);
    hands.0.update(|state, _| {
        state.stopped(Dead {
            message: String::new(),
            detail: String::new(),
        });
        state.knock(knock());
    });
    let poll = |hands: &mut Hands| {
        hands.0.update(|state, tx| {
            state.poll_at(0.0, tx);
        });
        let sent = hands.sent();
        sent.iter()
            .filter(|msg| matches!(msg, Msg::Offer(_)))
            .count()
    };
    assert_eq!(poll(&mut hands), 0);
    hands.0.update(|state, _| state.restart());
    assert_eq!(poll(&mut hands), 1);
    assert_eq!(poll(&mut hands), 0);
}

/// Nothing runs without a core, and the computer may go to sleep.
#[test]
fn nothing_runs_when_the_core_is_gone() {
    let mut hands = Hands::on("hunt", LARGE);
    assert!(hands.0.state.core.pulse.running > 0);
    hands.0.update(|state, _| {
        state.stopped(Dead {
            message: String::new(),
            detail: String::new(),
        });
    });
    assert_eq!(hands.0.state.core.pulse.running, 0);
}

/// The server says the name of the file while the dialog about it is open.
#[test]
fn a_name_from_the_server_is_not_taken_back() {
    let mut hands = Hands::on("edit", LARGE);
    hands.0.update(|state, _| {
        let mut own: Download = (*state.core.downloads[&5]).clone();
        "what-the-server-says.zip".clone_into(&mut own.name);
        let gone = Vec::new();
        state.apply(Event::Downloads {
            changed: vec![own],
            gone,
        });
    });
    hands.pass();
    hands.write("edit/folder", "/mnt/crypt");
    hands.press("edit/save");
    let sent = hands.sent();
    let changes = sent
        .iter()
        .filter(|msg| matches!(msg, Msg::EditDownload { .. }));
    assert_eq!(changes.count(), 1, "{sent:?}");
}

/// One link of 24 cannot be had, so some are chosen and not all. A screen reader is told as much.
#[test]
fn a_press_on_all_of_them_chooses_the_rest_first() {
    let mut hands = Hands::on("offer-many", LARGE);
    let told = |hands: &Hands| {
        let all = hands.0.accessibility_tree().nodes;
        let own = all.iter().find(|(_, el)| el.label() == Some("All of them"));
        own.unwrap().1.toggled()
    };
    let mut draft = (**hands.0.state.core.draft.as_ref().unwrap()).clone();
    let every = u32::try_from(draft.items.len()).unwrap();
    for (chosen, state, next) in [
        (every - 1, Toggled::Mixed, true),
        (every, Toggled::True, false),
        (0, Toggled::False, true),
    ] {
        draft.chosen = chosen;
        hear(&hands, Event::Draft(Some(draft.clone())));
        hands.pass();
        assert_eq!(told(&hands), Some(state));
        hands.press("offer/all");
        assert_eq!(hands.sent(), [Msg::EditDraft(DraftEdit::ChooseAll(next))]);
    }
}

/// The field shows 1.2 MB/s.
#[test]
fn the_limit_of_a_site_that_nobody_touched_stays() {
    let mut hands = Hands::on("hunt", LARGE);
    let own = Site {
        id: 3,
        host: "a.example.org".to_owned(),
        limit: 1_234_567,
        ..Site::default()
    };
    let shown = own.clone();
    hands.0.update(|state, _| {
        let draft = site::Draft::new(shown, state.units());
        state.ask = Some(Ask::Site(Box::new(draft)));
    });
    hands.pass();
    hands.press("site/save");
    assert_eq!(hands.sent(), [Msg::SaveSite(own)]);
}

#[test]
fn what_is_gone_is_not_chosen_any_more() {
    let mut hands = Hands::on("several", LARGE);
    assert!(hands.has("bar"));
    let gone = hands.0.state.chosen();
    hands.0.update(|state, _| remove(state, gone));
    hands.pass();
    assert_eq!(hands.0.state.selection.len(), 0);
    assert!(!hands.has("bar"));
}

#[test]
fn the_keys_go_on_from_where_something_was_removed() {
    let mut hands = Hands::on("hunt-many", LARGE);
    let shown = hands.0.state.list.shown().to_vec();
    hands.press(&format!("row/{}", shown[3]));
    hands.0.update(|state, _| remove(state, vec![shown[3]]));
    hands.pass();
    assert_eq!(hands.0.state.selection.cursor(), None);
    hands.key(Key::Down, Mods::NONE);
    assert_eq!(hands.0.state.selection.cursor(), Some(shown[4]));
}

/// The panel would show the parts of another download.
#[test]
fn the_core_hears_of_every_way_to_another_download() {
    type Way = (&'static str, fn(&mut State, &mut Tx, Id));
    let ways: [Way; 7] = [
        ("filter", |state, _, _| state.filter(Filter::Paused)),
        ("category", |state, _, one| {
            let own = state.core.downloads[&one].category;
            let all = state.core.categories.iter().map(|category| category.id);
            let other = all.into_iter().find(|id| Some(*id) != own);
            state.pick_category(other.unwrap());
        }),
        ("page", |state, _, _| state.go(Page::Sanctum)),
        ("gone", |state, _, one| remove(state, vec![one])),
        ("clear", |state, tx, _| state.run(Command::Close, tx)),
        ("all", |state, tx, _| {
            state.run(Command::Close, tx);
            state.run(Command::SelectAll, tx);
        }),
        ("search", |state, _, _| {
            "no such thing".clone_into(&mut state.search.text);
            state.search_changed();
        }),
    ];
    for (name, way) in ways {
        let mut hands = Hands::on("hunt-many", LARGE);
        let one = hands.0.state.list.shown()[0];
        hands.press(&format!("row/{one}"));
        hands.0.update(|state, tx| way(state, tx, one));
        let sent = hands.sent();
        let told = sent.iter().rev().find_map(|msg| match msg {
            Msg::Watch { id } => Some(*id),
            _ => None,
        });
        assert_eq!(told, Some(hands.0.state.selection.cursor()), "{name}");
    }
}

/// Two changes while the core answers the first: the second holds.
#[test]
fn an_answer_to_older_settings_changes_nothing() {
    let mut hands = Hands::on("hunt", LARGE);
    hands.0.update(|state, _| {
        state.change(|settings| settings.look.scale = 110);
        let first = Settings::clone(state.core.settings.as_ref().unwrap());
        state.change(|settings| settings.look.bits = true);
        let second = Settings::clone(state.core.settings.as_ref().unwrap());
        state.apply(Event::Settings(first.clone()));
        assert_eq!(state.core.settings.as_deref(), Some(&second));
        state.apply(Event::Settings(second.clone()));
        assert_eq!(state.core.settings.as_deref(), Some(&second));
        // The core's own word, or that of another window, holds again after that.
        state.apply(Event::Settings(first.clone()));
        assert_eq!(state.core.settings.as_deref(), Some(&first));
    });
}

#[test]
fn what_was_written_is_still_there_after_a_question() {
    let mut hands = Hands::on("edit", LARGE);
    hands.write("edit/folder", "/mnt/crypt");
    for _ in 0..2 {
        hands.0.update(|state, tx| {
            state.may_quit(QuitReason::User, tx);
        });
    }
    hands.pass();
    hands.press("ask/cancel");
    hands.press("edit/save");
    assert_eq!(hands.sent().len(), 1);
}

#[test]
fn a_download_is_shown_in_the_order_that_was_chosen() {
    let mut hands = Hands::on("hunt-many", LARGE);
    hands.0.update(|state, tx| {
        state.sort(Sort::Name);
        state.show(3, tx);
        assert_eq!(state.selection.cursor(), Some(3));
        state.show(999_999, tx);
        assert_eq!(state.selection.cursor(), Some(3));
        assert_eq!(state.query.sort, Sort::Name);
    });
}

/// On another page nobody sees which category is chosen.
#[test]
fn a_category_from_another_page_is_shown() {
    let mut hands = Hands::on("hunt-many", LARGE);
    hands.0.update(|state, _| {
        for _ in 0..2 {
            state.go(Page::Sanctum);
            state.pick_category(1);
            assert_eq!((state.page, state.query.category), (Page::Hunt, Some(1)));
        }
        state.pick_category(1);
        assert_eq!(state.query.category, None);
    });
}

/// One that was finished before, or that comes with the first list, has no seal.
#[test]
fn a_seal_is_pressed_as_a_download_ends_and_goes_by_itself() {
    let mut hands = Hands::on("hunt", LARGE);
    let seal = |id: Id| format!("seal/{id}");
    let done = |hands: &Hands| {
        let all = hands.0.state.core.downloads.values();
        let own = all.into_iter().find(|own| own.status == Status::Finished);
        own.map(|own| own.id).unwrap()
    };
    let before = done(&hands);
    hands.0.update(|state, _| {
        let own = Download {
            status: Status::Finished,
            ..(*state.core.downloads[&3]).clone()
        };
        let again = (*state.core.downloads[&before]).clone();
        let gone = Vec::new();
        state.apply(Event::Downloads {
            changed: vec![own, again],
            gone,
        });
    });
    hands.0.frame(0.1);
    assert!(hands.has(&seal(3)) && !hands.has(&seal(before)));
    for _ in 0..30 {
        hands.0.frame(0.1);
        hands.0.update(|state, tx| {
            state.poll_at(tx.clock(), tx);
        });
    }
    assert!(!hands.has(&seal(3)));
}

/// Only what is in view can have the one that moves, and the rest lies still.
#[test]
fn a_queue_that_comes_to_its_end_is_no_swarm() {
    let mut hands = Hands::on("hunt-many", LARGE);
    hands.0.update(|state, _| {
        let all = state.core.downloads.values();
        let running = all.filter(|own| own.status != Status::Finished).take(100);
        let changed: Vec<Download> = running
            .map(|own| Download {
                status: Status::Finished,
                ..(**own).clone()
            })
            .collect();
        assert_eq!(changed.len(), 100);
        let gone = Vec::new();
        state.apply(Event::Downloads { changed, gone });
    });
    hands.pass();
    let state = &hands.0.state;
    let all = state.core.downloads.keys();
    let fresh = all.filter(|id| state.seals.on(**id) == Some(true)).count();
    assert!(fresh <= 1, "{fresh}");
}

/// A frame of a fast screen.
const SHORT: f64 = 1.0 / 120.0;

fn hear(hands: &Hands, event: Event) {
    hands
        .0
        .state
        .bridge
        .as_ref()
        .unwrap()
        .say(Incoming::Event(event));
}

/// Where the row of this download is drawn now.
fn height_of(hands: &Hands, id: Id) -> f32 {
    let key = format!("row/{id}");
    let all = hands.0.elements();
    let own = all
        .iter()
        .find(|el| el.key.as_deref() == Some(&key) && !el.exiting);
    own.unwrap().rect[1]
}

/// What the core says is no press of a hand, and would be swapped in one frame.
#[test]
fn what_the_core_changes_moves_too_but_not_the_first_list() {
    let leaves_slowly = |filled: bool, gone: Vec<Id>| {
        let mut hands = Hands::on("hunt", LARGE);
        hands.pass();
        if !filled {
            hands.0.state.core.settings = None;
        }
        let changed = Vec::new();
        hear(&hands, Event::Downloads { changed, gone });
        hands.0.frame(SHORT);
        assert!(!hands.has("row/1"));
        let all = hands.0.elements();
        all.iter()
            .any(|el| el.exiting && el.key.as_deref() == Some("row/1"))
    };
    assert!(leaves_slowly(true, vec![1]));
    assert!(!leaves_slowly(true, (1..100).collect()));
    assert!(!leaves_slowly(false, vec![1]));
}

#[test]
fn the_rows_below_one_that_is_removed_close_up_and_soon_rest() {
    let mut hands = Hands::on("hunt", LARGE);
    hands.pass();
    let start = height_of(&hands, 2);
    let (changed, gone) = (Vec::new(), vec![1]);
    hear(&hands, Event::Downloads { changed, gone });
    let way: Vec<f32> = (0..60)
        .map(|_| {
            hands.0.frame(SHORT);
            height_of(&hands, 2)
        })
        .collect();
    let end = way[59];
    assert!(end < start - 40.0, "{start} to {end}");
    assert!(way[0] > end + 20.0, "it jumped: {way:?}");
    // A quarter of a second.
    assert!((way[29] - end).abs() < 0.5, "it takes too long: {way:?}");
}

/// One dark serves them all, so it does not flicker between two.
#[test]
fn the_dark_lies_right_under_the_uppermost_dialog() {
    let mut hands = Hands::on("offer", LARGE);
    let places = |hands: &Hands| {
        let all = hands.0.elements();
        ["offer/over", "dark/dialog", "ask/over"]
            .map(|key| all.iter().position(|el| el.key.as_deref() == Some(key)))
    };
    let [offer, dark, ask] = places(&hands);
    assert!(dark.is_some() && dark < offer && ask.is_none());
    hands.0.update(|state, _| state.ask = Some(Ask::Quit(None)));
    hands.0.frame(SHORT);
    let [offer, dark, ask] = places(&hands);
    assert!(offer.is_some() && offer < dark && dark < ask);
}

/// Or the words of one would be read through those of the other.
#[test]
fn rows_that_change_their_places_hide_one_another_for_a_moment() {
    let mut hands = Hands::on("hunt", LARGE);
    let mut order = hands.0.state.core.order.to_vec();
    order.swap(1, 2);
    let (one, other) = (order[1], order[2]);
    hear(&hands, Event::Order(order));
    hands.0.frame(SHORT);
    let passing = |hands: &Hands| [one, other].map(|id| hands.0.state.passing.has(id));
    assert_eq!(passing(&hands), [true, true]);
    for _ in 0..60 {
        hands.0.frame(SHORT);
    }
    assert_eq!(passing(&hands), [false, false]);
}

/// The display could show five times as many pictures, and each of them costs.
#[test]
fn what_flows_waits_for_its_time_and_not_for_the_display() {
    let mut hands = Hands::on("hunt", LARGE);
    let greedy = |hands: &mut Hands| (0..120).filter(|_| hands.0.frame(SHORT)).count();
    assert_eq!(greedy(&mut hands), 0);
    // The usual step of a large file, which nobody could see gliding.
    let mut pulse = (*hands.0.state.core.pulse).clone();
    for beat in &mut pulse.beats {
        beat.done += 100_000;
    }
    hear(&hands, Event::Pulse(pulse));
    assert_eq!(greedy(&mut hands), 0);
    let next = hands.0.next_wake().unwrap().as_secs_f32();
    assert!(next <= 1.0 / Tide::RATE, "{next}");
}

/// Without a card each picture costs the processor, and the pulses move the blood on.
#[test]
fn nothing_flows_by_itself_without_a_graphics_card_or_with_nobody_there() {
    let card = Some(RenderTier::HardwareGpu);
    for (tier, there) in [
        (None, true),
        (Some(RenderTier::SoftwareCpu), true),
        (Some(RenderTier::SoftwareGpu), true),
        (card, false),
    ] {
        let mut hands = Hands::on("hunt", LARGE);
        hands.0.set_render_tier(tier);
        hands.0.window_focus(there);
        settle(&mut hands.0);
        let next = hands.0.next_wake().map(|next| next.as_secs_f32());
        assert!(next.is_none_or(|next| next > 0.5), "{tier:?}: {next:?}");
    }
}

/// A small file fills in steps that a person sees. Said twice they still glide, as the core tells of
/// the pulse and of the download.
#[test]
fn a_bar_glides_where_a_graphics_card_draws_it_and_else_takes_its_step_at_once() {
    let glides = |tier| {
        let mut hands = Hands::on("hunt", LARGE);
        hands.0.set_render_tier(Some(tier));
        hands.0.window_focus(true);
        settle(&mut hands.0);
        let mut pulse = (*hands.0.state.core.pulse).clone();
        for beat in &mut pulse.beats {
            beat.done += beat.size.unwrap_or(1 << 30) / 20;
        }
        hear(&hands, Event::Pulse(pulse.clone()));
        hear(&hands, Event::Pulse(pulse));
        (0..60).filter(|_| hands.0.frame(SHORT)).count() > 5
    };
    assert!(glides(RenderTier::HardwareGpu));
    assert!(!glides(RenderTier::SoftwareCpu));
}

/// Numbers come several times a second, and go straight to what shows them.
#[test]
fn a_pulse_with_other_counts_draws_no_more_frames_than_one_without() {
    let frames = |more: u32| {
        let mut hands = Hands::on("hunt", LARGE);
        hands.0.update(|state, _| nothing_runs(state));
        for _ in 0..60 {
            hands.0.frame(1.0);
        }
        let mut pulse = (*hands.0.state.core.pulse).clone();
        pulse.waiting += more;
        hear(&hands, Event::Pulse(pulse));
        let drawn = (0..600).take_while(|_| hands.0.frame(SHORT)).count();
        assert!(drawn < 600, "it never comes to rest");
        drawn
    };
    // The one frame that the words need.
    assert!(frames(1) <= frames(0) + 1);
}

/// Its page or its dialog is gone, and nobody could close it: all keys would be dead.
#[test]
fn a_menu_goes_with_what_it_hangs_in() {
    type Way = fn(&mut State, &mut Tx);
    let ways: [(&str, Way); 2] = [
        // Somebody clicks on a message of the desktop.
        ("covens-after", |state, tx| state.show(3, tx)),
        ("offer", |state, _| {
            state.menu = Some(Menu::OfferQueue);
            state.apply(Event::Draft(None));
        }),
    ];
    for (scene, way) in ways {
        let mut hands = Hands::on(scene, LARGE);
        hands.0.update(way);
        hands.pass();
        hands.sent();
        hands.key(
            Key::Command('p'),
            Mods {
                cmd: true,
                ..Mods::NONE
            },
        );
        assert_eq!(hands.sent(), [Msg::PauseAll], "{scene}");
    }
}

/// The last change is lost with the core, and the settings show what holds.
#[test]
fn a_change_that_the_core_never_saw_is_not_shown_after_a_restart() {
    let mut hands = Hands::on("sanctum-downloads", LARGE);
    let at_once = |state: &State| state.core.settings.as_ref().unwrap().downloads.at_once;
    hands.0.update(|state, _| {
        state.change(|settings| settings.downloads.at_once = 4);
        let kept = (**state.core.settings.as_ref().unwrap()).clone();
        state.apply(Event::Settings(kept.clone()));
        state.change(|settings| settings.downloads.at_once = 5);
        state.restart();
        state.apply(Event::Settings(kept));
    });
    assert_eq!(at_once(&hands.0.state), 4);
}

#[test]
fn the_question_before_the_end_knows_that_the_last_one_has_ended() {
    let mut hands = Hands::on("quit", LARGE);
    let says = |hands: &Hands, words: &str| {
        let all = hands.0.elements();
        all.iter()
            .any(|el| el.text.as_deref().is_some_and(|own| own.contains(words)))
    };
    assert!(says(&hands, "3 downloads are running."));
    hands.0.update(|state, _| {
        let gone = state.core.downloads.keys().copied().collect();
        let changed = Vec::new();
        state.apply(Event::Downloads { changed, gone });
    });
    hands.pass();
    assert!(!says(&hands, "0 downloads"));
    assert!(says(&hands, "Nothing is running any more."));
}
