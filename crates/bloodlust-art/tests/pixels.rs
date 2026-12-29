//! What is really drawn, read from pictures. The test starts itself once more for each scene:
//! that run draws the scene to a file and ends.
//!
//! `cargo test -p bloodlust-art --features devtools,snap --test pixels`

#![expect(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::print_stdout,
    reason = "a test may stop, and its pictures are small"
)]

use std::process::Command;

use bloodlust_art::widgets::{Button, Item, Tone, afloat, dark, passed, rail_item, toast};
use bloodlust_art::{Around, Blade, BladeState, Look, Sign, Tide, blade, pour, seal};
use rune::{App, AppSpec, Color, Cx, El, Env, Live, Tx};
use rune_codecs::DecodeLimits;
use rune_codecs::png::decode_rgba8;

const WIDE: usize = 600;
/// A bar without a hilt is as high as its point.
const HIGH: usize = 28;
/// How much of the bar lies under its point, with the light that this catches where it begins.
const POINT: usize = 46;
const GLINT: usize = 8;
const GROUND: Color = Color::BLACK;

struct State {
    share: Live<f32>,
    now: BladeState,
    pace: &'static str,
    tide: Tide,
    /// A file that runs, and what draws the window: numbers come for it four times a second.
    runs: Option<Runs>,
    /// When the next of them comes.
    next: f64,
    /// What stands there instead of the blade, before and after a press.
    other: Option<fn(&Look, bool) -> El>,
    pressed: bool,
}

#[derive(Clone, Copy)]
struct Runs {
    /// How far it comes with each number, from 0 to 1.
    step: f32,
    card: bool,
    active: bool,
}

impl State {
    fn flows(&self) -> bool {
        self.pace == "full" && self.runs.is_some_and(|runs| runs.card && runs.active)
    }
}

