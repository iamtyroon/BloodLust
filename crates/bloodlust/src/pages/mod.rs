//! The places of the window.

pub(crate) mod blades;
pub(crate) mod covens;
pub(crate) mod crypt;
pub(crate) mod detail;
mod grid;
pub(crate) mod hunt;
mod ledger;
mod nothing;
pub(crate) mod sanctum;
pub(crate) mod stopped;
mod wall;
pub(crate) mod welcome;

use bloodlust_art::widgets::scrolling;
use bloodlust_art::{Breadth, Look, space};
use rune::El;

use crate::app::{Page, State};
use crate::list::Query;
use crate::rail;

/// The ground of every page: its margins, and the room between its parts.
fn page(look: &Look) -> El {
    rune::col()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .px(margin(look))
        .pt(space::GAP)
        .gap(space::SNUG)
}

fn margin(look: &Look) -> f32 {
    if look.breadth() == Breadth::Narrow {
        space::GAP
    } else {
        space::ROOM
    }
}

/// What scrolls in a page with a list. In another order, or with another filter or category, it is
/// another list that takes the place of the old one from its top: rows that all move at once would
/// run through one another. A search only lets the rows close up.
fn one_list(state: &State, look: &Look, name: &str, all: El) -> El {
    let Query {
        filter,
        category,
        queue: _,
        sort,
        down,
        search: _,
    } = &state.query;
    let queue = state.covens.open().filter(|_| state.page == Page::Covens);
    let which = (filter, category, queue, sort, down);
    let list = scrolling(all)
        .key(format!("{name}/{which:?}"))
        .grow(1.0)
        // The rows have their new width at once when the panel comes or goes: so has what cuts them.
        .frame_motion(rune::Anim::INSTANT);
    look.motion.page(list)
}

/// How wide a page with a list is between its margins. `side` is what the iron takes at each side.
/// Tables and walls need it before anything is laid out.
pub(crate) fn room(state: &State, look: &Look, side: f32) -> f32 {
    let detail = if detail::is_beside(state, look) {
        space::DETAIL
    } else {
        0.0
    };
    look.width - 2.0 * (side + margin(look)) - rail::width(look) - detail
}
