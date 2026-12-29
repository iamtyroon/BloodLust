//! The numbers that move. A pulse goes from the core into these live values and from there into
//! the pixels, and no view runs for it.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use bloodlust_art::{Look, Samples, Slice, SliceState, Slices, Tide, pour};
use bloodlust_link::protocol::{Beat, Detail, Download, Id, PartState, Pulse, Status};
use rune::{El, Live, LiveText, Transition};

use crate::figures::{self, Units};

/// Rows that may keep their numbers after they have left the window.
const KEPT: usize = 400;
/// Samples of the speed that the trace shows: three minutes, five a second.
pub(crate) const SAMPLES: usize = 900;
/// Lines slower than this still let the heart beat slowly at first.
const LEAST_BEST: f32 = 2_000_000.0;

/// How high the blood in the heart can stand, in points, which is also as far as it runs around the
/// small one.
const HIGH: f32 = 160.0;
/// How long the blood moves on with a pulse, where it does not flow by itself.
const BEAT: f32 = 0.2;

/// What the eye sees of a number.
#[derive(Clone, Copy, Debug, Default)]
struct Sight {
    /// The pixels of the display that a whole blade is long, and that a whole heart is high.
    long: f32,
    high: f32,
    /// Blood flows by itself, and it moves at all.
    flows: bool,
    alive: bool,
}

impl Sight {
    /// How long the blood moves on with a pulse, while something `runs`.
    fn beat(self, runs: bool) -> f32 {
        if runs && self.alive && !self.flows {
            BEAT
        } else {
            0.0
        }
    }

    /// What is `long` on the display, as `pour` wants to know it. A level glides only where blood
    /// flows by itself. Without a graphics card every picture of it costs too much.
    fn glide(self, long: f32) -> f32 {
        if self.flows { long } else { 0.0 }
    }
}

/// A text that changes without a view.
#[derive(Debug)]
pub(crate) struct Word {
    /// Apart from the others in the same row.
    name: &'static str,
    text: LiveText,
    /// How often it has changed.
    turn: Cell<u32>,
}

impl Word {
    fn new(name: &'static str, text: &str) -> Self {
        Self {
            name,
            text: LiveText::new(text),
            turn: Cell::new(0),
        }
    }

    fn set(&self, text: impl Into<Arc<str>>) {
        if self.text.set(text) {
            self.turn.set(self.turn.get().wrapping_add(1));
        }
    }

    /// The element says it from now on. After a change it is another one for the next view: Rune
    /// measures a text anew when it differs from that of the last view, and "0" that was "5.8"
    /// between two views would keep the room of "5.8". The new one is there at once.
    pub(crate) fn told(&self, el: El) -> El {
        el.key(format!("{}/{}", self.name, self.turn.get()))
            .transition(Transition::none())
            .live_text_reflow(&self.text)
    }
}

/// The numbers of one download.
#[derive(Debug)]
pub(crate) struct Move {
    /// How much is there, from 0 to 1.
    pub(crate) share: Live<f32>,
    /// "1.2 GB of 4.0 GB"
    pub(crate) amount: Word,
    pub(crate) percent: Word,
    pub(crate) speed: Word,
    /// "3 min left"
    pub(crate) left: Word,
}

impl Move {
    fn new(download: &Download, beat: Option<&Beat>, units: Units) -> Self {
        let new = Self {
            share: Live::new(0.0),
            amount: Word::new("amount", ""),
            percent: Word::new("percent", ""),
            speed: Word::new("speed", ""),
            left: Word::new("left", ""),
        };
        // Whatever the first number is, it is there at once.
        new.set(download, beat, units, 0.0);
        new
    }

