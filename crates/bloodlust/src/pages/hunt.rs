//! The Hunt: everything in the list, and the heart over it.

use bloodlust_art::widgets::{
    Button, Field, Line, Menu, Place, Segment, below, beside, line, tabs, uncut,
};
use bloodlust_art::{Breadth, Heart, Look, Sign, heart, space, trace, type_};
use bloodlust_link::protocol::{Id, Msg, Via};
use rune::{Align, Cx, El, Tx};

use super::{blades, detail, grid, ledger, nothing, page};
use crate::app::{self, State};
use crate::figures;
use crate::keys::{Command, caps};
use crate::list::{Filter, Sort};
use crate::{menu, rail};

pub(crate) const SEARCH: &str = "hunt/search";
const MENU: &str = "hunt/menu";

/// The ways to draw the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Style {
    Blades,
    Table,
    Grid,
}

/// With the names that the settings have for them, and those for people.
const STYLES: [(Style, &str, &str, Sign); 3] = [
    (Style::Blades, "blades", "Blades", Sign::Blades),
    (Style::Table, "ledger", "Table", Sign::Ledger),
    (Style::Grid, "windows", "Grid", Sign::Windows),
];

impl State {
    pub(super) fn style(&self) -> Style {
        let own = self.core.settings.as_ref().map(|own| &*own.look.list);
        let known = STYLES.iter().find(|(_, name, ..)| Some(*name) == own);
        known.map_or(Style::Blades, |(style, ..)| *style)
    }
}

pub(crate) fn view(state: &State, look: &Look, cx: &Cx<State>) -> El {
    let main = page(look)
        .child(altar(state, look))
        .child(tools(state, look))
        .child(list(state, look, cx));
    rune::row()
        .w_full()
        .h_full()
        .child(main)
        .children(detail::at_side(state, look))
}

/// The heart, how fast everything is, and what can be done to all of it.
fn altar(state: &State, look: &Look) -> El {
    let theme = &look.theme;
    let flow = &state.moves.flow;
    let pulse = &state.core.pulse;
    // Beside the details there can be as little room as in a narrow window.
    let narrow = look.breadth() == Breadth::Narrow || state.room.get() < TIGHT;
    // A table is for many rows, so the heart leaves them its room.
    let small = narrow || state.style() == Style::Table;
    let orb = if small {
        space::HEART * 0.5
    } else {
        space::HEART
    };
    let heart = heart(
        look,
        "heart",
        "How much of everything that runs is there",
        Heart {
            level: &flow.level,
            pace: &flow.pace,
            tide: &state.moves.tide,
            alive: pulse.running > 0,
        },
        orb,
    );
    let figure = if small { type_::NUMBER } else { SPEED };
    // The beat comes and goes before them, and without keys they would change places with it. What
    // stands beside a number that gets wider moves in the same frame, or they would lie on each
    // other.
    let [number, unit] = &flow.speed;
    let speed = beside(space::SNUG)
        .key("hunt/speed")
        .instant_changes()
        .items_baseline()
        .child(number.told(uncut("", figure, theme.title)))
        .child(unit.told(uncut("", type_::HEADING, theme.ink_soft)));
    let runs = match (pulse.running, pulse.waiting) {
        (0, 0) => "Nothing is running".to_owned(),
        (running, 0) => format!("{running} running"),
        (running, waiting) => format!("{running} running, {waiting} waiting"),
    };
    // There is no room for both beside the buttons, and the panel has the time as well.
    let left = (!narrow).then(|| flow.left.told(line("", type_::BODY, theme.ink_soft)));
    let told = beside(space::WIDE)
        .key("hunt/told")
        .instant_changes()
        .child(line(runs, type_::BODY, theme.ink_soft))
        .children(left);
    // The heartbeat goes through all the room between the heart and the buttons, under the number.
    let beat = rune::el()
        .key("hunt/beat")
        .pin(Some(0.0), None, Some(0.0), Some(0.0))
        .h(orb * 0.25)
        .opacity(BEAT)
        .inert()
        .child(trace(look, "hunt/trace", &flow.trace));
    let numbers = rune::col()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .justify_center()
        // A line at rest says nothing.
        .children((!narrow && pulse.running > 0).then_some(beat))
        .child(speed)
        .child(told);

    let counts = state.list.total();
    let left = counts.left() > 0;
    let all = if left {
        Button::sign(look, "hunt/all", Sign::Pause, "Pause all").keys(caps(Command::PauseAll))
    } else {
        Button::sign(look, "hunt/all", Sign::Play, "Resume all")
            .keys(caps(Command::ResumeAll))
            .disabled(counts.of(Filter::Paused) + counts.of(Filter::Failed) == 0)
    };
    let all = all.on_press(move |state: &mut State| {
        state.send(if left { Msg::PauseAll } else { Msg::ResumeAll });
    });
    let add = Button::main(look, "hunt/add", if narrow { "Add" } else { "Add links" })
        .with(Sign::Plus)
        .keys(caps(Command::Add))
        .on_press(|state: &mut State| state.offer(Via::Window, ""));
    rune::row()
        .key("altar")
        .w_full()
        .h(orb)
        .shrink_by(0.0)
        .items_center()
        .gap(space::WIDE)
        .child(heart)
        .child(numbers)
        .child(beside(space::SNUG).shrink_by(0.0).child(all).child(add))
}