type Scene = (&'static str, fn(&mut State));

/// A step of it is half a pixel.
const LARGE: Runs = Runs {
    step: 0.001,
    card: false,
    active: true,
};

const SCENES: &[Scene] = &[
    ("nothing", |_| {}),
    ("paused at nothing", |state| state.now = BladeState::Paused),
    ("a third", |state| state.share = Live::new(0.31)),
    ("paused at a third", |state| {
        state.now = BladeState::Paused;
        state.share = Live::new(0.31);
    }),
    ("most", |state| state.share = Live::new(0.87)),
    ("a large file", |state| state.runs = Some(LARGE)),
    // A step of it is ten pixels.
    ("a small file", |state| {
        state.runs = Some(Runs {
            step: 0.02,
            ..LARGE
        });
    }),
    ("a large file with a card", |state| {
        state.runs = Some(Runs {
            card: true,
            ..LARGE
        });
    }),
    ("a calm large file with a card", |state| {
        state.pace = "calm";
        state.runs = Some(Runs {
            card: true,
            ..LARGE
        });
    }),
    ("a large file behind", |state| {
        state.runs = Some(Runs {
            card: true,
            active: false,
            ..LARGE
        });
    }),
    ("a file that waits", |state| {
        state.now = BladeState::Waiting;
        state.share = Live::new(0.3);
    }),
    ("a button", |state| {
        state.other = Some(|look, _| button(look).grow(1.0));
    }),
    ("a button on a page", |state| {
        state.other = Some(|look, _| button(look).w(200.0).ml(20.3).mt(10.3));
    }),
    ("a seal", |state| state.other = Some(fresh_seal)),
    ("a place", |state| state.other = Some(place)),
    ("a dialog", |state| state.other = Some(dialog)),
    ("a calm dialog", |state| {
        state.pace = "calm";
        state.other = Some(dialog);
    }),
    ("a toast", |state| state.other = Some(told)),
    ("a calm toast", |state| {
        state.pace = "calm";
        state.other = Some(told);
    }),
    ("a dialog that goes", |state| {
        state.other = Some(|look, gone| dialog(look, !gone));
    }),
    ("a calm dialog that goes", |state| {
        state.pace = "calm";
        state.other = Some(|look, gone| dialog(look, !gone));
    }),
    ("a dialog without motion", |state| {
        state.pace = "none";
        state.other = Some(dialog);
    }),
    ("rows", |state| state.other = Some(rows)),
    ("a row that is passed", |state| {
        state.other = Some(passing);
    }),
    ("a grid", |state| state.other = Some(grid)),
    ("two pages", |state| {
        state.pace = "calm";
        state.other = Some(pages);
    }),
    ("a calm seal", |state| {
        state.pace = "calm";
        state.other = Some(fresh_seal);
    }),
];

fn button(look: &Look) -> El {
    Button::main(look, "button", "").el()
}

fn fresh_seal(look: &Look, _: bool) -> El {
    seal(look, "seal", 64.0, true).ml(110.0).mt(120.0)
}

/// A place in a rail that is chosen by a press.
fn place(look: &Look, on: bool) -> El {
    let item = Item {
        sign: Sign::Hunt,
        name: "The Hunt",
        plain: "",
        count: "",
        on,
    };
    rune::row()
        .size(200.0, 48.0)
        .child(rail_item(look, "place", item, true).on_press(press))
}

fn press(state: &mut State) {
    state.pressed = true;
}

/// A page as white as words, and a black dialog that a press lays over it.
fn dialog(look: &Look, there: bool) -> El {
    let page = rune::el()
        .size(200.0, 48.0)
        .fill(Color::WHITE)
        .on_press(press);
    let panel = rune::el()
        .key("panel")
        .size(200.0, 40.0)
        .child(rune::el().size(200.0, 40.0).fill(GROUND))
        .on_press(press);
    let panel = look.motion.dialog(panel);
    let panel = there.then(|| afloat("over", panel).center());
    rune::el()
        .size(200.0, 48.0)
        .child(page)
        .child(dark(look, "dark", there))
        .children(panel)
}

/// A page as white as words, and a toast that a press brings.
fn told(look: &Look, there: bool) -> El {
    let page = rune::el().size(200.0, 48.0).fill(Color::WHITE);
    let toast = there.then(|| {
        let toast = toast(look, "toast", Tone::Plain, "", None).size(200.0, 48.0);
        afloat("toasts", toast)
    });
    rune::el()
        .size(200.0, 48.0)
        .child(page.on_press(press))
        .children(toast)
}

/// A page as white as words, and a black one that a press puts in its place.
fn pages(look: &Look, second: bool) -> El {
    let (key, ink) = [("one", Color::WHITE), ("two", GROUND)][usize::from(second)];
    let page = rune::el().key(key).size(200.0, 48.0).fill(ink);
    look.motion.page(page.on_press(press))
}

/// A white row under another one, which a press gives its ground.
fn passing(look: &Look, on: bool) -> El {
    let row = || rune::el().absolute(0.0, 0.0).size(200.0, 48.0);
    let upper = passed(look, row(), on).on_press(press);
    rune::el()
        .size(200.0, 48.0)
        .child(row().fill(Color::WHITE))
        .child(upper)
}

/// A grid of which a press takes the only cell away, which is white.
fn grid(look: &Look, empty: bool) -> El {
    let cell = rune::el().key("cell").size(200.0, 48.0).fill(Color::WHITE);
    let cell = look.motion.cell(cell).on_press(press);
    rune::el()
        .size(200.0, 48.0)
        .children((!empty).then_some(cell))
}

/// Rows of which a press takes the first away. The last one is white.
fn rows(look: &Look, short: bool) -> El {
    let all = ["first", "second", "third"];
    rune::col().w(200.0).growth(look.motion.rows()).children(
        all.into_iter().skip(usize::from(short)).map(|name| {
            let row = look.motion.row(rune::el().key(name).w_full().h(16.0));
            let last = name == "third";
            row.fill(if last { Color::WHITE } else { GROUND })
                .on_press(press)
        }),
    )
}

fn view(state: &State, cx: &mut Cx<State>) -> El {
    if let Some(other) = state.other {
        let look = Look::new("sanguine", state.pace, &Around::of(cx));
        cx.reduced_motion(look.motion.is_reduced());
        let other = other(&look, state.pressed);
        return rune::row().w_full().h_full().fill(GROUND).child(other);
    }
    let around = |runs: Runs| Around {
        liquid: runs.card,
        active: runs.active,
        ..Around::of(cx)
    };
    let look = state.runs.map_or_else(
        || Look::new("sanguine", "none", &Around::of(cx)),
        |runs| Look::new("sanguine", state.pace, &around(runs)),
    );
    let own = Blade {
        state: state.now,
        share: &state.share,
        tide: &state.tide,
        measured: true,
        chosen: false,
        sign: None,
    };
    rune::el()
        .w_full()
        .h_full()
        .child(blade(&look, "blade", "A file", own, 28.0))
}

/// What a window does with the numbers that come.
fn poll(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    let Some(runs) = state.runs else {
        return false;
    };
    let come = now >= state.next;
    if come {
        let bar = (WIDE - POINT) as f32;
        let share = state.share.get() + runs.step;
        // The app may say the same number more than once.
        for _ in 0..2 {
            pour(&state.share, share, (share - state.share.get()) * bar);
        }
        state.next = now + 0.25;
    }
    let mut again = state.next;
    if state.flows() {
        state.tide.pass(1.0 / Tide::RATE);
        again = again.min(now + f64::from(1.0 / Tide::RATE));
    } else if come {
        state.tide.pass(0.25);
    }
    tx.wake_at(again);
    false
}

/// The picture of a scene, four bytes to a pixel. The pointer may go to a place in it first.
fn picture(scene: &str, pointer: Option<u32>, more: &[&str]) -> Vec<u8> {
    let y = HIGH / 2;
    let moves = pointer.map_or_else(String::new, |x| {
        format!(r#"{{"events":[{{"t":0.1,"type":"move","x":{x},"y":{y}}}]}}"#)
    });
    let moves = pointer.map(|_| (moves.as_str(), "1"));
    run(scene, moves, more).0
}

/// The picture of a scene, and what the run said about its frames. A script is what the pointer
/// does, and the second of the picture.
fn run(scene: &str, script: Option<(&str, &str)>, more: &[&str]) -> (Vec<u8>, String) {
    let name = format!(
        "bloodlust-{}-{}",
        std::process::id(),
        scene.replace(' ', "-")
    );
    let path = std::env::temp_dir().join(name).with_extension("png");
    let moves = path.with_extension("json");
    let mut again = Command::new(std::env::current_exe().expect("this test"));
    again
        .arg("--snap")
        .arg(&path)
        .args(["--scene", scene])
        .args(more);
    if let Some((script, at)) = script {
        std::fs::write(&moves, script).expect("room for a script");
        again.arg("--script").arg(&moves).args(["--at", at]);
    }
    let done = again.output().expect("the test starts again");
    if script.is_some() {
        std::fs::remove_file(&moves).expect("the script was made here");
    }
    assert!(
        done.status.success(),
        "{}",
        String::from_utf8_lossy(&done.stderr)
    );
    let bytes = std::fs::read(&path).expect("a picture");
    std::fs::remove_file(&path).expect("the picture was made here");
    let whole = decode_rgba8(&bytes, DecodeLimits::default()).expect("a whole picture");
    let said = [done.stdout, done.stderr].concat();
    (whole.pixels, String::from_utf8_lossy(&said).into_owned())
}

/// The bright and the red of each column of the bar, along its middle.
fn drawn(scene: &str, pointer: Option<u32>) -> Vec<(u32, u32)> {
    let pixels = picture(scene, pointer, &["--scale", "1"]);
    assert_eq!(pixels.len(), WIDE * HIGH * 4);
    let rows = pixels.chunks(WIDE * 4).skip(HIGH / 2 - 3).take(6);
    let mut columns = vec![(0, 0); WIDE - POINT];
    for row in rows {
        for (sum, pixel) in columns.iter_mut().zip(row.chunks(4)) {
            let [red, green, blue] = [pixel[0], pixel[1], pixel[2]].map(u32::from);
            sum.0 += red + green + blue;
            sum.1 += red.saturating_sub(green.max(blue));
        }
    }
    columns
}

/// Where the brightest column lies, as a share of the bar.
fn front(columns: &[(u32, u32)]) -> f64 {
    let open = columns.iter().take(columns.len() - GLINT);
    let (at, _) = (0..)
        .zip(open)
        .max_by_key(|(_, (bright, _))| *bright)
        .expect("columns");
    f64::from(at) / columns.len() as f64
}

/// How much red there is in a part of the bar, for one column.
fn red(columns: &[(u32, u32)], from: f64, until: f64) -> u32 {
    let at = |share: f64| (share * columns.len() as f64) as usize;
    let part = &columns[at(from)..at(until)];
    part.iter().map(|(_, red)| red).sum::<u32>() / u32::try_from(part.len()).expect("a few")
}

fn without_a_byte_there_is_no_blood() {
    for scene in ["nothing", "paused at nothing"] {
        let columns = drawn(scene, None);
        assert!(
            red(&columns, 0.0, 1.0) < 40,
            "{scene}: {}",
            red(&columns, 0.0, 1.0)
        );
    }
}

fn the_blood_ends_where_the_share_says() {
    for (scene, share) in [
        ("a third", 0.31),
        ("paused at a third", 0.31),
        ("most", 0.87),
    ] {
        let columns = drawn(scene, None);
        let found = front(&columns);
        assert!(
            (found - share).abs() < 0.015,
            "{scene}: the front is at {found:.3}"
        );
        assert!(
            red(&columns, 0.02, share - 0.05) > 100,
            "{scene}: no blood before it"
        );
        assert!(
            red(&columns, share + 0.03, 1.0) < 40,
            "{scene}: blood behind it"
        );
    }
}

fn the_light_in_a_button_stands_where_the_pointer_is() {
    let rest = drawn("a button", None);
    // How much brighter the pointer at `x` makes a part at the left and one at the right.
    let brighter = |x| {
        let now = drawn("a button", Some(x));
        let more = |from: usize| -> i64 {
            let sum = |own: &[(u32, u32)]| -> i64 {
                let part = own[from..from + 100].iter();
                part.map(|(all, _)| i64::from(*all)).sum()
            };
            (sum(&now) - sum(&rest)) / 100
        };
        [more(50), more(400)]
    };
    let [left, right] = brighter(100);
    assert!(
        left > 300 && left > right * 3,
        "at the left: {left}, {right}"
    );
    let [left, right] = brighter(450);
    assert!(
        right > 300 && right > left * 3,
        "at the right: {left}, {right}"
    );
}

/// A picture that ends beside its metal must not show where it ends.
fn a_button_has_no_line_around_it() {
    let pixels = picture(
        "a button on a page",
        None,
        &["--scale", "3", "--size", "300x60"],
    );
    let row = 300 * 3 * 4;
    assert_eq!(pixels.len(), row * 60 * 3);
    // Its right border, a quarter below its top: the metal ends well before that.
    let [border, down] = [(20.3 + 200.0) * 3.0, (10.3 + 10.0) * 3.0].map(|own: f64| own as usize);
    for line in pixels.chunks(row).skip(down - 6).take(12) {
        for pixel in line[(border - 6) * 4..(border + 6) * 4].chunks(4) {
            assert!(pixel[..3].iter().all(|own| *own < 3), "a line: {pixel:?}");
        }
    }
}

/// A scene of 200 to 48 points, `at` seconds after its start. It is pressed after 0.12.
fn pressed(scene: &str, at: &str) -> Vec<u8> {
    let press = r#"{"events":[{"t":0.1,"type":"down","x":100,"y":24},
        {"t":0.12,"type":"up","x":100,"y":24}]}"#;
    let more = ["--scale", "1", "--size", "200x48"];
    run(scene, Some((press, at)), &more).0
}

