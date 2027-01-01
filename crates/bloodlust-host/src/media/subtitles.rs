//! Subtitles: inside a film, where a player turns them on and off, and as files of their own.
//!
//! The core keeps the selector of a format and hands it back as it was. What has to be known of the
//! subtitles stands before it: `subs:en,de;` for those that go into the film, and `only-subs:en;` for
//! one that is wanted without the film.

use std::process::Command;

use bloodlust_link::protocol::MediaFormat;

const INSIDE: &str = "subs:";
const ALONE: &str = "only-subs:";
/// Each language is a file of its own on the server, and some films have a hundred.
const MOST: usize = 10;

/// The languages of the subtitles of a film.
pub(super) struct Texts<'a> {
    /// Somebody wrote them.
    pub(super) written: Vec<String>,
    /// A machine heard them, or put them into other languages.
    pub(super) heard: Vec<String>,
    /// What the film is spoken in.
    pub(super) spoken: Option<&'a str>,
}

impl Texts<'_> {
    /// Puts them into the films among `formats`, and adds a file for each language.
    pub(super) fn join(&self, formats: &mut Vec<MediaFormat>) {
        let written = self.wanted();
        if !written.is_empty() {
            let films = formats
                .iter_mut()
                .filter(|own| !own.audio_only && matches!(&*own.ext, "mp4" | "mkv"));
            for film in films {
                film.selector = format!("{INSIDE}{};{}", written.join(","), film.selector);
            }
        }
        let file = |language: &str, label: String| MediaFormat {
            label,
            selector: format!("{ALONE}{language};"),
            ext: format!("{language}.srt"),
            size: None,
            audio_only: false,
        };
        let files = written
            .iter()
            .map(|own| file(own, format!("Subtitles ({own})")));
        formats.extend(files);
        if let Some(own) = self.heard_in_its_own() {
            let name = own.trim_end_matches("-orig");
            formats.push(file(own, format!("Subtitles ({name}, automatic)")));
        }
    }

    /// First what the film is spoken in and English, and not too many.
    fn wanted(&self) -> Vec<&str> {
        let is_first =
            |own: &str| Some(own) == self.spoken || own == "en" || own.starts_with("en-");
        let mut all: Vec<&str> = self
            .written
            .iter()
            .map(String::as_str)
            .filter(|own| is_language(own))
            .collect();
        all.sort_by_key(|own| !is_first(own));
        all.truncate(MOST);
        all
    }

    /// The one that a machine heard, and none of its translations. It is not needed where somebody
    /// has written the same.
    fn heard_in_its_own(&self) -> Option<&str> {
        let is_own = |own: &&String| own.ends_with("-orig") || Some(own.as_str()) == self.spoken;
        let own = self.heard.iter().find(is_own)?;
        let name = own.trim_end_matches("-orig");
        (is_language(own) && !self.written.iter().any(|other| other == name)).then_some(own)
    }
}

/// Some sites have the talk beside a film in the same place. What goes into a command is letters,
/// digits and `-` only.
fn is_language(own: &str) -> bool {
    let fits = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    own != "live_chat" && !own.is_empty() && !own.starts_with('-') && own.chars().all(fits)
}

/// What a selector says about subtitles, and the rest of it.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Wish<'a> {
    None,
    Inside(&'a str),
    Alone(&'a str),
}

pub(super) fn split(selector: &str) -> (Wish<'_>, &str) {
    let of = |start: &str| selector.strip_prefix(start)?.split_once(';');
    if let Some((languages, rest)) = of(ALONE) {
        (Wish::Alone(languages), rest)
    } else if let Some((languages, rest)) = of(INSIDE) {
        (Wish::Inside(languages), rest)
    } else {
        (Wish::None, selector)
    }
}

impl Wish<'_> {
    pub(super) fn tell(&self, command: &mut Command) {
        match self {
            Self::None => {}
            // A film without one of its subtitles is better than none.
            Self::Inside(languages) => {
                command
                    .arg("--ignore-errors")
                    .arg("--embed-subs")
                    .arg("--sub-langs")
                    .arg(languages);
            }
            Self::Alone(language) => {
                command
                    .arg("--skip-download")
                    .arg("--write-subs")
                    .arg("--write-auto-subs")
                    .arg("--sub-langs")
                    .arg(language)
                    .arg("--convert-subs")
                    .arg("srt");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_selector_from_before_has_no_subtitles() {
        assert_eq!(split("best[ext=mp4]"), (Wish::None, "best[ext=mp4]"));
        assert_eq!(split("subs:en,de;best"), (Wish::Inside("en,de"), "best"));
        assert_eq!(split("only-subs:en;"), (Wish::Alone("en"), ""));
    }

    #[test]
    fn of_many_languages_the_nearest_are_taken() {
        let mut written: Vec<String> = (b'a'..=b'z').map(|c| format!("a{}", c as char)).collect();
        written.extend(["en".to_owned(), "zu".to_owned(), "a;b".to_owned()]);
        let texts = Texts {
            written,
            heard: vec!["en".to_owned(), "zu-orig".to_owned()],
            spoken: Some("zu"),
        };
        let wanted = texts.wanted();
        assert_eq!(wanted.len(), MOST);
        assert_eq!(wanted.get(..2), Some(&["en", "zu"][..]));
        assert_eq!(texts.heard_in_its_own(), None);
    }
}
