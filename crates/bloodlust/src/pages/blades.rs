//! The list as blades: one for each download, full of blood as far as it is.

use std::rc::Rc;

use bloodlust_art::widgets::{Button, beside, between, chosen, line, passed, uncut};
use bloodlust_art::{Blade, BladeState, Look, Sign, blade, mouth, seal, space, type_};
use bloodlust_link::protocol::{Category, Download, Id, Msg, Status};
use rune::{El, PointerPress, Tx};

use super::one_list;
use crate::app::State;
use crate::drag::{self, Way};
use crate::figures;
use crate::keys::Command;
use crate::list::{Filter, is_measured};
use crate::moves::Word;
use crate::rail::sign_named;
use crate::{commands, words};

pub(crate) fn state_of(status: Status) -> BladeState {
    match status {
        Status::Resting => BladeState::Resting,
        Status::Waiting => BladeState::Waiting,
        Status::Preparing | Status::Running => BladeState::Running,
        Status::Retrying => BladeState::Retrying,
        Status::Paused => BladeState::Paused,
        Status::Finishing => BladeState::Finishing,
        Status::Finished => BladeState::Finished,
        Status::Failed => BladeState::Failed,
    }
}

/// The sign of its category.
pub(super) fn sign_of(state: &State, download: &Download) -> Sign {
    let own = |category: &&Category| Some(category.id) == download.category;
    let category = state.core.categories.iter().find(own);
    sign_named(category.map_or("", |category| &category.sign))
}

pub(crate) fn list(state: &State) -> El {
    let look = state.look();
    let ids: Rc<[Id]> = state.list.shown().into();
    let keys = Rc::clone(&ids);
    let rows = rune::col()
        .w_full()
        .role("listbox")
        .label("Downloads")
        .growth(look.motion.rows())
        .virtual_rows(
            ids.len(),
            space::ROW,
            move |_: &State, at| {
                keys.get(at)
                    .map_or_else(String::new, |id| format!("row/{id}"))
                    .into()
            },
            move |state: &State, at| {
                let download = ids.get(at).and_then(|id| state.core.downloads.get(id));
                download.map_or_else(rune::el, |download| row(state, &state.look(), download))
            },
        );
    let all = rune::col().w_full().py(space::SNUG).child(rows);
    one_list(state, &look, "hunt/blades", all).scroll_edge_fade(space::ROOM)
}

/// One object: the hilt with the sign of the file, the steel over the whole width, and what there
/// is to say above and below it.
fn row(state: &State, look: &Look, download: &Download) -> El {
    let theme = &look.theme;
    let id = download.id;
    let own = state.moves.of(download, state.units());
    let on = state.selection.has(id);
    let status = words::status(download);

    let name = line(&*download.name, type_::NAME, theme.title)
        .help_when_truncated(&*download.name)
        .grow(1.0);
    let share = uncut("", type_::NAME, theme.ink).a11y_hidden();
    let share = own.percent.told(share);
    let above = beside(space::GAP)
        .child(name)
        .child(share)
        .children(action(look, download));

    let about = match &download.fault {
        Some(fault) => line(&*fault.title, type_::SECOND, theme.wound),
        None => line(status, type_::SECOND, theme.ink_soft),
    };
    let quiet = |word: &Word| word.told(uncut("", type_::SECOND, theme.ink_soft));
    let narrow = look.width < 560.0;
    let below = beside(space::WIDE)
        .a11y_hidden()
        .child(about.grow(1.0))
        .child(quiet(&own.speed))
        .children((!narrow).then(|| quiet(&own.left)))
        .children((!narrow).then(|| quiet(&own.amount)));

    let steel = blade(
        look,
        &format!("blade/{id}"),
        &format!("{}: {status}", download.name),
        Blade {
            state: state_of(download.status),
            share: &own.share,
            tide: &state.moves.tide,
            measured: is_measured(download),
            chosen: on,
            sign: Some(sign_of(state, download)),
        },
        space::HILT,
    );
    let start = Some(mouth(space::HILT) + space::SNUG);
    let line_high = (space::ROW - space::WIDE) * 0.5;
    let inside = rune::el()
        .w_full()
        .h_full()
        .child(
            rune::row()
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .items_center()
                .child(steel),
        )
        .child(above.pin(start, Some(0.0), Some(0.0), None).h(line_high))
        .child(below.pin(start, None, Some(0.0), Some(0.0)).h(line_high))
        .children(state.seals.on(id).map(|fresh| sealed(look, id, fresh)));
    let row = rune::el().w_full().h(space::ROW).px(space::GAP);
    let row = chosen(look, row, on).child(inside);
    let row = answers(row, state, download, status);
    let row = drag::beside(row, state, look, id, Way::Down, space::ROW);
    let row = rune::el().w_full().child(row).child(between(look));
    look.motion.row(passed(look, row, state.passing.has(id)))
}

/// The seal on the hilt of one that has just come to a good end.
fn sealed(look: &Look, id: Id, fresh: bool) -> El {
    const HIGH: f32 = 56.0;
    let aside = (space::HILT - HIGH) * 0.5;
    seal(look, &format!("seal/{id}"), HIGH, fresh)
        .absolute(aside, (space::ROW - HIGH) * 0.5)
        .transition(look.motion.fade())
}

/// What every row and cell of a list does. It says by itself what a screen reader has to know, so
/// what else is written in it can be hidden there: figures that run would be read out for ever.
pub(super) fn answers(el: El, state: &State, download: &Download, told: &str) -> El {
    let id = download.id;
    drag::source(el, id)
        .role("option")
        .label(spoken(state, download, told))
        .a11y_selected(state.selection.has(id))
        .focusable(true)
        .on_key(commands::of_row)
        .on_press(move |state: &mut State, tx: &mut Tx| state.press(id, tx))
        .on_double_press(|state: &mut State, tx: &mut Tx| state.run(Command::Open, tx))
        .on_secondary_press(move |state: &mut State, at: PointerPress, _: &mut Tx| {
            state.choose_for_menu(id, [at.x, at.y]);
        })
}

/// All of a row in words. `told` is what goes on with it.
fn spoken(state: &State, download: &Download, told: &str) -> String {
    let told = download.fault.as_ref().map_or(told, |fault| &fault.title);
    let units = state.units();
    let done = units.size(download.done);
    let much = match download.size {
        Some(size) if download.status == Status::Finished => units.size(size),
        Some(size) => {
            let share = figures::percent(figures::share(download.done, size));
            format!("{share} of {}", units.size(size))
        }
        None => done,
    };
    format!("{}, {told}, {much}", download.name)
}

/// The one thing to do with it now.
pub(super) fn action(look: &Look, download: &Download) -> Option<El> {
    let id = download.id;
    let ids = vec![id];
    let (sign, label, message) = match Filter::of(download.status) {
        Filter::Running | Filter::Waiting => (Sign::Pause, "Pause", Msg::Pause { ids }),
        Filter::Failed => (Sign::Retry, "Try again", Msg::Resume { ids }),
        Filter::Paused => (Sign::Play, "Resume", Msg::Resume { ids }),
        Filter::Finished | Filter::All => return None,
    };
    let button = Button::sign(look, format!("act/{id}"), sign, label);
    let button = button.on_press(move |state: &mut State| state.send(message.clone()));
    // The words beside it take its place when it goes, so it cannot fade.
    Some(look.motion.cell(button))
}