/// The first row of its picture that is white in the middle.
fn white(pixels: &[u8]) -> Option<usize> {
    let mut middles = pixels.chunks(200 * 4).map(|row| row[100 * 4]);
    middles.position(|own| own > 200)
}

/// What comes over a page is whole in its first frame, twelve points below its place. With less
/// motion it is there, and only the dark around it fades.
fn a_dialog_covers_what_is_below() {
    for (scene, soon) in [
        ("a dialog", "0.14"),
        ("a dialog without motion", "0.14"),
        ("a calm dialog", "0.14"),
    ] {
        assert_eq!(white(&pressed(scene, "0.05")), Some(0), "{scene}");
        let low = pressed(scene, soon)[(30 * 200 + 100) * 4];
        assert!(low < 3, "{scene}: the page shines through it, {low}");
        assert_eq!(
            white(&pressed(scene, "1")),
            None,
            "{scene} is not in its place"
        );
    }
}

/// A toast is as solid when it comes as when it stays.
fn a_toast_is_whole_at_once() {
    for scene in ["a toast", "a calm toast"] {
        let at = |second| pressed(scene, second)[(30 * 200 + 100) * 4];
        let (soon, later) = (at("0.14"), at("1"));
        assert!(
            soon.abs_diff(later) < 20,
            "{scene}: {soon} at first, {later} later"
        );
    }
}

