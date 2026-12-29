//! The fields of the settings, and what is written in them.

use bloodlust_link::protocol::{Event, Msg, Settings};
use rune::{Key, Mods, QuitReason, QuitResponse, Tx};

use super::hands::Hands;
use crate::app::State;

const HIGH: (f32, f32) = (1280.0, 1400.0);

impl Hands {
    /// The settings that were sent last.
    fn set(&mut self) -> Option<Settings> {
        let sent = self.sent().into_iter().rev();
        let mut set = sent.filter_map(|msg| match msg {
            Msg::SetSettings(settings) => Some(settings),
            _ => None,
        });
        set.next()
    }
}

/// The password stands among the others, and none of them may lose a letter to it.
#[test]
fn every_field_beside_a_password_can_be_written_in() {
    type Of = fn(&Settings) -> &str;
    let fields: [(&str, &str, Of); 5] = [
        ("UserAgent", "Bat/1.0", |own| &own.network.user_agent),
        ("ProxyAddress", "http://moon.example.org:80", |own| {
            &own.network.proxy.address
        }),
        ("ProxyUser", "mina", |own| &own.network.proxy.user),
        ("ProxyPassword", "garlic", |own| &own.network.proxy.password),
        ("ProxyExcept", "localhost", |own| {
            &own.network.proxy.except[0]
        }),
    ];
    for (key, text, of) in fields {
        let mut hands = Hands::on("sanctum-network", HIGH);
        hands.write(&format!("sanctum/{key}"), text);
        hands.key(Key::Tab, Mods::NONE);
        let set = hands.set();
        assert_eq!(set.as_ref().map(of), Some(text), "{key}");
    }
}

/// With the keyboard alone, the next field is one Tab away and not at the other end of the window.
#[test]
fn whoever_presses_return_stays_in_the_field() {
    for (scene, key, text) in [
        ("sanctum-downloads", "sanctum/Limit", "3 MB/s"),
        ("sanctum-network", "sanctum/ProxyPassword", "garlic"),
        ("covens", "covens/1/name", "Dusk"),
        ("covens", "covens/1/limit", "3 MB/s"),
    ] {
        let mut hands = Hands::on(scene, HIGH);
        hands.write(key, text);
        hands.enter();
        assert_eq!(hands.sent().len(), 1, "{key}");
        let all = hands.0.elements();
        let there = all.iter().find(|el| el.focused);
        assert_eq!(there.and_then(|el| el.key.as_deref()), Some(key));
        // It has been said already.
        hands.key(Key::Tab, Mods::NONE);
        assert_eq!(hands.sent(), [], "{key}");
    }
}

/// Else what is typed goes nowhere, and Return presses the cross.
#[test]
fn a_dialog_with_fields_opens_in_its_first_one() {
    for (scene, first) in [
        ("edit", "edit/name"),
        ("sanctum-category", "category/name"),
        ("sanctum-site", "site/host"),
        ("offer-empty", "offer/links"),
    ] {
        let hands = Hands::on(scene, HIGH);
        let all = hands.0.elements();
        let there = all.iter().find(|el| el.focused);
        assert_eq!(there.and_then(|el| el.key.as_deref()), Some(first));
    }
}

/// Nobody leaves the field first when the program ends or its window is closed.
#[test]
fn what_is_written_is_kept_when_the_program_ends() {
    type End = fn(&mut State, &mut Tx);
    let ends: [End; 2] = [
        |state, tx| {
            let answer = state.may_quit(QuitReason::User, tx);
            assert!(matches!(answer, QuitResponse::Quit));
        },
        State::closed,
    ];
    for end in ends {
        for (scene, key) in [
            ("sanctum-downloads", "sanctum/Limit"),
            ("covens", "covens/1/limit"),
        ] {
            let mut hands = Hands::on(scene, HIGH);
            hands.0.update(|state, _| {
                let gone = state.core.downloads.keys().copied().collect();
                let changed = Vec::new();
                state.apply(Event::Downloads { changed, gone });
            });
            hands.write(key, "3 MB/s");
            hands.sent();
            hands.0.update(end);
            assert_eq!(hands.sent().len(), 1, "{key}");
        }
    }
}

/// 25 MB are 25,000,000 bytes, and 26,214,400 where they are counted in 1024.
#[test]
fn a_limit_stays_what_it_is_when_numbers_are_written_in_another_way() {
    let mut hands = Hands::on("covens", HIGH);
    hands.write("covens/1/limit", "25 MB/s");
    hands.enter();
    let sent = hands.sent();
    hands.answer(&sent);
    hands.0.update(|state, tx| {
        state.change(|settings| settings.look.decimal_units ^= true);
        state.closed(tx);
    });
    let sent = hands.sent();
    assert!(matches!(&*sent, [Msg::SetSettings(_)]), "{sent:?}");
}

#[test]
fn from_one_field_to_the_next_with_the_keyboard() {
    let mut hands = Hands::on("sanctum-network", HIGH);
    hands.press("sanctum/ProxyAddress");
    hands.key(Key::Tab, Mods::NONE);
    hands.key(Key::Text("x".to_owned()), Mods::NONE);
    hands.key(Key::Tab, Mods::NONE);
    let user = hands.set().map(|set| set.network.proxy.user);
    assert!(user.is_some_and(|user| user.ends_with('x')));
    let all = hands.0.elements();
    let there = all.iter().find(|el| el.focused);
    let there = there.and_then(|el| el.key.as_deref());
    assert_eq!(there, Some("sanctum/ProxyPassword"));
}
