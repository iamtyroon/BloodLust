//! What holds for one site: a login, and how it is to be treated.

use bloodlust_art::widgets::{Button, Dialog, Field, below, stepper};
use bloodlust_art::{Look, space};
use bloodlust_link::protocol::{Msg, Site};
use rune::{El, TextEdit, Tx};

use super::{Ask, MOST_CONNECTIONS, close, named, pair};
use crate::app::State;
use crate::figures::Units;

/// What is written in the dialog.
#[derive(Clone, Debug)]
pub(crate) struct Draft {
    /// As it was, or an empty one.
    own: Site,
    host: TextEdit,
    user: TextEdit,
    /// The core never says what it is, so an empty one means that it stays.
    password: TextEdit,
    limit: TextEdit,
    user_agent: TextEdit,
}

impl Draft {
    pub(crate) fn new(own: Site, units: Units) -> Self {
        Self {
            host: TextEdit::new(&own.host),
            user: TextEdit::new(&own.user),
            password: TextEdit::default(),
            limit: TextEdit::new(shown(own.limit, units)),
            user_agent: TextEdit::new(&own.user_agent),
            own,
        }
    }

    /// Bytes a second, or `None` when nobody can read it.
    fn limit(&self, units: Units) -> Option<u64> {
        match self.limit.text.trim() {
            // What is shown is rounded.
            text if text == shown(self.own.limit, units) => Some(self.own.limit),
            "" => Some(0),
            text => units.read(text),
        }
    }

    fn read(&self, units: Units) -> Option<Site> {
        let host = self.host.text.trim();
        let user = self.user.text.trim();
        let password = &self.password.text;
        let limit = self.limit(units)?;
        (!host.is_empty()).then(|| Site {
            host: host.to_owned(),
            limit,
            user: user.to_owned(),
            password: password.clone(),
            has_password: !user.is_empty() && (self.own.has_password || !password.is_empty()),
            user_agent: self.user_agent.text.trim().to_owned(),
            ..self.own.clone()
        })
    }
}

/// A limit as it stands in the field.
fn shown(limit: u64, units: Units) -> String {
    match limit {
        0 => String::new(),
        limit => units.speed(limit),
    }
}

fn save(state: &mut State) {
    let units = state.units();
    let Some(Ask::Site(draft)) = &state.ask else {
        return;
    };
    if let Some(site) = draft.read(units) {
        state.send(Msg::SaveSite(site));
        close(state);
    }
}

fn hang(input: El, of: fn(&mut Draft) -> &mut TextEdit) -> El {
    input
        .on_edit_opt(move |state: &mut State| match &mut state.ask {
            Some(Ask::Site(draft)) => Some(of(draft)),
            _ => None,
        })
        .on_submit(|state: &mut State, _: &mut Tx| save(state))
}

fn connections(look: &Look, now: u32) -> El {
    let shown = match now {
        0 => "Default".to_owned(),
        own => own.to_string(),
    };
    stepper(
        look,
        "site/connections",
        "Connections for one file",
        now,
        &shown,
        [0, MOST_CONNECTIONS],
        |state: &mut State, connections, _: &mut Tx| {
            if let Some(Ask::Site(draft)) = &mut state.ask {
                draft.own.connections = connections;
            }
        },
    )
}

pub(super) fn dialog(state: &State, look: &Look, draft: &Draft) -> El {
    let units = state.units();
    let host = Field::new(look, "site/host", &draft.host, "Site")
        .placeholder("example.org, with everything below it")
        .el(|input| hang(input, |draft| &mut draft.host).autofocus());
    let user = Field::new(look, "site/user", &draft.user, "User name")
        .placeholder("None")
        .el(|input| hang(input, |draft| &mut draft.user));
    let password = Field::new(look, "site/password", &draft.password, "Password")
        .placeholder(if draft.own.has_password {
            "Unchanged"
        } else {
            "None"
        })
        .secret()
        .el(|input| hang(input, |draft| &mut draft.password));
    let limit = Field::new(look, "site/limit", &draft.limit, "Speed limit")
        .placeholder("No limit, or e.g. 2 MB/s")
        .invalid(draft.limit(units).is_none())
        .el(|input| hang(input, |draft| &mut draft.limit));
    let agent = Field::new(look, "site/agent", &draft.user_agent, "User agent")
        .placeholder("As in Settings")
        .el(|input| hang(input, |draft| &mut draft.user_agent));
    let connections = connections(look, draft.own.connections);
    let body = below(space::GAP)
        .w_full()
        .child(named(look, "Site", host))
        .child(pair([
            named(look, "User name", user),
            named(look, "Password", password),
        ]))
        .child(pair([
            named(look, "Connections for one file", connections),
            named(look, "Speed limit", limit),
        ]))
        .child(named(look, "User agent", agent));
    let cancel = Button::quiet(look, "site/cancel", "Cancel").on_press(close);
    let save = Button::main(look, "site/save", "Save")
        .disabled(draft.read(units).is_none())
        .on_press(save);
    let title = if draft.own.id == 0 {
        "New site"
    } else {
        "Site"
    };
    Dialog::new(look, "site", title)
        .body(body)
        .foot([cancel, save])
        .el(|state: &mut State, _: &mut Tx| close(state))
}

#[cfg(test)]
mod tests {
    use super::*;

    const UNITS: Units = Units {
        decimal: true,
        bits: false,
    };

    fn own() -> Site {
        Site {
            id: 3,
            host: "files.example.org".to_owned(),
            connections: 2,
            limit: 1_500_000,
            user: "lucy".to_owned(),
            has_password: true,
            ..Site::default()
        }
    }

    #[test]
    fn what_is_not_touched_stays() {
        assert_eq!(Draft::new(own(), UNITS).read(UNITS), Some(own()));
    }

    #[test]
    fn without_a_user_there_is_no_password() {
        let mut draft = Draft::new(own(), UNITS);
        draft.user = TextEdit::default();
        let read = draft.read(UNITS).unwrap();
        assert!(!read.has_password);
    }

    #[test]
    fn a_site_needs_a_name_and_a_limit_that_can_be_read() {
        let mut draft = Draft::new(own(), UNITS);
        draft.limit = TextEdit::new("slow");
        assert_eq!(draft.read(UNITS), None);
        assert_eq!(Draft::new(Site::default(), UNITS).read(UNITS), None);
    }
}
