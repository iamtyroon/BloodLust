//! Files with links in them: dropped on a window, opened, or written for later.

use std::path::{Path, PathBuf};

use bloodlust_link::protocol::{Id, Tone, Via};
use rune::{FileDialogOptions, FileDialogResult, Tx};

use crate::app::State;
use crate::window;

/// The largest file that is read for links when it is dropped.
const LINK_FILE: u64 = 4 << 20;

/// Files with links in them were dropped on the window.
pub(crate) fn drop_files(_: &mut State, files: &[PathBuf], _: &mut Tx) {
    let files = files.to_vec();
    // They may be on a disk that has to wake up, or in another country.
    std::thread::spawn(move || {
        let written = written_in(&files);
        window::update(move |state, _| read(state, written));
    });
}

/// A person picks a file with links in it.
pub(crate) fn open_links(_: &mut State, tx: &mut Tx) {
    tx.open_file(
        FileDialogOptions::new(),
        |state: &mut State, answer: FileDialogResult, tx| {
            if let Ok(Some(path)) = answer {
                drop_files(state, &[path], tx);
            }
        },
    );
}

/// Writes the links of these downloads into a file that a person names.
pub(crate) fn save_links(state: &State, ids: &[Id], tx: &mut Tx) {
    let own = ids.iter().filter_map(|id| state.core.downloads.get(id));
    let text = lines_of(own.map(|own| &*own.url));
    if text.is_empty() {
        return;
    }
    let mut options = FileDialogOptions::new().filter("Text", &["txt"]);
    options.file_name = Some("links.txt".to_owned());
    tx.save_file(
        options,
        move |_: &mut State, answer: FileDialogResult, _| {
            let Ok(Some(path)) = answer else { return };
            std::thread::spawn(move || {
                let saved = std::fs::write(&path, text);
                window::update(move |state, _| match saved {
                    Ok(()) => state.tell(Tone::Good, "The links are saved.", ""),
                    Err(error) => {
                        let hint = error.to_string();
                        state.tell(Tone::Bad, "The links could not be saved.", &hint);
                    }
                });
            });
        },
    );
}

fn lines_of<'a>(links: impl Iterator<Item = &'a str>) -> String {
    links.flat_map(|link| [link, "\n"]).collect()
}

fn read(state: &mut State, written: Written) {
    if !written.text.is_empty() {
        state.offer(Via::Drop, written.text.join("\n"));
    }
    if let Some(problem) = written.problem {
        state.tell(Tone::Bad, &problem, "");
    }
}

/// What is written in some files.
#[derive(Debug, Default, PartialEq)]
struct Written {
    text: Vec<String>,
    /// Why there is nothing of one of them, in words. One notice is enough.
    problem: Option<String>,
}

fn written_in(files: &[PathBuf]) -> Written {
    let mut written = Written::default();
    for path in files {
        match text_of(path) {
            Ok(text) => written.text.push(text),
            Err(why) => {
                let name = path.file_name().unwrap_or(path.as_os_str());
                let problem = || format!("{} {why}", name.to_string_lossy());
                written.problem.get_or_insert_with(problem);
            }
        }
    }
    written
}

/// The error goes on behind the name of the file.
fn text_of(path: &Path) -> Result<String, String> {
    let unread = |error: std::io::Error| format!("cannot be read: {error}.");
    let about = path.metadata().map_err(unread)?;
    // Whoever reads a pipe may wait for ever.
    if !about.is_file() {
        return Err("is not a file with links in it.".to_owned());
    }
    if about.len() > LINK_FILE {
        return Err("is too large for a list of links.".to_owned());
    }
    let bytes = std::fs::read(path).map_err(unread)?;
    text(&bytes).ok_or_else(|| "is not a text, so there are no links in it.".to_owned())
}

