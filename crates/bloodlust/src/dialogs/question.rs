//! Questions before something that cannot be taken back.

use bloodlust_art::widgets::{Button, Dialog, below, line, words};
use bloodlust_art::{Look, space, type_};
use bloodlust_link::protocol::{Id, Msg};
use rune::{El, Tx};

use super::close;
use crate::app::State;
use crate::figures;
use crate::list::Filter;

/// Names that are written out before the rest is only counted.
const NAMES: usize = 4;

pub(super) fn remove_files(state: &State, look: &Look, ids: &[Id]) -> El {
    let theme = &look.theme;
    let title = match ids.len() {
        1 => "Remove it with its file?".to_owned(),
        many => format!(
            "Remove {} downloads with their files?",
            figures::grouped(many)
        ),
    };
    let known = ids.iter().filter_map(|id| state.core.downloads.get(id));
    let names = known.take(NAMES).map(|download| {
        let name = line(&*download.name, type_::BODY, theme.ink);
        name.help_when_truncated(&*download.name)
            .key(download.id.to_string())
    });
    let more = ids.len().checked_sub(NAMES).filter(|more| *more > 0);
    let more = more.map(|more| {
        line(
            format!("and {} more", figures::grouped(more)),
            type_::BODY,
            theme.ink_soft,
        )
        .key("more")
    });
    let hint = "The files go to the trash of your system, where you can still get them.";
    let body = below(space::GAP)
        .child(below(space::TIGHT).children(names).children(more))
        .child(words(hint, type_::SECOND, theme.ink_soft));
    let ids = ids.to_vec();
    let remove = Button::danger(look, "ask/remove", "Remove").on_press(move |state: &mut State| {
        state.send(Msg::Remove {
            ids: ids.clone(),
            files: true,
        });
        close(state);
    });
    Dialog::new(look, "ask", title)
        .body(body)
        .foot([cancel(look).autofocus(), remove])
        .el(|state: &mut State, _: &mut Tx| close(state))
}

pub(super) fn remove_queue(state: &State, look: &Look, id: Id) -> El {
    let queue = state.core.queues.iter().find(|queue| queue.id == id);
    let own = Loss {
        title: "Remove this queue?",
        name: queue.map_or("", |queue| &*queue.name),
        hint: "Its schedule and rules will be lost. Its downloads stay in the list.",
        act: "Remove",
    };
    own.el(look, move || Msg::RemoveQueue { id })
}

pub(super) fn remove_category(state: &State, look: &Look, id: Id) -> El {
    let category = state.core.categories.iter().find(|own| own.id == id);
    let own = Loss {
        title: "Remove this category?",
        name: category.map_or("", |category| &*category.name),
        hint: "Its rules will be lost. Its downloads and its folder stay.",
        act: "Remove",
    };
    own.el(look, move || Msg::RemoveCategory { id })
}

pub(super) fn remove_site(state: &State, look: &Look, id: Id) -> El {
    let site = state.core.sites.iter().find(|site| site.id == id);
    let own = Loss {
        title: "Remove this site?",
        name: site.map_or("", |site| &*site.host),
        hint: "Its login and its rules will be lost.",
        act: "Remove",
    };
    own.el(look, move || Msg::RemoveSite { id })
}

pub(super) fn reset_categories(look: &Look) -> El {
    let own = Loss {
        title: "Restore the default categories?",
        name: "",
        hint: "Your own will be lost. Downloads and folders stay.",
        act: "Restore",
    };
    own.el(look, || Msg::ResetCategories)
}

/// A question about something that the person has made.
struct Loss<'a> {
    title: &'a str,
    name: &'a str,
    hint: &'a str,
    act: &'a str,
}

impl Loss<'_> {
    fn el(self, look: &Look, msg: impl Fn() -> Msg + 'static) -> El {
        let theme = &look.theme;
        let act =
            Button::danger(look, "ask/remove", self.act).on_press(move |state: &mut State| {
                state.send(msg());
                close(state);
            });
        let name = (!self.name.is_empty())
            .then(|| line(self.name, type_::NAME, theme.ink).help_when_truncated(self.name));
        Dialog::new(look, "ask", self.title)
            .body(below(space::SNUG).children(name).child(words(
                self.hint,
                type_::SECOND,
                theme.ink_soft,
            )))
            .foot([cancel(look).autofocus(), act])
            .el(|state: &mut State, _: &mut Tx| close(state))
    }
}

pub(super) fn quit(state: &State, look: &Look) -> El {
    let theme = &look.theme;
    let running = state.list.total().of(Filter::Running);
    let many = figures::count(running, "download is running", "downloads are running");
    let (what, hint) = match running {
        // The last one has ended since the question came.
        0 => ("Nothing is running any more.".to_owned(), ""),
        1 => (
            format!("{many}."),
            "It picks up where it left off when you start BloodLust again.",
        ),
        _ => (
            format!("{many}."),
            "They pick up where they left off when you start BloodLust again.",
        ),
    };
    let quit = Button::main(look, "ask/quit", "Quit").on_press(|state: &mut State, tx: &mut Tx| {
        close(state);
        tx.quit();
    });
    let stay = state.is_in_tray().then(|| {
        Button::plain(look, "ask/tray", "Keep in the tray").on_press(
            |state: &mut State, tx: &mut Tx| {
                close(state);
                tx.close_window();
            },
        )
    });
    let answers = [cancel(look)].into_iter().chain(stay);
    Dialog::new(look, "ask", "Quit BloodLust?")
        .body(
            below(space::SNUG)
                .child(words(what, type_::BODY, theme.ink))
                .child(words(hint, type_::SECOND, theme.ink_soft)),
        )
        .foot(answers.chain([quit.autofocus()]))
        .el(|state: &mut State, _: &mut Tx| close(state))
}

fn cancel(look: &Look) -> El {
    Button::quiet(look, "ask/cancel", "Cancel").on_press(close)
}
