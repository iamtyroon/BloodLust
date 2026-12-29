//! The Covens: the queues, what is in them, and when they run.

mod hours;
mod texts;

use std::sync::Arc;

use bloodlust_art::widgets::{
    Button, Field, Line, Segment, backed, below, beside, chosen, days, heading, line, page_head,
    pennant, rod, scrolling, select, setting, stepper, switch, tabs, uncut, words as many_words,
};
use bloodlust_art::{Breadth, Look, Sign, dial, space, type_};
use bloodlust_link::protocol::{After, Id, Msg, Queue, Schedule};
use rune::{El, TextEdit, Tx};

use super::blades;
use super::nothing::nothing;
use crate::app::{self, Page, State};
use crate::dialogs::Ask;
use crate::figures::{self, Units, clock};
use crate::list::Filter;
use crate::{menu, words};
use texts::{Texts, Wrong};

const MOST_AT_ONCE: u32 = 50;
const AFTER: &str = "covens/after";
/// The field for the name of a queue that has just been made.
const FRESH_NAME: &str = "covens/fresh/name";
/// What can happen when a queue is done.
const AFTERS: [(After, &str); 4] = [
    (After::Nothing, "Nothing"),
    (After::Quit, "Quit BloodLust"),
    (After::Sleep, "Sleep"),
    (After::ShutDown, "Shut down"),
];
/// How large the dial is, how wide a queue on the rod, and how wide what is chosen beside a name.
const DIAL: f32 = 256.0;
const FLAG: f32 = 136.0;
/// The rod with one pennant that stands for all of them while there are none.
const ALONE: f32 = 260.0;
const CHOICE: f32 = 176.0;
/// Two columns of rules stand beside each other where there is room for both.
const RULES: f32 = 300.0;
/// A window lower than this scrolls as a whole, so that what is under the queues keeps some room.
const LOW: f32 = 560.0;
const LEAST: f32 = 320.0;

/// What the page knows by itself.
#[derive(Debug, Default)]
pub(crate) struct Covens {
    open: Option<Id>,
    texts: Texts,
    /// The next queue that is new was made here.
    making: bool,
    /// The open queue was made here a moment ago, and its name is what is written first.
    fresh: bool,
    /// Where there is no room for both: its rules, and not what is in it.
    rules: bool,
}

impl Covens {
    pub(crate) fn open(&self) -> Option<Id> {
        self.open
    }

    /// Whether what is in the open queue is on the screen, and not only its rules.
    pub(crate) fn shows_list(&self, look: &Look) -> bool {
        look.breadth() == Breadth::Wide || !self.rules
    }

    /// For the scenes, as if somebody had pressed the part and written in the fields.
    #[cfg(any(test, feature = "snap"))]
    pub(crate) fn show_rules(&mut self) {
        self.rules = true;
    }

    #[cfg(any(test, feature = "snap"))]
    pub(crate) fn write(&mut self, [name, limit, from, until]: [&str; 4]) {
        let [name, limit, from, until] = [name, limit, from, until].map(TextEdit::new);
        self.texts = Texts {
            name,
            limit,
            from,
            until,
        };
    }
}

impl State {
    fn queue(&self) -> Option<&Queue> {
        let open = self.covens.open?;
        self.core.queues.iter().find(|queue| queue.id == open)
    }

    /// The core has other queues now than `before`.
    pub(crate) fn queues_changed(&mut self, before: &[Queue]) {
        let units = self.units();
        let queues = Arc::clone(&self.core.queues);
        let is_new = |queue: &&Queue| before.iter().all(|old| old.id != queue.id);
        if self.covens.making
            && let Some(new) = queues.iter().find(is_new)
        {
            self.covens.making = false;
            self.show_queue(new.id);
            self.covens.fresh = true;
            self.covens.rules = true;
            let name = &mut self.covens.texts.name;
            name.set_selection(0, name.text.len());
            return;
        }
        let open = self.covens.open;
        let at = before.iter().position(|queue| Some(queue.id) == open);
        let old = at.and_then(|at| before.get(at));
        let new = queues.iter().find(|queue| Some(queue.id) == open);
        if let (Some(old), Some(new)) = (old, new) {
            self.covens.texts.follow(old, new, units);
            return;
        }
        // It is gone, so the one that has come to its place is next.
        let last = queues.len().saturating_sub(1);
        self.covens.open = None;
        match queues.get(at.unwrap_or(0).min(last)) {
            Some(next) => self.show_queue(next.id),
            None => self.ask_list(),
        }
    }

