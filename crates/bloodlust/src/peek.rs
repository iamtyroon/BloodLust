//! What is behind a link, before anything of it is loaded: the files in a zip, and those that a web
//! page leads to.

use bloodlust_art::widgets::{Button, below, beside, line, spinner};
use bloodlust_art::{Look, Sign, space, type_};
use bloodlust_host::Inside;
use bloodlust_link::protocol::{DraftItem, FaultKind, Header, Link, Request, Via};
use rune::{El, ScrollSpec};

use crate::app::State;
use crate::desk::files_in;
use crate::{figures, window};

/// Rows of a zip that are seen at once.
const SEEN: usize = 6;
/// The core says this of a link that leads to a page.
const PAGE: &str = "This is a web page, not a file";

#[derive(Debug, Default)]
pub(crate) struct Peek {
    /// The link that it is about.
    url: String,
    found: Found,
}

#[derive(Debug, Default)]
enum Found {
    #[default]
    Looking,
    Files(Vec<Inside>),
    /// In words for a person.
    Nothing(&'static str),
}

#[cfg(any(test, feature = "snap"))]
impl Peek {
    /// A zip that somebody has looked into.
    pub(crate) fn into_zip(url: &str, files: Vec<Inside>) -> Self {
        Self {
            url: url.to_owned(),
            found: Found::Files(files),
        }
    }
}

/// Whether the name is that of a zip. Many files are one and have another ending, but there nobody
/// wants to see it.
pub(crate) fn is_zip(item: &DraftItem) -> bool {
    has_ending(item, "zip")
}

fn has_ending(item: &DraftItem, wanted: &str) -> bool {
    let ending = item.name.rsplit_once('.').map(|(_, ending)| ending);
    ending.is_some_and(|ending| ending.eq_ignore_ascii_case(wanted))
}

fn is_page(item: &DraftItem) -> bool {
    let fault = item.fault.as_ref();
    fault.is_some_and(|fault| fault.kind == FaultKind::Link && fault.title == PAGE)
        || fault.is_none() && (has_ending(item, "html") || has_ending(item, "htm"))
}

impl State {
    /// Asks as the browser has asked, when the link came from there.
    fn request_for(&self, url: &str) -> Request {
        let brought = self.brought.iter().find(|link| link.url == url);
        let mut request = brought.cloned().map_or_else(
            || Request {
                url: url.to_owned(),
                ..Request::default()
            },
            request_of,
        );
        if let Some(draft) = self.core.draft.as_ref() {
            request.user.clone_from(&draft.user);
        }
        if let Some(form) = self.form.as_ref() {
            request.password.clone_from(&form.password.text);
        }
        request
    }

    /// Looks into the zip behind this link.
    pub(crate) fn peek(&mut self, url: &str) {
        let request = self.request_for(url);
        let about = url.to_owned();
        self.start_peek(url);
        if let Some(bridge) = &self.bridge {
            bridge.look_inside(request, move |files| {
                window::update(move |state, _| {
                    let found = match files {
                        Some(files) if files.is_empty() => Found::Nothing("This zip is empty."),
                        Some(files) => Found::Files(files),
                        None => Found::Nothing("The server does not let us look into this zip."),
                    };
                    state.peeked(&about, found);
                });
            });
        }
    }

    /// Finds the files that a page leads to, and puts them into the dialog.
    fn hunt_page(&mut self, url: &str, deep: bool) {
        let request = self.request_for(url);
        let about = url.to_owned();
        let kinds = self.core.categories.clone();
        self.start_peek(url);
        if let Some(bridge) = &self.bridge {
            let is_file = move |link: &str| !files_in(link, &kinds).is_empty();
            bridge.find_files(request, deep, is_file, move |files| {
                window::update(move |state, _| match files {
                    // The dialog is closed, or about something else.
                    _ if !state.is_peeking(&about) => {}
                    None => state.peeked(&about, Found::Nothing("The page cannot be read.")),
                    Some(files) if files.is_empty() => {
                        let words = "There are no links to files on it.";
                        state.peeked(&about, Found::Nothing(words));
                    }
                    Some(files) => {
                        state.peek = None;
                        state.offer(Via::Window, files.join("\n"));
                    }
                });
            });
        }
    }

    fn start_peek(&mut self, url: &str) {
        self.peek = Some(Peek {
            url: url.to_owned(),
            found: Found::Looking,
        });
    }