/// The large heart, the speed with the words under it and the buttons need this much.
const TIGHT: f32 = 560.0;
/// How loud the heartbeat is: engraved, and never in the way of the number.
const BEAT: f32 = 0.35;
/// The speed of everything, the largest thing in the window.
const SPEED: rune::TextStyle = rune::TextStyle {
    size: 56.0,
    line_height: 58.0,
    ..type_::NUMBER
};

/// Which ones are shown, the search, and how the list is drawn.
fn tools(state: &State, look: &Look) -> El {
    let counts = state.list.counts();
    let labels = Filter::ALL.map(|filter| match counts.of(filter) {
        0 => filter.name().to_owned(),
        many => figures::beside(filter.name(), many),
    });
    let items: Vec<Segment<'_>> = labels.iter().map(|label| Segment::words(label)).collect();
    let selected = Filter::ALL
        .iter()
        .position(|filter| *filter == state.query.filter);
    let tabs = tabs(
        look,
        "hunt/filter",
        "Which downloads are shown",
        &items,
        selected.unwrap_or_default(),
        |state: &mut State, at, _: &mut Tx| {
            state.filter(Filter::ALL.get(at).copied().unwrap_or_default());
        },
    );
    let tabs = menu::bar(state, look).unwrap_or(tabs);
    let open = state.menu == Some(app::Menu::List);
    let hint = if rail::is_open(look) {
        "Sort and view"
    } else {
        "Sort, view, categories and speed limit"
    };
    // It is lit as well where nothing else says that the list is not all there is.
    let only = !rail::is_open(look) && state.query.category.is_some();
    let menu = Button::sign(look, MENU, Sign::Sort, hint)
        .on(open || only)
        .on_press(|state: &mut State| state.toggle_menu(app::Menu::List));
    let menu = beside(space::TIGHT)
        .shrink_by(0.0)
        .child(menu)
        .children(open.then(|| how(state, look)));
    // Below each other where they would press each other flat.
    if look.width < FLAT {
        let first = beside(space::SNUG)
            .child(
                rune::row()
                    .grow(1.0)
                    .min_w(0.0)
                    .child(search(state, look).grow(1.0)),
            )
            .child(menu);
        return below(space::TIGHT).shrink_by(0.0).child(first).child(tabs);
    }
    beside(space::WIDE)
        .w_full()
        .shrink_by(0.0)
        .child(rune::el().grow(1.0).min_w(0.0).child(tabs))
        .child(search(state, look).w(SEARCH_WIDE).shrink_by(0.0))
        .child(menu)
}