    fn show_queue(&mut self, id: Id) {
        self.keep_texts();
        self.covens.open = Some(id);
        self.covens.fresh = false;
        self.covens.texts = self
            .queue()
            .map_or_else(Texts::default, |queue| Texts::of(queue, self.units()));
        self.selection.clear();
        self.ask_list();
    }

    /// Changes the open queue. What is seen changes at once, and the core hears of it when that is
    /// `done`.
    fn change_queue(&mut self, change: impl FnOnce(&mut Queue), done: bool) {
        let units = self.units();
        let open = self.covens.open;
        let queues = Arc::make_mut(&mut self.core.queues);
        let Some(queue) = queues.iter_mut().find(|queue| Some(queue.id) == open) else {
            return;
        };
        let old = queue.clone();
        change(queue);
        self.covens.texts.follow(&old, queue, units);
        if done {
            let queue = queue.clone();
            self.send(Msg::SaveQueue(queue));
        }
    }

    /// Takes what is written in the fields. What cannot be stays there to be put right.
    pub(crate) fn keep_texts(&mut self) {
        let units = self.units();
        let Some(mut queue) = self.queue().cloned() else {
            return;
        };
        let wrong = self.covens.texts.read_into(&mut queue, units);
        if self.queue() != Some(&queue) {
            let new = queue.clone();
            self.change_queue(|queue| *queue = new, true);
        }
        self.covens.texts.tidy(&queue, &wrong, units);
    }

    /// Numbers were written `before` in another way. Read in the new one, a limit that nobody has
    /// touched would be another limit.
    pub(crate) fn rewrite_texts(&mut self, before: Units) {
        let units = self.units();
        if units != before
            && let Some(queue) = self.queue().cloned()
        {
            self.covens.texts.tidy(&queue, &[], units);
        }
    }

    fn make_queue(&mut self, tx: &mut Tx) {
        tx.focus_when_shown(FRESH_NAME, true);
        let settings = self.core.settings.as_ref();
        self.covens.making = true;
        self.send(Msg::SaveQueue(Queue {
            name: "New queue".to_owned(),
            at_once: settings.map_or(1, |settings| settings.downloads.at_once),
            schedule: Schedule {
                on: false,
                days: [true; 7],
                from: 23 * 60,
                until: Some(7 * 60),
            },
            ..Queue::default()
        }));
    }
}

pub(crate) fn view(state: &State, look: &Look) -> El {
    let narrow = look.breadth() == Breadth::Narrow;
    let [name, plain] = words::place(Page::Covens, state.plain());
    let new = |label| {
        Button::plain(look, "covens/new", label)
            .with(Sign::Plus)
            .on_press(State::make_queue)
    };
    let page = super::page(look);
    let Some(queue) = state.queue() else {
        let action = Button::main(look, "covens/new", "New queue").on_press(State::make_queue);
        let page = page.child(page_head(look, name, plain, []));
        let alone = rune::row()
            .w_full()
            .justify_center()
            .child(pennant(look, Sign::Coven, false));
        let none = nothing(
            look,
            rune::el().w(ALONE).child(rod(look, alone)),
            "No coven has gathered",
            "A queue runs its downloads a few at a time, by night if you like, and can send the \
             computer to sleep when it is done.",
            Some(action),
        );
        return with_body(look, page, none);
    };
    let head = page_head(
        look,
        name,
        plain,
        [new(if narrow { "New" } else { "New queue" })],
    );
    let page = page
        .child(head.key("covens/head"))
        .child(hanging(state, look, queue.id));
    let (page, body) = if look.breadth() == Breadth::Wide {
        let main = below(space::SNUG)
            .grow(1.0)
            .min_w(0.0)
            .h_full()
            .child(standing(state, look, queue))
            .child(content(state, look, queue));
        let panel = backed(look, rune::col().w(space::DETAIL).h_full().shrink_by(0.0))
            .padding(space::PANEL)
            .child(rules(state, look, queue));
        let both = rune::row().key("covens/both").w_full().gap(space::WIDE);
        (page, both.child(main).child(panel))
    } else {
        let page = page
            .child(standing(state, look, queue))
            .child(parts(state, look, queue));
        let body = if state.covens.shows_list(look) {
            content(state, look, queue)
        } else {
            rules(state, look, queue)
        };
        (page, body)
    };
    with_body(look, page, body)
}

