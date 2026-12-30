//! The small window about one download.

use bloodlust_link::protocol::{Download, Event, Msg, Start, Status};
use rune::{App, AppSpec, Env};

use super::hands::Hands;
use super::settle;
use crate::app::State;
use crate::bridge::Bridge;
use crate::{scenes, tag};

fn tag_with(scene: &str) -> Hands {
    let app = App::new(AppSpec::<State> {
        fonts: &bloodlust_art::type_::FONTS,
        families: bloodlust_art::type_::FAMILIES,
        poll: Some(State::poll_at),
        ..AppSpec::new("", tag::SIZE, State::new, tag::view)
    });
    let mut window = app.headless_runtime(tag::SIZE, Env::new(true, 1.0));
    window.update(|state, _| {
        (scenes::named(scene).1)(state);
        state.bridge = Some(Bridge::off());
    });
    settle(&mut window);
    Hands(window)
}

fn hear(hands: &mut Hands, event: Event) {
    hands.0.update(|state, _| {
        state.apply(event);
    });
    hands.pass();
}

/// The download that comes of the link, with this status.
fn told(hands: &mut Hands, status: Status) {
    let new = Download {
        id: 9_000,
        name: "the-castle-of-otranto.epub".to_owned(),
        size: Some(100),
        done: 50,
        status,
        ..Download::default()
    };
    let (changed, gone) = (vec![new], Vec::new());
    hear(hands, Event::Downloads { changed, gone });
}

#[test]
fn it_goes_from_the_question_to_the_file() {
    let mut hands = tag_with("offer");
    hands.press("tag/now");
    let start = Start::Now;
    assert_eq!(hands.sent(), [Msg::AcceptDraft { start }]);
    told(&mut hands, Status::Running);
    hear(&mut hands, Event::Draft(None));
    assert!(!hands.has("tag/now"));
    hands.press("tag/turn");
    assert_eq!(hands.sent(), [Msg::Pause { ids: vec![9_000] }]);
    assert!(!hands.has("tag/open"));
    told(&mut hands, Status::Finished);
    assert!(hands.has("tag/open") && hands.has("tag/folder") && !hands.has("tag/turn"));
}

#[test]
fn a_link_for_later_leaves_nothing_to_show() {
    let mut hands = tag_with("offer");
    hands.press("tag/later");
    let start = Start::Later;
    assert_eq!(hands.sent(), [Msg::AcceptDraft { start }]);
    told(&mut hands, Status::Resting);
    hear(&mut hands, Event::Draft(None));
    assert!(!hands.has("tag/turn") && !hands.has("tag/now"));
}

#[test]
fn everything_on_it_has_a_name() {
    let mut hands = tag_with("offer");
    let issues = hands.0.a11y_audit();
    assert!(issues.is_empty(), "{issues:#?}");
    hands.press("tag/now");
    told(&mut hands, Status::Running);
    hear(&mut hands, Event::Draft(None));
    let issues = hands.0.a11y_audit();
    assert!(issues.is_empty(), "{issues:#?}");
}