    /// `long` is how many pixels a whole blade glides over.
    fn set(&self, download: &Download, beat: Option<&Beat>, units: Units, long: f32) {
        let done = download.done;
        // The core's guess for a stream is only in the beat.
        let size = beat.and_then(|beat| beat.size).or(download.size);
        let finished = download.status == Status::Finished;
        let share = match size {
            _ if finished => 1.0,
            Some(size) => figures::share(done, size),
            // A stream that stands still is where its last beat has seen it.
            None if done > 0 => self.share.get(),
            None => 0.0,
        };
        pour(&self.share, share, (share - self.share.get()) * long);
        self.amount.set(match size {
            Some(size) if done < size => units.part(done, size),
            Some(size) => units.size(size),
            None if done > 0 => units.size(done),
            None => "Unknown size".to_owned(),
        });
        self.percent.set(match size {
            None if share <= 0.0 => String::new(),
            _ => figures::percent(share),
        });
        let beat = beat.filter(|_| download.status == Status::Running);
        self.speed
            .set(beat.map_or_else(String::new, |beat| units.speed(beat.speed)));
        let left = beat.and_then(|beat| beat.left);
        self.left.set(left.map_or_else(String::new, |left| {
            format!("{} left", figures::duration(left))
        }));
    }
}

/// The numbers of all rows that were drawn, and of everything together.
pub(crate) struct Moves {
    rows: RefCell<HashMap<Id, Rc<Move>>>,
    /// Those of the last pulse. Whoever is not in the next one stands still.
    beats: Vec<Beat>,
    pub(crate) flow: Flow,
    pub(crate) tide: Tide,
    /// When the tide was let go on.
    flowed: Option<f64>,
    sight: Cell<Sight>,
    /// The panes of the download in the panel.
    pub(crate) slices: Slices,
}

/// Everything that runs, as one.
pub(crate) struct Flow {
    /// How much of it is there, from 0 to 1.
    pub(crate) level: Live<f32>,
    /// The same as a part of a line, from its beginning.
    pub(crate) reach: Live<[f32; 2]>,
    /// How fast, from 0 to 1 of the best so far.
    pub(crate) pace: Live<f32>,
    pub(crate) trace: Samples,
    /// The number and its unit.
    pub(crate) speed: [Word; 2],
    /// "3 min left"
    pub(crate) left: Word,
    best: f32,
}

impl Default for Moves {
    fn default() -> Self {
        Self {
            rows: RefCell::default(),
            beats: Vec::new(),
            flow: Flow {
                level: Live::new(0.0),
                reach: Live::new([0.0, 0.0]),
                pace: Live::new(0.0),
                trace: Samples::new(SAMPLES),
                speed: [Word::new("number", "0"), Word::new("unit", "B/s")],
                left: Word::new("left", ""),
                best: LEAST_BEST,
            },
            tide: Tide::default(),
            flowed: None,
            sight: Cell::default(),
            slices: Slices::default(),
        }
    }
}

impl Moves {
    /// The large window looks like this now, and its blades have `room`.
    pub(crate) fn see(&self, look: &Look, room: f32) {
        self.sight.set(Sight {
            long: room * look.pixels,
            high: HIGH * look.pixels,
            flows: look.flows,
            alive: look.motion.is_alive(),
        });
    }

    /// The large window is closed.
    pub(crate) fn unsee(&self) {
        let flows = false;
        self.sight.set(Sight {
            flows,
            ..self.sight.get()
        });
    }

    /// Lets the blood flow while something `runs` and somebody looks on. When to do so again.
    pub(crate) fn pass(&mut self, now: f64, runs: bool) -> Option<f64> {
        if !runs || !self.sight.get().flows {
            self.flowed = None;
            return None;
        }
        let step = 1.0 / f64::from(Tide::RATE);
        let since = now - *self.flowed.get_or_insert(now);
        // A clock that wakes a little too early would else double the wait.
        if since >= step * 0.9 {
            #[expect(clippy::cast_possible_truncation, reason = "less than a second")]
            self.tide.pass(since.min(1.0) as f32);
            self.flowed = Some(now);
        }
        self.flowed.map(|flowed| flowed + step)
    }

    /// The numbers of a row that is drawn.
    pub(crate) fn of(&self, download: &Download, units: Units) -> Rc<Move> {
        let mut rows = self.rows.borrow_mut();
        let row = rows
            .entry(download.id)
            .or_insert_with(|| Rc::new(Move::new(download, self.beat(download.id), units)));
        Rc::clone(row)
    }

    /// Call it before a view, which then asks for every row it shows. Rows that have scrolled away
    /// would otherwise stay for good.
    pub(crate) fn tidy(&self) {
        let mut rows = self.rows.borrow_mut();
        if rows.len() > KEPT {
            rows.clear();
        }
    }