fn with_body(look: &Look, page: El, body: El) -> El {
    if look.height < LOW {
        let body = body.grow(0.0).shrink_by(0.0).flex_basis(LEAST);
        scrolling(page.child(body).key("covens/low"))
    } else {
        page.child(body.grow(1.0).min_h(0.0))
    }
}

/// Where there is one column: what is in the queue, or its rules.
fn parts(state: &State, look: &Look, queue: &Queue) -> El {
    let many = state.list.in_queue(queue.id).of(Filter::All);
    let downloads = figures::beside("Downloads", many);
    let parts = tabs(
        look,
        "covens/part",
        "What is shown of the queue",
        &[
            Segment::words(&downloads),
            Segment::words("Hours and rules"),
        ],
        usize::from(state.covens.rules),
        |state: &mut State, at, _: &mut Tx| {
            state.selection.clear();
            state.covens.rules = at == 1;
        },
    );
    rune::row()
        .key("covens/parts")
        .w_full()
        .shrink_by(0.0)
        .child(parts)
}

/// All queues beside each other on their rod, one of which is open.
fn hanging(state: &State, look: &Look, open: Id) -> El {
    let theme = &look.theme;
    let flags = state.core.queues.iter().map(|queue| {
        let id = queue.id;
        let on = id == open;
        let own = if queue.schedule.on {
            Sign::Moon
        } else {
            Sign::Coven
        };
        let left = state.list.in_queue(id).left();
        let what = if queue.running { "running" } else { "stopped" };
        let ink = if on { theme.title } else { theme.ink_soft };
        let name = rune::row().w_full().h(space::LINE).px(space::GAP).center();
        let name = chosen(look, name, on)
            .child(line(&*queue.name, type_::NAME, ink).help_when_truncated(&*queue.name));
        rune::col()
            .key(format!("coven/{id}"))
            .w(FLAG)
            .shrink_by(0.0)
            .items_center()
            .gap(space::TIGHT)
            .role("tab")
            .label(format!("{}, {what}, {left} left", queue.name))
            .checked(on)
            .focusable(true)
            .focus_selected(on)
            .on_press(move |state: &mut State| {
                if state.covens.open != Some(id) {
                    state.show_queue(id);
                }
            })
            .child(pennant(look, own, queue.running))
            .child(name)
    });
    let row = rune::row()
        .key("covens/rod")
        .w_full()
        .gap(space::TIGHT)
        .scroll_x()
        .scroll_edge_fade(space::ROOM)
        .role("tablist")
        .label("Queues")
        .focus_group()
        .children(flags);
    rod(look, row).key("covens/hanging").shrink_by(0.0)
}

/// What the open queue does now, and the button that starts or stops it.
fn standing(state: &State, look: &Look, queue: &Queue) -> El {
    let theme = &look.theme;
    let id = queue.id;
    let counts = state.list.in_queue(id);
    let parts = [
        (counts.of(Filter::Running), "running"),
        (counts.of(Filter::Waiting), "waiting"),
        (counts.of(Filter::Failed), "failed"),
    ];
    let mut now: Vec<String> = parts
        .into_iter()
        .filter(|(many, _)| *many > 0)
        .map(|(many, what)| format!("{} {what}", figures::grouped(many)))
        .collect();
    if !queue.running {
        now.insert(0, "Stopped".to_owned());
    } else if now.is_empty() {
        now.push("Nothing left to do".to_owned());
    }
    let hours = hours::said(&queue.schedule);
    let told = below(space::HAIR)
        .child(line(now.join(", "), type_::HEADING, theme.title))
        .child(line(&*hours, type_::SECOND, theme.ink_soft).help_when_truncated(&*hours));
    let told = menu::bar(state, look).unwrap_or(told);
    let button = if queue.running {
        Button::second(look, "covens/turn", "Stop")
            .with(Sign::Pause)
            .on_press(move |state: &mut State| state.send(Msg::StopQueue { id }))
    } else {
        Button::main(look, "covens/turn", "Start")
            .with(Sign::Play)
            .on_press(move |state: &mut State| state.send(Msg::StartQueue { id }))
    };
    beside(space::WIDE)
        .w_full()
        .key("covens/standing")
        .min_h(space::ROW - space::ROOM)
        .shrink_by(0.0)
        .child(rune::row().grow(1.0).min_w(0.0).child(told))
        .child(button.shrink_by(0.0))
}