/// Narrower windows have the search over the filters.
const FLAT: f32 = 1400.0;
pub(super) const SEARCH_WIDE: f32 = 220.0;

/// The one search of the window: other pages ask it the same.
pub(super) fn search(state: &State, look: &Look) -> El {
    Field::new(look, SEARCH, &state.search, "Search downloads")
        .placeholder("Search")
        .sign(Sign::Search)
        .el(|input| {
            input
                .on_edit(|state: &mut State| &mut state.search)
                .on_input_change(|state: &mut State, _| state.search_changed())
        })
}

/// What a line of the menu over the list does.
#[derive(Clone, Copy)]
enum Pick {
    Sort(Sort),
    /// With the name that the settings have for it.
    Style(&'static str),
    Category(Id),
    Limit,
}

/// The menu that says what is in the list, how it is sorted and how it is drawn.
fn how(state: &State, look: &Look) -> El {
    let style = state.style();
    let sorts = Sort::ALL.map(|sort| {
        let line = Line::new(sort.name()).checked(state.query.sort == sort);
        (line, Some(Pick::Sort(sort)))
    });
    let styles = STYLES.map(|(own, name, words, sign)| {
        let line = Line::new(words).sign(sign).checked(style == own);
        (line, Some(Pick::Style(name)))
    });
    let lines = [(Line::head("Sort by"), None)].into_iter().chain(sorts);
    let lines = lines
        .chain([(Line::rule(), None), (Line::head("View"), None)])
        .chain(styles)
        .chain(of_rail(state, look));
    let (lines, picks): (Vec<Line>, Vec<Option<Pick>>) = lines.unzip();
    Menu::new(look, "hunt/how", Place::Key(MENU.to_owned(), Align::End))
        .lines(lines)
        .el(
            move |state: &mut State, at, _: &mut Tx| {
                state.menu = None;
                match picks.get(at).copied().flatten() {
                    Some(Pick::Sort(sort)) => state.sort(sort),
                    Some(Pick::Style(name)) => {
                        state.change(|settings| name.clone_into(&mut settings.look.list));
                    }
                    Some(Pick::Category(id)) => state.pick_category(id),
                    Some(Pick::Limit) => state.turn_limit(),
                    None => {}
                }
            },
            |state: &mut State, _: &mut Tx| state.menu = None,
        )
}

/// What the rail has beside the places, where the window has no room for it.
fn of_rail(state: &State, look: &Look) -> Vec<(Line, Option<Pick>)> {
    if rail::is_open(look) {
        return Vec::new();
    }
    let limit = state.core.settings.as_ref().map(|own| &own.downloads);
    let limit = limit.map(|own| {
        let line = Line::new("Limit the speed").checked(own.limited);
        let line = match own.limit {
            0 => line,
            limit => line.detail(state.units().speed(limit)),
        };
        (line, Some(Pick::Limit))
    });
    let categories = state.core.categories.iter().map(|own| {
        let line = Line::new(&*own.name)
            .sign(rail::sign_named(&own.sign))
            .checked(state.query.category == Some(own.id));
        (line, Some(Pick::Category(own.id)))
    });
    let head = [(Line::rule(), None), (Line::head("Categories"), None)];
    let between = limit.is_some().then(|| (Line::rule(), None));
    head.into_iter()
        .chain(categories)
        .chain(between)
        .chain(limit)
        .collect()
}

fn list(state: &State, look: &Look, cx: &Cx<State>) -> El {
    if state.list.shown().is_empty() {
        return nothing::in_hunt(state, look);
    }
    match state.style() {
        Style::Blades => blades::list(state),
        Style::Table => ledger::list(state, look, cx),
        Style::Grid => grid::list(state),
    }
}