/// It is gone in one frame and the dark goes after it, so the page is not read through words.
fn a_dialog_goes_before_the_dark() {
    for scene in ["a dialog that goes", "a calm dialog that goes"] {
        assert_eq!(pressed(scene, "0.05")[(30 * 200 + 100) * 4], 0, "{scene}");
        let soon = pressed(scene, "0.15");
        let [beside, under] = [2, 30].map(|row| soon[(row * 200 + 100) * 4]);
        assert!(beside < 250, "{scene}: the dark is gone, {beside}");
        assert_eq!(under, beside, "{scene}: something of it is left");
        assert_eq!(white(&pressed(scene, "1")), Some(0), "{scene}");
    }
}

/// Of two rows that pass each other the upper one hides the other from the first frame on.
fn a_row_hides_the_one_it_passes() {
    let at = |second| pressed("a row that is passed", second)[(24 * 200 + 100) * 4];
    assert_eq!(at("0.05"), 255);
    assert!(at("0.14") < 40, "it shines through: {}", at("0.14"));
}

/// The next cell of a grid is at once where one has left, so nothing of that one may be left.
fn a_cell_goes_at_once() {
    assert_eq!(white(&pressed("a grid", "0.05")), Some(0));
    assert_eq!(white(&pressed("a grid", "0.14")), None);
}