    /// The download has changed in another way than by a pulse.
    pub(crate) fn change(&self, download: &Download, units: Units) {
        if let Some(row) = self.rows.borrow().get(&download.id) {
            let sight = self.sight.get();
            row.set(
                download,
                self.beat(download.id),
                units,
                sight.glide(sight.long),
            );
        }
    }

    pub(crate) fn forget(&self, gone: &[Id]) {
        let mut rows = self.rows.borrow_mut();
        for id in gone {
            rows.remove(id);
        }
    }

    /// Takes a pulse in, after the downloads have it.
    pub(crate) fn pulse(
        &mut self,
        pulse: &Pulse,
        downloads: &HashMap<Id, Arc<Download>>,
        units: Units,
    ) {
        let before = std::mem::replace(&mut self.beats, pulse.beats.clone());
        let sight = self.sight.get();
        let rows = self.rows.borrow();
        for id in before.iter().chain(&self.beats).map(|beat| beat.id) {
            if let (Some(row), Some(download)) = (rows.get(&id), downloads.get(&id)) {
                row.set(download, self.beat(id), units, sight.glide(sight.long));
            }
        }
        drop(rows);
        self.tide.pass(sight.beat(pulse.running > 0));
        self.flow.pulse(pulse, units, sight.glide(sight.high));
    }

    /// Another one is in the panel. Until the core has sent its parts it is shown as one.
    pub(crate) fn watch(&self, download: &Download) {
        self.slices.set(&[Slice {
            from: 0,
            at: download.done,
            until: download.size.unwrap_or(0).max(download.done),
            state: if download.status == Status::Finished {
                SliceState::Done
            } else {
                SliceState::Idle
            },
        }]);
    }

    pub(crate) fn detail(&self, detail: &Detail) {
        let slices: Vec<Slice> = detail
            .parts
            .iter()
            .map(|part| Slice {
                from: part.from,
                at: part.at,
                until: part.until,
                state: match part.state {
                    PartState::Idle => SliceState::Idle,
                    PartState::Connecting => SliceState::Connecting,
                    PartState::Flowing => SliceState::Flowing,
                    PartState::Done => SliceState::Done,
                },
            })
            .collect();
        self.slices.set(&slices);
    }

    /// Another way to write numbers was chosen.
    pub(crate) fn rewrite(
        &self,
        pulse: &Pulse,
        downloads: &HashMap<Id, Arc<Download>>,
        units: Units,
    ) {
        let sight = self.sight.get();
        for (id, row) in self.rows.borrow().iter() {
            if let Some(download) = downloads.get(id) {
                row.set(download, self.beat(*id), units, sight.glide(sight.long));
            }
        }
        self.flow.write(pulse, units);
    }

    /// There are never more of them than run at once.
    fn beat(&self, id: Id) -> Option<&Beat> {
        self.beats.iter().find(|beat| beat.id == id)
    }
}

impl Flow {
    fn pulse(&mut self, pulse: &Pulse, units: Units, high: f32) {
        #[expect(clippy::cast_precision_loss, reason = "for the eye")]
        let speed = pulse.speed as f32;
        self.best = self.best.max(speed);
        let level = figures::share(pulse.done, pulse.size);
        let step = (level - self.level.get()) * high;
        pour(&self.level, level, step);
        pour(&self.reach, [0.0, level], step);
        self.pace.set(speed / self.best);
        self.trace.push(speed);
        self.write(pulse, units);
    }

