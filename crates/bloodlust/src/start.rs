//! What happens before there is a window: the command line is read, and a program that runs
//! already gets the work.

use std::ffi::OsString;
use std::io::{ErrorKind, Write as _};
use std::path::Path;
use std::process::ExitCode;
use std::sync::OnceLock;

use bloodlust_host::door::{Claim, Client, Knock, claim};
use bloodlust_host::system::{self, Folders};
use bloodlust_link::protocol::Download;

use crate::args::{self, Add, Command};
use crate::figures::{self, Units};
use crate::{self_test, words};

/// The name of a file beside the program that makes it portable: all it keeps is then in a folder
/// beside it too.
const PORTABLE: &str = "portable";
const PORTABLE_DATA: &str = "data";

/// What this start is for, for the window that is about to open.
#[derive(Debug)]
pub(crate) struct Purpose {
    pub(crate) folders: Result<Folders, String>,
    pub(crate) add: Option<Add>,
    pub(crate) background: bool,
    /// Whether the window is on a desktop, and not one that only a test looks into.
    pub(crate) desktop: bool,
}

static PURPOSE: OnceLock<Purpose> = OnceLock::new();

/// Why the window was opened. `None` in tests and pictures, where nobody started anything.
pub(crate) fn purpose() -> Option<&'static Purpose> {
    PURPOSE.get()
}

/// Where the window keeps everything, if it has a place at all.
pub(crate) fn folders_of_window() -> Option<&'static Folders> {
    purpose()?.folders.as_ref().ok()
}

/// The window that is about to open keeps everything in these.
pub(crate) fn with_folders(folders: Folders, desktop: bool) {
    let _ = PURPOSE.set(Purpose {
        folders: Ok(folders),
        add: None,
        background: false,
        desktop,
    });
}

/// Does what the arguments say. `open` runs the window, and is called only when it is wanted.
pub(crate) fn start(args: impl IntoIterator<Item = OsString>, open: impl FnOnce()) -> ExitCode {
    let command = match args::read(args) {
        Ok(command) => command,
        Err(problem) => return fail(&format!("{problem} See --help.")),
    };
    let (add, background) = match command {
        Command::Help => return say(args::HELP),
        Command::Version => return say(concat!("BloodLust ", env!("CARGO_PKG_VERSION"))),
        Command::Start { background } => (None, background),
        Command::Add(add) => (Some(add), false),
        Command::List { json } => return ask(|client| list(client, json)),
        Command::PauseAll => return ask(|client| client.pause(&[]).map(|()| String::new())),
        Command::SelfTest { window } => return self_test::run(window),
        Command::ResumeAll => return ask(|client| client.resume(&[]).map(|()| String::new())),
    };
    let folders = folders();
    // Without a folder the window opens all the same, and says so.
    let hold = match folders.as_ref().map(|folders| claim(&folders.data)) {
        Ok(Claim::Second(client)) => {
            return match hand_over(&client, add.as_ref(), background) {
                Ok(()) => ExitCode::SUCCESS,
                Err(problem) => fail(&problem),
            };
        }
        Ok(Claim::Stuck) => {
            return fail(
                "BloodLust is already running but does not answer. Quit it and try again.",
            );
        }
        Ok(Claim::First(hold)) => Some(hold),
        Err(_) => None,
    };
    let _ = PURPOSE.set(Purpose {
        folders,
        add,
        background,
        desktop: true,
    });
    // The process ends in there, and gives back what it holds.
    open();
    drop(hold);
    ExitCode::SUCCESS
}

/// Beside the program when it is portable, and where the system wants them otherwise.
fn folders() -> Result<Folders, String> {
    let found = Folders::find();
    let exe = std::env::current_exe().ok();
    let home = exe.as_deref().and_then(Path::parent);
    match home.filter(|home| home.join(PORTABLE).is_file()) {
        Some(home) if std::env::var_os(Folders::DATA).is_none() => {
            let data = home.join(PORTABLE_DATA);
            let downloads = found.map_or_else(|_| data.clone(), |found| found.downloads);
            Ok(Folders { data, downloads })
        }
        _ => found,
    }
}

/// The program that runs already does it. The error is for the person who asked.
fn hand_over(client: &Client, add: Option<&Add>, background: bool) -> Result<(), String> {
    let done = match add {
        Some(add) => offer(client, add),
        None if background => Ok(None),
        None => client.show().map(|()| None),
    };
    match done {
        Ok(None) => Ok(()),
        Ok(Some(problem)) => Err(problem),
        Err(error) => Err(format!(
            "BloodLust is running, but did not accept this: {error}."
        )),
    }
}