fn content(state: &State, look: &Look, queue: &Queue) -> El {
    if state.list.in_queue(queue.id).of(Filter::All) == 0 {
        return nothing(
            look,
            Sign::Coven,
            "Nothing is in this queue",
            "Choose it when you add links, or right-click a download and move it here.",
            None,
        );
    }
    blades::list(state)
}

fn rules(state: &State, look: &Look, queue: &Queue) -> El {
    let units = state.units();
    let rules = Rules {
        state,
        look,
        queue,
        wrong: state.covens.texts.read_into(&mut queue.clone(), units),
    };
    let part = || below(space::GAP).grow(1.0).flex_basis(0.0).min_w(RULES);
    let both = rune::row()
        .w_full()
        .flex_wrap()
        .gap(space::ROOM)
        .child(part().children(rules.when()))
        .child(part().children(rules.how()));
    let both = scrolling(rune::col().key("covens/rules/all").w_full().child(both))
        .grow(1.0)
        .scroll_edge_fade(space::ROOM);
    below(space::GAP)
        .key("covens/rules")
        .grow(1.0)
        .min_h(0.0)
        .child(rules.name())
        .child(both)
}

/// The open queue, and what is wrong in its fields.
struct Rules<'a> {
    state: &'a State,
    look: &'a Look,
    queue: &'a Queue,
    wrong: Vec<Wrong>,
}