    fn write(&self, pulse: &Pulse, units: Units) {
        let (number, unit) = units.speed_parts(pulse.speed);
        self.speed[0].set(number);
        self.speed[1].set(unit);
        let left = pulse
            .size
            .saturating_sub(pulse.done)
            .checked_div(pulse.speed);
        self.left.set(match left {
            Some(left) if left > 0 => format!("{} left", figures::duration(left)),
            _ => String::new(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UNITS: Units = Units {
        decimal: true,
        bits: false,
    };

    fn download(id: Id, done: u64, size: Option<u64>) -> Download {
        Download {
            id,
            done,
            size,
            status: Status::Running,
            ..Download::default()
        }
    }

    fn beat(id: Id, done: u64, size: Option<u64>) -> Beat {
        Beat {
            id,
            done,
            size,
            speed: 1_000_000,
            left: Some(90),
            lanes: 4,
        }
    }

    fn all(download: Download) -> HashMap<Id, Arc<Download>> {
        HashMap::from([(download.id, Arc::new(download))])
    }

    #[test]
    fn a_pulse_moves_a_row_that_was_drawn_and_its_end_stills_it() {
        let mut moves = Moves::default();
        let row = moves.of(&download(1, 0, Some(1000)), UNITS);
        let pulse = Pulse {
            beats: vec![beat(1, 500, Some(1000))],
            speed: 1_000_000,
            ..Pulse::default()
        };
        let all = all(download(1, 500, Some(1000)));
        moves.pulse(&pulse, &all, UNITS);
        assert!((row.share.get() - 0.5).abs() < 1e-6);
        assert!(!row.speed.text.get().is_empty() && !row.left.text.get().is_empty());

        moves.pulse(&Pulse::default(), &all, UNITS);
        assert_eq!(
            &*row.speed.text.get(),
            "",
            "a speed that is over is not shown"
        );
        assert!(row.speed.text.get().is_empty() && row.left.text.get().is_empty());
        assert!((row.share.get() - 0.5).abs() < 1e-6, "what is there stays");
    }

    #[test]
    fn blood_flows_by_itself_only_while_something_runs_and_somebody_looks_on() {
        let mut moves = Moves::default();
        assert_eq!(moves.pass(1.0, true), None);
        let sight = Sight {
            flows: true,
            alive: true,
            ..Sight::default()
        };
        moves.sight.set(sight);
        let step = 1.0 / f64::from(Tide::RATE);
        assert_eq!(moves.pass(1.0, true), Some(1.0 + step));
        // Something else has woken the window meanwhile.
        assert_eq!(moves.pass(1.01, true), Some(1.0 + step));
        assert_eq!(moves.pass(1.0 + step, true), Some(1.0 + step + step));
        assert_eq!(moves.pass(2.0, false), None);
        moves.unsee();
        assert_eq!(moves.pass(3.0, true), None);
    }

    #[test]
    fn a_pulse_moves_the_blood_on_only_where_it_does_not_flow_by_itself() {
        let beat = |flows, alive, runs| {
            let sight = Sight {
                flows,
                alive,
                ..Sight::default()
            };
            sight.beat(runs) > 0.0
        };
        assert!(beat(false, true, true));
        assert!(!beat(true, true, true));
        assert!(!beat(false, true, false));
        assert!(!beat(false, false, true), "calm motion stands still");
    }

    /// The core knows the size of a stream only at its end, and guesses it in the beats.
    #[test]
    fn a_stream_is_measured_by_the_guess_in_its_beat() {
        let mut moves = Moves::default();
        let row = moves.of(&download(1, 0, None), UNITS);
        assert!(row.percent.text.get().is_empty());
        let pulse = Pulse {
            beats: vec![beat(1, 250, Some(1000))],
            ..Pulse::default()
        };
        let all = all(download(1, 250, None));
        moves.pulse(&pulse, &all, UNITS);
        assert!((row.share.get() - 0.25).abs() < 1e-6);

        // Paused or stalled there is no beat of it, and it has come as far as before.
        moves.pulse(&Pulse::default(), &all, UNITS);
        assert!((row.share.get() - 0.25).abs() < 1e-6);
        assert_eq!(&*row.percent.text.get(), "25 %");
        // From the start again.
        moves.change(&download(1, 0, None), UNITS);
        assert!(row.share.get().abs() < 1e-6 && row.percent.text.get().is_empty());
    }

    #[test]
    fn rows_that_are_gone_do_not_stay() {
        let moves = Moves::default();
        for id in 0..=KEPT as Id {
            moves.of(&download(id, 0, None), UNITS);
        }
        moves.tidy();
        assert!(moves.rows.borrow().is_empty());
        moves.of(&download(1, 0, None), UNITS);
        moves.tidy();
        moves.forget(&[2]);
        assert_eq!(moves.rows.borrow().len(), 1);
        moves.forget(&[1]);
        assert!(moves.rows.borrow().is_empty());
    }
}
