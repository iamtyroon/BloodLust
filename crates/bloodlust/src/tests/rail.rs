//! The rail at the side, in windows of every height.

use bloodlust_link::protocol::{Category, Event};

use super::hands::Hands;
use crate::app::Page;
use crate::scenes;

const LAST: &str = "category/15";

/// A window in which a person has made many categories.
fn with_many(height: f32, page: Page) -> Hands {
    let mut hands = Hands::on("hunt", (1000.0, height));
    hands.0.update(|state, _| {
        let all = (1..=15).map(|id| Category {
            id,
            name: format!("Category {id}"),
            ..scenes::categories()[0].clone()
        });
        state.apply(Event::Categories(all.collect()));
        state.go(page);
    });
    hands.pass();
    hands
}

/// How much is seen of the last line of the menu over the list, once a person has gone down there.
fn last_of_menu(hands: &mut Hands) -> f32 {
    let all = hands.0.elements();
    let lines = all.iter().filter_map(|el| {
        let nth = el.key.as_deref()?.strip_prefix("hunt/how/")?;
        nth.parse::<usize>().ok()
    });
    let last = lines.max().unwrap();
    let [x, y] = hands.at("hunt/how/1");
    hands.0.wheel(x, y, -2_000.0);
    hands.pass();
    seen(hands, &format!("hunt/how/{last}"))
}

/// How much of the height of what has this key is seen.
fn seen(hands: &Hands, key: &str) -> f32 {
    let all = hands.0.elements();
    let own = all.iter().find(|el| el.key.as_deref() == Some(key));
    own.map_or(0.0, |el| el.visible[3])
}

#[test]
fn the_last_category_can_be_reached_at_every_height() {
    for height in (420..=1080_u16).step_by(20) {
        for page in Page::ALL {
            let mut hands = with_many(f32::from(height), page);
            if hands.has(LAST) {
                // A list that shows a sliver of itself is one that nobody finds.
                assert!(seen(&hands, "category/1") > 30.0, "{height} {page:?}");
                let [x, y] = hands.at("category/1");
                hands.0.wheel(x, y, -2_000.0);
                hands.pass();
                assert!(seen(&hands, LAST) > 30.0, "{height} {page:?}");
            } else if page == Page::Hunt {
                hands.press("hunt/menu");
                let menu = last_of_menu(&mut hands);
                assert!(menu > 30.0, "{height}: {menu} of the menu");
            }
        }
    }
}

/// On a new computer no limit has been set, and the switch was on while nothing held anything back.
#[test]
fn the_first_press_on_the_limit_sets_one() {
    let mut hands = Hands::on("hunt", (1280.0, 900.0));
    hands.0.update(|state, _| {
        state.change(|settings| {
            settings.downloads.limit = 0;
            settings.downloads.limited = false;
        });
    });
    hands.pass();
    let set = |hands: &mut Hands| {
        hands.press("thirst/on");
        let settings = hands.0.state.core.settings.as_ref();
        settings
            .map(|own| (own.downloads.limited, own.downloads.limit))
            .unwrap()
    };
    assert_eq!(set(&mut hands), (true, 2_000_000));
    assert_eq!(set(&mut hands), (false, 2_000_000));
}
