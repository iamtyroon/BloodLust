//! A category: what belongs to it, and where its files go.

use bloodlust_art::widgets::{Button, Dialog, Field, Segment, below, segments};
use bloodlust_art::{Look, space};
use bloodlust_link::protocol::{Category, Msg};
use rune::{El, TextEdit, Tx};

use super::{Ask, close, named};
use crate::app::State;
use crate::pages::sanctum::listed;
use crate::rail::sign_named;

/// The signs that a category can have: the name that the core keeps, and what it shows.
const SIGNS: [(&str, &str); 7] = [
    ("archive", "Box"),
    ("program", "Program"),
    ("film", "Film"),
    ("music", "Music"),
    ("picture", "Picture"),
    ("document", "Document"),
    ("disc", "Disc"),
];

/// What is written in the dialog.
#[derive(Clone, Debug)]
pub(crate) struct Draft {
    /// As it was, or an empty one.
    own: Category,
    name: TextEdit,
    folder: TextEdit,
    extensions: TextEdit,
    sites: TextEdit,
}

impl Draft {
    pub(crate) fn new(own: Category) -> Self {
        Self {
            name: TextEdit::new(&own.name),
            folder: TextEdit::new(&own.folder),
            extensions: TextEdit::new(own.extensions.join(" ")),
            sites: TextEdit::new(own.sites.join(" ")),
            own,
        }
    }

    /// `None` until it has a name.
    fn read(&self) -> Option<Category> {
        let name = self.name.text.trim();
        (!name.is_empty()).then(|| Category {
            name: name.to_owned(),
            folder: self.folder.text.trim().to_owned(),
            extensions: listed(&self.extensions.text),
            sites: listed(&self.sites.text),
            ..self.own.clone()
        })
    }
}

fn save(state: &mut State) {
    let Some(Ask::Category(draft)) = &state.ask else {
        return;
    };
    if let Some(category) = draft.read() {
        state.send(Msg::SaveCategory(category));
        close(state);
    }
}

type Of = fn(&mut Draft) -> &mut TextEdit;

/// A field with its name over it.
fn input(look: &Look, key: &str, name: &str, now: &TextEdit, hint: &str, of: Of) -> El {
    let field = Field::new(look, format!("category/{key}"), now, name)
        .placeholder(hint)
        .el(|input| {
            let input = if key == "name" {
                input.autofocus()
            } else {
                input
            };
            input
                .on_edit_opt(move |state: &mut State| match &mut state.ask {
                    Some(Ask::Category(draft)) => Some(of(draft)),
                    _ => None,
                })
                .on_submit(|state: &mut State, _: &mut Tx| save(state))
        });
    named(look, name, field)
}

fn signs(look: &Look, now: &str) -> El {
    let signs = SIGNS.map(|(name, words)| Segment::sign(sign_named(name), words));
    let at = SIGNS.iter().position(|(name, _)| *name == now);
    let choose = |state: &mut State, at: usize, _: &mut Tx| {
        if let (Some(Ask::Category(draft)), Some((name, _))) = (&mut state.ask, SIGNS.get(at)) {
            (*name).clone_into(&mut draft.own.sign);
        }
    };
    let at = at.unwrap_or_default();
    let signs = segments(look, "category/sign", "Icon", &signs, at, choose);
    named(look, "Icon", rune::row().child(signs))
}

pub(super) fn dialog(look: &Look, draft: &Draft) -> El {
    let body = below(space::GAP)
        .w_full()
        .child(input(look, "name", "Name", &draft.name, "", |draft| {
            &mut draft.name
        }))
        .child(signs(look, &draft.own.sign))
        .child(input(
            look,
            "extensions",
            "File extensions",
            &draft.extensions,
            "zip rar 7z",
            |draft| &mut draft.extensions,
        ))
        .child(input(
            look,
            "folder",
            "Folder, inside the download folder",
            &draft.folder,
            "The download folder itself",
            |draft| &mut draft.folder,
        ))
        .child(input(
            look,
            "sites",
            "Only from these sites",
            &draft.sites,
            "All sites",
            |draft| &mut draft.sites,
        ));
    let cancel = Button::quiet(look, "category/cancel", "Cancel").on_press(close);
    let save = Button::main(look, "category/save", "Save")
        .disabled(draft.read().is_none())
        .on_press(save);
    let title = if draft.own.id == 0 {
        "New category"
    } else {
        "Category"
    };
    Dialog::new(look, "category", title)
        .body(body)
        .foot([cancel, save])
        .el(|state: &mut State, _: &mut Tx| close(state))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_not_touched_stays() {
        let own = Category {
            id: 7,
            name: "Maps".to_owned(),
            sign: "picture".to_owned(),
            folder: "Maps/Old".to_owned(),
            extensions: vec!["tif".to_owned(), "tar.gz".to_owned()],
            sites: vec!["*.example.org".to_owned()],
        };
        assert_eq!(Draft::new(own.clone()).read(), Some(own));
    }

    #[test]
    fn a_category_needs_a_name() {
        assert_eq!(Draft::new(Category::default()).read(), None);
    }
}