/// Where things only fade, the old page is gone before the new one is seen.
fn a_page_makes_room_for_the_next() {
    assert_eq!(white(&pressed("two pages", "0.05")), Some(0));
    let left = pressed("two pages", "0.14")[(30 * 200 + 100) * 4];
    assert!(left < 3, "the old page is still there: {left}");
}

/// Where a row has left, the others close up in a quarter of a second, and none of them jumps.
fn rows_close_up_soon() {
    let at = |second| white(&pressed("rows", second)).expect("the last row");
    assert_eq!(at("0.05"), 32);
    assert!((17..32).contains(&at("0.17")), "it jumps: {}", at("0.17"));
    assert!(at("0.37") <= 17, "it takes too long: {}", at("0.37"));
    assert_eq!(at("1"), 16);
}

/// What is chosen gets its light behind the sign and the words, which stay where they are.
fn a_place_that_is_chosen_stands_still() {
    // Between the sign, which ends at 42 points, and the name, which begins at 54.
    const GAP: std::ops::Range<usize> = 44..52;
    let mut red = 0;
    for at in ["0.05", "0.16", "0.2", "0.26", "1"] {
        let pixels = pressed("a place", at);
        for row in pixels.chunks(200 * 4) {
            for pixel in row[GAP.start * 4..GAP.end * 4].chunks(4) {
                assert!(pixel[1] < 90, "something passes at {at}: {pixel:?}");
                red = red.max(pixel[0]);
            }
        }
    }
    assert!(red > 120, "the press did not choose it: {red}");
}

