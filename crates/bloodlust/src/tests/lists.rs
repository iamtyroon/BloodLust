//! The three ways to draw the list, under the hands of a person.

use bloodlust_link::protocol::{Countdown, Msg};
use rune::{Key, KeyEvent, Mods};

use super::hands::Hands;
use crate::app::{Menu, State};
use crate::bridge::Dead;
use crate::commands;
use crate::dialogs::Ask;
use crate::offer::Form;

const LARGE: (f32, f32) = (1920.0, 1080.0);

/// How wide the element is whose key begins with this.
fn wide(hands: &Hands, key: &str) -> f32 {
    let all = hands.0.elements();
    let is_it = |own: &str| own.starts_with(key);
    let found = all.iter().find(|el| el.key.as_deref().is_some_and(is_it));
    found.map(|el| el.rect[2]).unwrap()
}

/// What a page is told about its width is what the layout gives it.
#[test]
fn the_room_of_a_page_is_known_before_its_layout() {
    for size in [(480.0, 800.0), (900.0, 700.0), (1280.0, 800.0), LARGE] {
        for (scene, list) in [
            ("hunt", "hunt/blades/"),
            ("hunt-alone", "hunt/blades/"),
            ("table", "hunt/table/"),
            ("grid", "hunt/grid/"),
            ("crypt", "crypt/list/"),
            ("crypt-chosen", "crypt/list/"),
        ] {
            let hands = Hands::on(scene, size);
            let told = hands.0.state.room.get();
            let found = wide(&hands, list);
            assert!(
                (told - found).abs() < 0.5,
                "{scene} {size:?}: {told}, not {found}"
            );
        }
    }
}

#[test]
fn a_press_on_a_head_sorts_and_a_second_one_turns_it_round() {
    let mut hands = Hands::on("table", LARGE);
    hands.press("ledger/size");
    let first = hands.0.state.list.shown().to_vec();
    hands.press("ledger/size");
    let second = hands.0.state.list.shown().to_vec();
    assert_ne!(first, second);
    assert_eq!(first.first(), second.last());
}

/// In the grid the arrows go where the eye goes.
#[test]
fn the_arrows_go_through_the_grid() {
    let mut hands = Hands::on("grid", LARGE);
    let at = |hands: &Hands| hands.0.state.selection.cursor().unwrap();
    hands.press("row/1");
    hands.key(Key::Right, Mods::NONE);
    assert_eq!(at(&hands), 2);
    hands.key(Key::Down, Mods::NONE);
    assert!(at(&hands) > 3);
    hands.key(Key::Up, Mods::NONE);
    assert_eq!(at(&hands), 2);
}

/// Nobody sees the list there.
#[test]
fn keys_do_nothing_to_the_list_while_the_settings_are_open() {
    let mut hands = Hands::on("sanctum", LARGE);
    hands.key(Key::Delete, Mods::NONE);
    hands.key(Key::Text(" ".to_owned()), Mods::NONE);
    assert_eq!(hands.sent(), []);
}

/// Whoever answers a question does not mean the list behind it.
#[test]
fn keys_do_nothing_to_the_list_under_a_dialog() {
    let covers: [fn(&mut State); 5] = [
        |state| state.new = true,
        |state| state.form = Some(Form::default()),
        |state| state.ask = Some(Ask::Quit(None)),
        |state| state.core.countdown = Some(Countdown::default()),
        |state| {
            state.dead = Some(Dead {
                message: String::new(),
                detail: String::new(),
            });
        },
    ];
    for (nth, cover) in covers.into_iter().enumerate() {
        let mut hands = Hands::on("hunt", LARGE);
        hands.press("row/2");
        hands.sent();
        hands.0.update(|state, tx| {
            cover(state);
            let event = KeyEvent {
                key: Key::Delete,
                mods: Mods::NONE,
            };
            assert!(!commands::last(state, &event, tx), "{nth}");
        });
        assert_eq!(hands.sent(), [], "{nth}");
    }
}

#[test]
fn a_download_is_put_before_and_behind_another() {
    let mut hands = Hands::on("hunt", LARGE);
    let put = |before| Msg::Reorder {
        ids: vec![2],
        before: Some(before),
    };
    hands.carry("row/2", "row/4", 20.0);
    assert_eq!(hands.sent(), [put(5)]);
    hands.carry("row/2", "row/4", -20.0);
    assert_eq!(hands.sent(), [put(4)]);
    hands.carry("row/2", "row/2", 20.0);
    assert_eq!(hands.sent(), []);
}

/// Where the list goes by name there is no place to put something.
#[test]
fn a_sorted_list_has_an_order_already() {
    let mut hands = Hands::on("table", LARGE);
    hands.press("ledger/name");
    let [first, _, third, ..] = *hands.0.state.list.shown() else {
        panic!("the list is too short");
    };
    hands.carry(&format!("row/{first}"), &format!("row/{third}"), 8.0);
    assert_eq!(hands.sent(), []);
}

#[test]
fn all_that_are_chosen_go_to_a_category_together() {
    let mut hands = Hands::on("several", LARGE);
    let ids = hands.0.state.chosen();
    assert!(ids.len() > 1);
    hands.carry(&format!("row/{}", ids[0]), "category/3", 0.0);
    let category = Some(3);
    assert_eq!(hands.sent(), [Msg::SetCategory { ids, category }]);
}

