//! A field whose text the core has a say in.
//!
//! The core answers every change with what it made of it, and that answer is on its way while the
//! person types on. An answer to an older text must not put that text back.

use rune::TextEdit;

/// More than a person does before the core answers.
const REMEMBERED: usize = 64;

/// What the core has been told, from what it has answered last to the newest.
#[derive(Clone, Debug)]
pub(crate) struct Told<T>(Vec<T>);

impl<T> Default for Told<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T: PartialEq> Told<T> {
    pub(crate) fn say(&mut self, new: T) {
        if self.0.len() == REMEMBERED {
            self.0.remove(0);
        }
        self.0.push(new);
    }

    /// Whether this answers something that has changed again since.
    pub(crate) fn is_old(&mut self, answer: &T) -> bool {
        let Some(at) = self.0.iter().position(|told| told == answer) else {
            // Nobody has told it that: it is the core's own.
            self.0.clear();
            return false;
        };
        self.0.drain(..at);
        self.0.len() > 1
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Echo {
    pub(crate) edit: TextEdit,
    told: Told<String>,
}

impl Echo {
    pub(crate) fn new(text: &str) -> Self {
        Self {
            edit: TextEdit::new(text),
            told: Told(vec![text.to_owned()]),
        }
    }

    /// The person changed it. What to tell the core.
    pub(crate) fn typed(&mut self) -> String {
        self.told.say(self.edit.text.clone());
        self.edit.text.clone()
    }

    /// The core has this text now.
    pub(crate) fn heard(&mut self, text: &str) {
        if self.told.0.iter().any(|told| told == text) {
            self.told.is_old(&text.to_owned());
        } else {
            // Whoever is in the field stays in it.
            self.edit.replace_text(text);
            self.told = Told(vec![text.to_owned()]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(field: &mut Echo, text: &str) -> String {
        field.edit = TextEdit::new(text);
        field.typed()
    }

    #[test]
    fn late_answers_do_not_disturb_whoever_types() {
        let mut field = Echo::new("");
        let sent = ["h", "ht", "htt", "http"].map(|text| write(&mut field, text));
        for answer in &sent {
            field.heard(answer);
            assert_eq!(field.edit.text, "http");
        }
        // Back to a text from before, which is a new one.
        write(&mut field, "htt");
        field.heard("http");
        assert_eq!(field.edit.text, "htt");
        field.heard("htt");
        assert_eq!(field.edit.text, "htt");
    }

    #[test]
    fn what_the_core_says_by_itself_is_shown() {
        let mut field = Echo::new("https://a.example.org/1");
        field.heard("https://a.example.org/2");
        assert_eq!(field.edit.text, "https://a.example.org/2");
        // It keeps no name that a file cannot have.
        write(&mut field, "moon/light");
        field.heard("moon_light");
        assert_eq!(field.edit.text, "moon_light");
    }

    #[test]
    fn an_answer_that_never_comes_costs_no_memory() {
        let mut field = Echo::default();
        for turn in 0..10_000 {
            write(&mut field, &turn.to_string());
        }
        assert!(field.told.0.len() <= REMEMBERED);
        field.heard("9999");
        assert_eq!(field.edit.text, "9999");
    }
}