/// The seal comes down once and then costs nothing; with a calm motion it is there at once.
fn a_seal_comes_to_rest() {
    let second = moving("a seal", "1");
    assert!(second > 40, "it does not move: {second}");
    assert_eq!(
        moving("a seal", "4"),
        second,
        "it moves for more than a second"
    );
    assert_eq!(moving("a calm seal", "4"), 0, "it moves with a calm motion");
}

/// The frames in which something moved until `at`.
fn moving(scene: &str, at: &str) -> u32 {
    let (_, said) = run(scene, None, &["--size", "600x200", "--at", at]);
    let (_, after) = said.split_once("animating frames ").expect(&said);
    let many = after.split(' ').next().expect("a number");
    many.parse().expect("a number")
}

/// How many pictures a window draws of a scene in ten seconds, after its first.
fn pictures(scene: &str) -> u32 {
    let mut window = app().headless_runtime((WIDE as f32, HIGH as f32), Env::new(true, 1.0));
    let (_, scene) = SCENES.iter().find(|own| own.0 == scene).expect("a scene");
    window.update(|state, _| scene(state));
    for _ in 0..60 {
        window.frame(1.0 / 60.0);
    }
    let (mut left, mut drawn) = (10.0, 0);
    loop {
        let wait = if window.animating() {
            1.0 / 60.0
        } else if let Some(wake) = window.next_wake() {
            wake.as_secs_f64().max(0.001)
        } else {
            return drawn;
        };
        left -= wait;
        if left < 0.0 {
            return drawn;
        }
        window.frame(wait);
        drawn += 1;
    }
}

/// A window draws as often as numbers come for it, and by itself only where that is cheap and
/// somebody looks on.
fn blood_asks_for_few_pictures() {
    for (scene, most) in [
        ("a file that waits", 0),
        ("a third", 0),
        ("a small file", 600),
        ("a large file", 42),
        ("a large file behind", 42),
        ("a calm large file with a card", 42),
        ("a large file with a card", 280),
    ] {
        let many = pictures(scene);
        assert!(many <= most, "{scene}: {many}");
        assert!(many * 5 >= most * 4, "{scene} stands still: {many}");
    }
}

fn app() -> App<State> {
    App::new(AppSpec::<State> {
        scenes: SCENES,
        poll: Some(poll),
        ..AppSpec::new(
            "Pixels",
            (WIDE as f32, HIGH as f32),
            || State {
                share: Live::new(0.0),
                now: BladeState::Running,
                pace: "full",
                tide: Tide::default(),
                runs: None,
                next: 0.0,
                other: None,
                pressed: false,
            },
            view,
        )
    })
}

fn main() {
    if std::env::args().any(|word| word == "--snap") {
        app().run();
        return;
    }
    without_a_byte_there_is_no_blood();
    the_blood_ends_where_the_share_says();
    the_light_in_a_button_stands_where_the_pointer_is();
    a_button_has_no_line_around_it();
    a_place_that_is_chosen_stands_still();
    a_dialog_covers_what_is_below();
    a_dialog_goes_before_the_dark();
    a_toast_is_whole_at_once();
    a_row_hides_the_one_it_passes();
    a_page_makes_room_for_the_next();
    a_cell_goes_at_once();
    rows_close_up_soon();
    a_seal_comes_to_rest();
    blood_asks_for_few_pictures();
    println!("pixels: ok");
}