    fn is_peeking(&self, url: &str) -> bool {
        self.peek.as_ref().is_some_and(|own| own.url == url)
    }

    fn peeked(&mut self, url: &str, found: Found) {
        if let Some(own) = self.peek.as_mut().filter(|own| own.url == url) {
            own.found = found;
        }
    }
}

/// What the browser would send along for this link.
pub(crate) fn request_of(link: Link) -> Request {
    let is_agent = |own: &Header| own.name.eq_ignore_ascii_case("user-agent");
    let (agent, headers): (Vec<Header>, Vec<Header>) = link.headers.into_iter().partition(is_agent);
    Request {
        url: link.url,
        headers,
        user_agent: agent.into_iter().next().unwrap_or_default().value,
        referrer: link.page,
        ..Request::default()
    }
}

/// In the dialog for a single link: the way to what is behind it, and what was found.
pub(crate) fn view(state: &State, look: &Look, item: &DraftItem) -> Option<El> {
    let (zip, page) = (is_zip(item), is_page(item));
    if item.looking || !(zip || page) {
        return None;
    }
    let peek = state.peek.as_ref().filter(|own| own.url == item.url);
    let whole = below(space::TIGHT).w_full().key("offer/peek");
    Some(match peek.map(|own| &own.found) {
        None => whole.child(ways(look, item, zip)),
        Some(Found::Looking) => whole.child(
            beside(space::SNUG)
                .h(space::LINE)
                .child(spinner(look, 14.0, look.theme.ink_soft))
                .child(line("Looking", type_::SECOND, look.theme.ink_faint)),
        ),
        Some(Found::Nothing(words)) => whole
            .child(line(*words, type_::SECOND, look.theme.ink_soft))
            .child(ways(look, item, zip)),
        Some(Found::Files(files)) => whole.child(list(state, look, files)),
    })
}

fn ways(look: &Look, item: &DraftItem, zip: bool) -> El {
    let way = |key: &str, words: &str, sign: Sign, deep: bool| {
        let url = item.url.clone();
        Button::quiet(look, key, words)
            .with(sign)
            .on_press(move |state: &mut State| {
                if zip {
                    state.peek(&url);
                } else {
                    state.hunt_page(&url, deep);
                }
            })
    };
    let row = rune::row().ml(-space::GAP).gap(space::SNUG);
    if zip {
        return row.child(way("peek/zip", "See what is inside", Sign::Search, false));
    }
    row.child(way(
        "peek/page",
        "Find files on this page",
        Sign::Search,
        false,
    ))
    .child(way(
        "peek/deep",
        "And on the pages behind it",
        Sign::Search,
        true,
    ))
}

fn list(state: &State, look: &Look, files: &[Inside]) -> El {
    let theme = &look.theme;
    let whole = files
        .iter()
        .map(|own| own.size)
        .fold(0, u64::saturating_add);
    let head = format!(
        "{}, {} unpacked",
        figures::count(files.len(), "file", "files"),
        state.units().size(whole)
    );
    let rows = rune::col()
        .w_full()
        .growth(look.motion.rows())
        .virtual_rows(
            files.len(),
            space::LINE,
            |_: &State, at| format!("peek/{at}").into(),
            |state: &State, at| {
                let files = state.peek.as_ref().map(|own| &own.found);
                let Some(Found::Files(files)) = files else {
                    return rune::el();
                };
                files
                    .get(at)
                    .map_or_else(rune::el, |own| row(state, &state.look(), own))
            },
        );
    #[expect(clippy::cast_precision_loss, reason = "a handful")]
    let high = files.len().min(SEEN) as f32 * space::LINE;
    below(0.0)
        .w_full()
        .child(line(head, type_::SECOND, theme.ink_soft))
        .child(
            below(0.0)
                .key("peek/list")
                .h(high)
                .scroll(ScrollSpec::default())
                .child(rows),
        )
}

fn row(state: &State, look: &Look, own: &Inside) -> El {
    beside(space::SNUG)
        .w_full()
        .h(space::LINE)
        .child(
            line(&*own.name, type_::BODY, look.theme.ink)
                .help_when_truncated(&*own.name)
                .grow(1.0)
                .min_w(0.0),
        )
        .child(
            line(
                state.units().size(own.size),
                type_::SECOND,
                look.theme.ink_soft,
            )
            .shrink_by(0.0),
        )
}