/// Text as editors write it: UTF-16 has a mark at its start, and everything else that has no zeros
/// in it can be read well enough to find the links.
fn text(bytes: &[u8]) -> Option<String> {
    let wide = |rest: &[u8], unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = rest.as_chunks().0.iter().copied().map(unit).collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xff, 0xfe, rest @ ..] => Some(wide(rest, u16::from_le_bytes)),
        [0xfe, 0xff, rest @ ..] => Some(wide(rest, u16::from_be_bytes)),
        [0xef, 0xbb, 0xbf, rest @ ..] | rest => {
            (!rest.contains(&0)).then(|| String::from_utf8_lossy(rest).into_owned())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINK: &str = "https://a.example.org/1";

    /// What comes of files with this in them.
    fn of(files: &[(&str, &[u8])]) -> Written {
        static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let count = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let name = format!("bloodlust-drop-{}-{count}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        std::fs::create_dir_all(folder.join("folder")).unwrap();
        for (name, bytes) in files.iter().filter(|(_, bytes)| !bytes.is_empty()) {
            std::fs::write(folder.join(name), bytes).unwrap();
        }
        let paths: Vec<PathBuf> = files.iter().map(|(name, _)| folder.join(name)).collect();
        let written = written_in(&paths);
        std::fs::remove_dir_all(&folder).unwrap();
        written
    }

    #[test]
    fn links_are_found_however_an_editor_wrote_them() {
        let text = format!("{LINK} f\u{fc}r");
        let units = || text.encode_utf16();
        let little: Vec<u8> = units().flat_map(u16::to_le_bytes).collect();
        let big: Vec<u8> = units().flat_map(u16::to_be_bytes).collect();
        for bytes in [
            text.as_bytes().to_vec(),
            [&b"\xef\xbb\xbf"[..], text.as_bytes()].concat(),
            [&b"\xff\xfe"[..], &little].concat(),
            [&b"\xfe\xff"[..], &big].concat(),
        ] {
            let written = of(&[("links.txt", &bytes)]);
            assert_eq!((written.text, written.problem), (vec![text.clone()], None));
        }
        // One byte for each letter, as old programs do.
        let old = [LINK.as_bytes(), b" f\xfcr"].concat();
        assert!(of(&[("links.txt", &old)]).text[0].starts_with(LINK));
    }

    #[test]
    fn saved_links_can_be_opened_again() {
        let text = lines_of([LINK, "https://b.example.org/2"].into_iter());
        assert_eq!(text, format!("{LINK}\nhttps://b.example.org/2\n"));
        assert_eq!(of(&[("links.txt", text.as_bytes())]).text, [text]);
        assert_eq!(lines_of([].into_iter()), "");
    }

    #[test]
    fn what_cannot_be_read_is_said_and_the_rest_is_taken() {
        let large = vec![b'a'; usize::try_from(LINK_FILE).unwrap() + 1];
        for (name, bytes, told) in [
            ("film.mkv", &large[..], "film.mkv is too large for a list"),
            ("cat.png", b"\x89PNG\0\0", "cat.png is not a text"),
            ("gone.txt", b"", "gone.txt cannot be read"),
            ("folder", b"", "folder is not a file"),
        ] {
            let written = of(&[(name, bytes), ("links.txt", LINK.as_bytes())]);
            assert_eq!(written.text, [LINK]);
            let problem = written.problem.unwrap();
            assert!(problem.starts_with(told), "{problem}");
        }
    }

    /// Whoever reads a pipe that nobody writes to waits for ever.
    #[cfg(unix)]
    #[test]
    fn a_pipe_is_not_read() {
        let pipe = std::env::temp_dir().join(format!("bloodlust-pipe-{}", std::process::id()));
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success());
        let (tell, heard) = std::sync::mpsc::channel();
        let own = pipe.clone();
        std::thread::spawn(move || tell.send(written_in(&[own])));
        let read = heard.recv_timeout(std::time::Duration::from_secs(5));
        std::fs::remove_file(&pipe).unwrap();
        assert_eq!(read.unwrap().text, Vec::<String>::new());
    }
}
