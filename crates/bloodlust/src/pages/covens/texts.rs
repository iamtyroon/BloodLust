//! What is written in the fields of the open queue.
//!
//! A text goes to the core when its field is left or Return is pressed, not with every letter: a
//! limit of 2 on the way to 25 would slow everything down.

use bloodlust_link::protocol::Queue;
use rune::TextEdit;

use super::hours;
use crate::figures::{Units, clock};

#[derive(Clone, Debug, Default)]
pub(crate) struct Texts {
    pub(super) name: TextEdit,
    /// Empty for none.
    pub(super) limit: TextEdit,
    pub(super) from: TextEdit,
    /// Empty when a person stops it.
    pub(super) until: TextEdit,
}

/// The field that says something that cannot be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Wrong {
    Limit,
    From,
    Until,
}

impl Wrong {
    pub(super) fn words(self) -> &'static str {
        match self {
            Self::Limit => "Enter a limit like 2 MB/s, or leave it empty.",
            Self::From => "Enter a time like 21:00.",
            Self::Until => "Enter a time like 06:00, or leave it empty to stop it yourself.",
        }
    }
}

impl Texts {
    pub(super) fn of(own: &Queue, units: Units) -> Self {
        let limit = if own.limit == 0 {
            String::new()
        } else {
            units.speed(own.limit)
        };
        Self {
            name: TextEdit::new(&own.name),
            limit: TextEdit::new(limit),
            from: TextEdit::new(clock(own.schedule.from)),
            until: TextEdit::new(own.schedule.until.map_or_else(String::new, clock)),
        }
    }

    /// Puts whatever is new and can be into `own`, and says what cannot.
    pub(super) fn read_into(&self, own: &mut Queue, units: Units) -> Vec<Wrong> {
        let before = Self::of(own, units);
        let mut wrong = Vec::new();
        let new = |now: &TextEdit, before: &TextEdit| {
            let text = now.text.trim();
            (text != before.text.trim()).then(|| text.to_owned())
        };
        // Without a name it keeps the one it had.
        if let Some(name) = new(&self.name, &before.name).filter(|name| !name.is_empty()) {
            own.name = name;
        }
        // A limit is written with few figures, so one that was not touched is not read.
        if let Some(text) = new(&self.limit, &before.limit) {
            let limit = if text.is_empty() {
                Some(0)
            } else {
                units.read(&text)
            };
            match limit {
                Some(limit) => own.limit = limit,
                None => wrong.push(Wrong::Limit),
            }
        }
        if let Some(text) = new(&self.from, &before.from) {
            match hours::read(&text) {
                Some(from) => own.schedule.from = from,
                None => wrong.push(Wrong::From),
            }
        }
        if let Some(text) = new(&self.until, &before.until) {
            match hours::read(&text) {
                None if !text.is_empty() => wrong.push(Wrong::Until),
                until => own.schedule.until = until,
            }
        }
        wrong
    }

    /// Writes everything as `own` says it, but leaves what is wrong to be put right.
    pub(super) fn tidy(&mut self, own: &Queue, wrong: &[Wrong], units: Units) {
        let new = Self::of(own, units);
        for (own, new, may_be) in [
            (&mut self.name, new.name, None),
            (&mut self.limit, new.limit, Some(Wrong::Limit)),
            (&mut self.from, new.from, Some(Wrong::From)),
            (&mut self.until, new.until, Some(Wrong::Until)),
        ] {
            let stays = may_be.is_some_and(|may_be| wrong.contains(&may_be));
            if !stays {
                put(own, &new);
            }
        }
    }

    /// The core changed the queue from `old` to `new`. What it did not touch stays as it is being
    /// written.
    pub(super) fn follow(&mut self, old: &Queue, new: &Queue, units: Units) {
        let (old, new) = (Self::of(old, units), Self::of(new, units));
        for (own, old, new) in [
            (&mut self.name, old.name, new.name),
            (&mut self.limit, old.limit, new.limit),
            (&mut self.from, old.from, new.from),
            (&mut self.until, old.until, new.until),
        ] {
            if old.text != new.text {
                put(own, &new);
            }
        }
    }
}

/// Whoever is in the field stays in it.
fn put(own: &mut TextEdit, new: &TextEdit) {
    if own.text != new.text {
        own.replace_text(&*new.text);
    }
}

#[cfg(test)]
mod tests {
    use bloodlust_link::protocol::Schedule;

    use super::*;

    const UNITS: Units = Units {
        decimal: true,
        bits: false,
    };

    fn own() -> Queue {
        Queue {
            id: 3,
            name: "Night".to_owned(),
            at_once: 2,
            limit: 2_512_345,
            schedule: Schedule {
                on: true,
                days: [true; 7],
                from: 1260,
                until: Some(360),
            },
            ..Queue::default()
        }
    }

    #[test]
    fn what_was_not_touched_changes_nothing() {
        for queue in [own(), Queue::default()] {
            let mut read = queue.clone();
            assert_eq!(Texts::of(&queue, UNITS).read_into(&mut read, UNITS), []);
            assert_eq!(read, queue);
        }
    }

    #[test]
    fn every_field_is_read() {
        let texts = Texts {
            name: TextEdit::new(" Dusk "),
            limit: TextEdit::new("800k"),
            from: TextEdit::new("20"),
            until: TextEdit::new(""),
        };
        let mut read = own();
        assert_eq!(texts.read_into(&mut read, UNITS), []);
        assert_eq!(read.name, "Dusk");
        assert_eq!(read.limit, 800_000);
        assert_eq!((read.schedule.from, read.schedule.until), (1200, None));
    }

    #[test]
    fn what_cannot_be_is_said_and_the_rest_is_kept() {
        let texts = Texts {
            name: TextEdit::new("  "),
            limit: TextEdit::new("fast"),
            from: TextEdit::new("dusk"),
            until: TextEdit::new("7"),
        };
        let mut read = own();
        let wrong = texts.read_into(&mut read, UNITS);
        assert_eq!(wrong, [Wrong::Limit, Wrong::From]);
        let mut wanted = own();
        wanted.schedule.until = Some(420);
        assert_eq!(read, wanted);
    }

    #[test]
    fn an_answer_does_not_disturb_whoever_types() {
        let mut texts = Texts::of(&own(), UNITS);
        texts.name = TextEdit::new("Midni");
        let mut new = own();
        new.limit = 0;
        texts.follow(&own(), &new, UNITS);
        assert_eq!((&*texts.name.text, &*texts.limit.text), ("Midni", ""));
    }
}