/// Hands the links over. What there is to say when they are there, but not as they were meant.
fn offer(client: &Client, Add { offer, queue }: &Add) -> std::io::Result<Option<String>> {
    let problem = match queue {
        Some(name) => {
            let own = client.queues()?;
            let is_there = own.iter().any(|own| args::is_name(own, name));
            (!is_there).then(|| {
                let problem = args::no_queue(name);
                format!("{problem} BloodLust asks what to do with the links.")
            })
        }
        None => None,
    };
    client.offer(offer, queue.as_deref())?;
    Ok(problem)
}

/// Asks the program that runs. Nobody wants a window to open for that.
fn ask(question: impl FnOnce(&Client) -> std::io::Result<String>) -> ExitCode {
    let client = folders()
        .ok()
        .and_then(|folders| Client::find(&folders.data));
    match client.as_ref().map(question) {
        Some(Ok(answer)) => say(&answer),
        Some(Err(error)) => fail(&format!("BloodLust did not answer: {error}.")),
        None => fail("BloodLust is not running."),
    }
}

fn list(client: &Client, json: bool) -> std::io::Result<String> {
    let downloads = client.downloads()?;
    if json {
        return Ok(serde_json::to_string_pretty(&downloads)?);
    }
    Ok(downloads.iter().map(told).collect::<Vec<_>>().join("\n"))
}

/// A download in a line of a terminal.
fn told(download: &Download) -> String {
    let share = download.size.map_or_else(String::new, |size| {
        figures::percent(figures::share(download.done, size))
    });
    let size = Units::default().size(download.size.unwrap_or(download.done));
    let status = words::status(download);
    format!("{share:>6}  {size:>10}  {status:<22}  {}", download.name)
}

/// The door gives what was asked for on this start to the window, as if it had come from outside.
impl Purpose {
    pub(crate) fn knock(&self) -> Option<Knock> {
        self.add.as_ref().map(|add| Knock::Offer {
            offer: add.offer.clone(),
            queue: add.queue.clone(),
            browser: false,
        })
    }
}

/// Says it in the terminal. Whoever has read enough of it, as `head` does, may close its end. A
/// disk that is full may not cut it off without a word.
pub(crate) fn say(words: &str) -> ExitCode {
    if words.is_empty() {
        return ExitCode::SUCCESS;
    }
    system::use_console();
    match writeln!(std::io::stdout(), "{words}") {
        Err(error) if error.kind() != ErrorKind::BrokenPipe => fail(&error.to_string()),
        _ => ExitCode::SUCCESS,
    }
}

#[expect(clippy::print_stderr, reason = "somebody asked in a terminal")]
pub(crate) fn fail(words: &str) -> ExitCode {
    system::use_console();
    eprintln!("{words}");
    ExitCode::FAILURE
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::channel;

    use bloodlust_host::door::Door;
    use bloodlust_link::protocol::Offer;

    use super::*;

    /// Another start says it where it was asked, and the links are not lost.
    #[test]
    fn a_queue_that_is_not_there_is_told_to_whoever_asked() {
        let data = std::env::temp_dir().join(format!("bloodlust-start-{}", std::process::id()));
        std::fs::create_dir_all(&data).unwrap();
        let (heard, hears) = channel();
        let door = Door::open(&data, move |knock| match knock {
            Knock::Queues(answer) => answer.send(vec!["Night".to_owned()]),
            other => heard.send(other).unwrap(),
        });
        let client = Client::find(&data).unwrap();
        for (name, told) in [
            (None, Ok(())),
            (Some("night"), Ok(())),
            (
                Some("Nihgt"),
                Err("There is no queue called Nihgt. BloodLust asks what to do with the links."),
            ),
        ] {
            let add = Add {
                offer: Offer::default(),
                queue: name.map(str::to_owned),
            };
            let done = hand_over(&client, Some(&add), false);
            assert_eq!(done, told.map_err(str::to_owned));
            let Ok(Knock::Offer { queue, .. }) = hears.recv() else {
                panic!("the links are lost: {name:?}");
            };
            assert_eq!(queue.as_deref(), name);
        }
        drop(door);
        std::fs::remove_dir_all(&data).unwrap();
    }
}