#[test]
fn what_is_dropped_on_the_queues_asks_for_one() {
    let mut hands = Hands::on("hunt", LARGE);
    hands.carry("row/4", "rail/covens", 0.0);
    assert!(matches!(hands.0.state.menu, Some(Menu::RowsQueue(_))));
    assert_eq!(hands.0.state.chosen(), [4]);
}

/// Whatever hides the downloads can be taken back where nothing is left.
#[test]
fn all_are_shown_again() {
    let mut hands = Hands::on("hunt", LARGE);
    hands.write("hunt/search", "no such thing");
    assert_eq!(hands.0.state.list.shown(), [0; 0]);
    hands.press("nothing/all");
    assert_eq!(hands.0.state.list.shown().len(), 9);
    assert_eq!(hands.0.state.search.text, "");
}

/// Where there is no room beside the list, the panel lies over it until it is closed, and what it
/// does there leaves the settings alone.
#[test]
fn the_details_lie_over_the_list_in_a_smaller_window() {
    let mut hands = Hands::on("hunt", (900.0, 700.0));
    let there = |hands: &Hands| hands.has("detail/over");
    assert!(!there(&hands));
    let held = Mods {
        cmd: true,
        ..Mods::NONE
    };
    hands.key(Key::Command('i'), held);
    assert!(there(&hands));
    hands.key(Key::Escape, Mods::NONE);
    assert!(!there(&hands) && hands.0.state.selection.len() == 1);
    hands.key(Key::Command('i'), held);
    hands.press("detail/close");
    assert!(!there(&hands));
    assert_eq!(hands.sent(), []);
}

/// Rows that all change their places at once would run through one another.
#[test]
fn another_order_or_filter_is_another_list_and_a_search_is_not() {
    let list = |hands: &Hands| {
        let all = hands.0.elements();
        let mut keys = all.iter().filter_map(|el| el.key.clone());
        keys.find(|key| key.starts_with("hunt/blades/")).unwrap()
    };
    let mut hands = Hands::on("hunt", LARGE);
    let first = list(&hands);
    hands.write("hunt/search", "castle");
    assert_eq!(list(&hands), first);
    hands.0.update(|state, _| state.query.down = true);
    hands.pass();
    assert_ne!(list(&hands), first);
}

/// Goes on with Tab until the element with this label has the keys.
fn tab_to(hands: &mut Hands, label: &str) {
    for _ in 0..60 {
        hands.key(Key::Tab, Mods::NONE);
        let all = hands.0.elements();
        let there = all.iter().find(|el| el.focused);
        if there.is_some_and(|el| {
            el.label
                .as_deref()
                .is_some_and(|own| own.starts_with(label))
        }) {
            return;
        }
    }
    panic!("no {label}");
}

/// The keys of the list are for whoever has nothing else under them.
#[test]
fn a_button_is_pressed_with_the_keys_that_mean_something_in_the_list() {
    let space = || Key::Text(" ".to_owned());
    for key in [Key::Enter, space()] {
        let mut hands = Hands::on("hunt", LARGE);
        tab_to(&mut hands, "Pause all");
        hands.sent();
        hands.key(key.clone(), Mods::NONE);
        assert_eq!(hands.sent(), [Msg::PauseAll], "{key:?}");
        let mut hands = Hands::on("covens", LARGE);
        tab_to(&mut hands, "Stop");
        hands.key(key.clone(), Mods::NONE);
        assert_eq!(hands.sent(), [Msg::StopQueue { id: 1 }], "{key:?}");
    }
    // What is not for the button still goes to the list.
    let mut hands = Hands::on("hunt", LARGE);
    let before = hands.0.state.chosen();
    tab_to(&mut hands, "Pause all");
    hands.key(Key::Down, Mods::NONE);
    assert_ne!(hands.0.state.chosen(), before);
    // A row is no button: it means what is chosen.
    tab_to(&mut hands, "castle");
    let ids = hands.0.state.chosen();
    hands.sent();
    hands.key(space(), Mods::NONE);
    assert_eq!(hands.sent(), [Msg::Pause { ids }]);
}

#[test]
fn the_speed_limit_is_moved_with_the_arrows() {
    let mut hands = Hands::on("hunt", LARGE);
    let limit = |hands: &Hands| {
        let settings = hands.0.state.core.settings.as_ref();
        settings.unwrap().downloads.limit
    };
    let (before, chosen) = (limit(&hands), hands.0.state.chosen());
    tab_to(&mut hands, "Most bytes a second");
    hands.key(Key::Up, Mods::NONE);
    assert!(limit(&hands) > before);
    assert_eq!(hands.0.state.chosen(), chosen);
}

/// The details take their room from it, and the buttons at its end lay on the number.
#[test]
fn the_speed_is_clear_of_the_buttons_beside_it() {
    for wide in (480..=1400_u16).step_by(20) {
        for scene in ["hunt", "hunt-alone", "table"] {
            let hands = Hands::on(scene, (f32::from(wide), 800.0));
            let all = hands.0.elements();
            let ends = all.iter().filter(|el| el.path.contains("hunt%2Fspeed"));
            let end = ends.map(|el| el.rect[0] + el.rect[2]).fold(0.0, f32::max);
            assert!(end > 0.0);
            let [button, ..] = hands.at("hunt/all");
            assert!(end < button - 17.0, "{scene} {wide}: {end}, {button}");
        }
    }
}