impl Rules<'_> {
    /// The hours of the queue: the dial, the days, and the times to the minute.
    fn when(&self) -> Vec<El> {
        let Self { look, queue, .. } = *self;
        let theme = &look.theme;
        let schedule = &queue.schedule;
        let hint = "Starts and stops the queue by itself.";
        let on = switch(look, "covens/clock", "On a schedule", schedule.on).on_press(
            |state: &mut State| {
                state.change_queue(|queue| queue.schedule.on = !queue.schedule.on, true);
            },
        );
        let night = dial(
            look,
            "covens/dial",
            "When it runs",
            schedule.on.then(|| hours::hands(schedule)),
            DIAL,
            |state: &mut State, now, done, _: &mut Tx| {
                state.change_queue(|queue| hours::turn(&mut queue.schedule, now), done);
            },
        );
        let [first, second] = match (schedule.on, schedule.until) {
            (false, _) => ["Off".to_owned(), String::new()],
            (true, None) => [clock(schedule.from), "until you stop it".to_owned()],
            (true, Some(until)) => [clock(schedule.from), format!("to {}", clock(until))],
        };
        let middle = rune::col()
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .center()
            .inert()
            .child(uncut(first, type_::NUMBER, theme.title))
            .children((!second.is_empty()).then(|| uncut(second, type_::BODY, theme.ink_soft)));
        let night = rune::el().child(night).child(middle);
        let week = days(
            look,
            "covens/days",
            hours::DAYS,
            schedule.days,
            |state: &mut State, at, _: &mut Tx| {
                state.change_queue(
                    |queue| {
                        if let Some(day) = queue.schedule.days.get_mut(at) {
                            *day = !*day;
                        }
                    },
                    true,
                );
            },
        );
        let middle = |el| rune::row().w_full().justify_center().child(el);
        let time = |name: &str, key: &str, wrong, of| {
            let field = self.text(key, name, Some(wrong), of);
            below(space::TIGHT)
                .grow(1.0)
                .flex_basis(0.0)
                .child(uncut(name, type_::SECOND, theme.ink_soft))
                .child(field)
        };
        let times = beside(space::GAP)
            .w_full()
            .child(time("From", "from", Wrong::From, |texts| &mut texts.from))
            .child(time("Until", "until", Wrong::Until, |texts| {
                &mut texts.until
            }));
        let mut all = vec![
            heading(look, "Hours"),
            setting(look, "On a schedule", hint, on),
            middle(night),
        ];
        // Days and times mean nothing to a queue that waits for a person.
        if schedule.on {
            all.extend([middle(week), times]);
        }
        all.extend(self.said(|wrong| wrong != Wrong::Limit));
        all
    }

    fn name(&self) -> El {
        let name = self.text("name", "Name", None, |texts| &mut texts.name);
        beside(space::GAP)
            .w_full()
            .shrink_by(0.0)
            .child(uncut("Name", type_::LABEL, self.look.theme.ink))
            .child(name.grow(1.0))
    }

    /// How much of it runs at once, how fast, and what comes after.
    fn how(&self) -> Vec<El> {
        let Self { look, queue, .. } = *self;
        let id = queue.id;
        let at_once = stepper(
            look,
            "covens/at-once",
            "Downloads at once",
            queue.at_once,
            &queue.at_once.to_string(),
            [1, MOST_AT_ONCE],
            |state: &mut State, many, _: &mut Tx| {
                state.change_queue(|queue| queue.at_once = many, true);
            },
        );
        let limit = self.text("limit", "Speed limit", Some(Wrong::Limit), |texts| {
            &mut texts.limit
        });
        let stops = switch(
            look,
            "covens/stops",
            "Stop when it is done",
            queue.stop_when_empty,
        )
        .on_press(|state: &mut State| {
            state.change_queue(|queue| queue.stop_when_empty = !queue.stop_when_empty, true);
        });
        let remove = Button::quiet(look, "covens/remove", "Remove this queue")
            .with(Sign::Trash)
            .on_press(move |state: &mut State| state.ask = Some(Ask::RemoveQueue(id)));
        let mut all = vec![
            heading(look, "Rules"),
            setting(look, "Downloads at once", "For this queue alone.", at_once),
            setting(look, "Speed limit", "For the whole queue.", limit.w(CHOICE)),
        ];
        all.extend(self.said(|wrong| wrong == Wrong::Limit));
        all.extend([
            setting(
                look,
                "Stop when it is done",
                "Otherwise it waits for new downloads.",
                stops,
            )
            .key("stops"),
            setting(
                look,
                "When it is done",
                "You get a minute to cancel.",
                self.after(),
            )
            .key("after"),
            rune::row()
                .key("remove")
                .w_full()
                .justify_center()
                .child(remove),
        ]);
        all
    }

    /// The first of these that is wrong, and what would be right.
    fn said(&self, of: fn(Wrong) -> bool) -> Option<El> {
        let wrong = self.wrong.iter().copied().find(|wrong| of(*wrong))?;
        let ink = self.look.theme.wound;
        Some(many_words(wrong.words(), type_::SECOND, ink))
    }

    /// One of the fields of the open queue.
    fn text(
        &self,
        key: &str,
        label: &str,
        may_be: Option<Wrong>,
        of: fn(&mut Texts) -> &mut TextEdit,
    ) -> El {
        let Self {
            state, look, queue, ..
        } = *self;
        let texts = &state.covens.texts;
        let now = match may_be {
            None => &texts.name,
            Some(Wrong::Limit) => &texts.limit,
            Some(Wrong::From) => &texts.from,
            Some(Wrong::Until) => &texts.until,
        };
        // Each queue has fields of its own, so that the name of a new one can be waited for.
        let key = if state.covens.fresh {
            format!("covens/fresh/{key}")
        } else {
            format!("covens/{}/{key}", queue.id)
        };
        Field::new(look, key, now, label)
            .invalid(may_be.is_some_and(|may_be| self.wrong.contains(&may_be)))
            .placeholder(match may_be {
                Some(Wrong::Limit) => "None",
                Some(Wrong::Until) => "You stop it",
                _ => "",
            })
            .el(|input| {
                input
                    .on_edit(move |state: &mut State| of(&mut state.covens.texts))
                    .on_submit(|state: &mut State, _: &mut Tx| state.keep_texts())
                    .on_focus_change(|state: &mut State, focused, _: &mut Tx| {
                        if !focused {
                            state.keep_texts();
                        }
                    })
            })
    }

    fn after(&self) -> El {
        let Self {
            state, look, queue, ..
        } = *self;
        let shown = AFTERS.iter().find(|(after, _)| *after == queue.after);
        let open = state.menu == Some(app::Menu::QueueAfter);
        let slot = select(
            look,
            AFTER,
            "When it is done",
            shown.map_or("", |own| own.1),
            open,
        )
        .w(CHOICE)
        .on_press(menu::opens(app::Menu::QueueAfter, AFTER));
        let lines = AFTERS.map(|(after, words)| Line::new(words).checked(after == queue.after));
        let menu = open.then(|| {
            menu::under(state, look, AFTER, lines, |state, at| {
                if let Some((after, _)) = AFTERS.get(at) {
                    state.change_queue(|queue| queue.after = *after, true);
                }
            })
        });
        rune::el().child(slot).children(menu)
    }
}
