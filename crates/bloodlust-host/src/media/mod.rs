//! Web video and audio extraction via `yt-dlp` with bundled `ffmpeg` merging.

mod formats;
mod proxy;
mod session;
mod subtitles;

use std::collections::VecDeque;
use std::env;
use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use bloodlust_link::protocol::{MediaInfo, Request, TroubleKind};
use tokio::runtime::Handle;

use self::proxy::MediaProxy;
use self::session::{ProcessKiller, SessionFiles, configure_child};
use crate::http::Http;
use crate::lock;
use crate::trouble::{Result, trouble};
use crate::veins::Share;

/// Prefix emitted by `--progress-template` so progress lines are distinguished cleanly.
const PROGRESS_PREFIX: &str = "BLOODLUST_PROG|";
/// Maximum stderr lines retained for diagnostics.
const MAX_ERR_LINES: usize = 20;
/// Maximum bytes accepted from `yt-dlp --dump-single-json`.
const MAX_PROBE_BYTES: usize = 32 * 1024 * 1024;

const A_DAY: Duration = Duration::from_hours(24);

/// Located external helper binaries.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Tools {
    pub(crate) yt_dlp: Option<PathBuf>,
    pub(crate) ffmpeg: Option<PathBuf>,
    pub(crate) ffprobe: Option<PathBuf>,
    /// `name:path` of a program that runs JavaScript. Without one `YouTube` gives few formats.
    pub(crate) js: Option<String>,
}

/// Specification for running a `yt-dlp` + `ffmpeg` download into a claimed `.part` path.
#[derive(Clone, Debug)]
pub(crate) struct MediaJob {
    pub(crate) request: Request,
    pub(crate) part_path: PathBuf,
    pub(crate) selector: String,
    pub(crate) ext: String,
    pub(crate) audio_only: bool,
}

/// Live progress reported while `yt-dlp` downloads and `ffmpeg` merges.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MediaProgress {
    pub(crate) done: u64,
    pub(crate) total: Option<u64>,
}

/// Handle used by `veins` to cancel an active `yt-dlp` process tree immediately.
#[derive(Clone, Default)]
pub(crate) struct MediaStop {
    halted: Arc<AtomicBool>,
    killer: Arc<Mutex<Option<ProcessKiller>>>,
}

impl MediaStop {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn halt(&self) {
        self.halted.store(true, Ordering::SeqCst);
        if let Some(killer) = lock(&self.killer).as_ref() {
            killer.kill_tree();
        }
    }

    pub(crate) fn is_halted(&self) -> bool {
        self.halted.load(Ordering::SeqCst)
    }

    fn attach(&self, killer: ProcessKiller) -> bool {
        let mut slot = lock(&self.killer);
        if self.is_halted() {
            killer.kill_tree();
            return false;
        }
        *slot = Some(killer);
        true
    }

    fn detach(&self) {
        let _ = lock(&self.killer).take();
    }
}

impl Tools {
    /// Finds `yt-dlp`, `ffmpeg`, and `ffprobe`, preferring bundled binaries beside the executable.
    pub(crate) fn locate(data_dir: Option<&Path>) -> Self {
        let roots = search_roots(data_dir);
        Self {
            yt_dlp: find_binary("yt-dlp", &roots),
            ffmpeg: find_binary("ffmpeg", &roots),
            ffprobe: find_binary("ffprobe", &roots),
            js: ["deno", "node", "bun"].iter().find_map(|name| {
                find_binary(name, &roots).map(|path| format!("{name}:{}", path.display()))
            }),
        }
    }

    /// Whether pages with videos can be loaded at all.
    pub(crate) fn can_load_pages() -> bool {
        Self::locate(None).yt_dlp.is_some()
    }

    /// What each call needs. Settings that a person has for `yt-dlp` itself stay out of it.
    fn tell(&self, command: &mut Command, config: &SessionFiles) {
        command
            .arg("--ignore-config")
            .arg("--config-locations")
            .arg(config.config_path());
        if let Some(js) = &self.js {
            command.arg("--js-runtimes").arg(js);
        }
        if let Some(dir) = self.ffmpeg_dir() {
            command.arg("--ffmpeg-location").arg(dir);
        }
    }

    fn ffmpeg_dir(&self) -> Option<&Path> {
        self.ffmpeg.as_deref().and_then(Path::parent)
    }
}

/// What was found lately. The browser asks for the qualities first and offers the page after that,
/// and nobody should wait twice.
static LATELY: Mutex<Vec<(String, Instant, MediaInfo)>> = Mutex::new(Vec::new());
const REMEMBERED: Duration = Duration::from_secs(600);
const MOST_REMEMBERED: usize = 32;

fn remembered(url: &str) -> Option<MediaInfo> {
    let mut lately = lock(&LATELY);
    lately.retain(|(_, since, _)| since.elapsed() < REMEMBERED);
    let own = lately.iter().find(|(own, ..)| own == url);
    own.map(|(.., info)| info.clone())
}

fn remember(url: &str, info: &MediaInfo) {
    let mut lately = lock(&LATELY);
    lately.retain(|(own, ..)| own != url);
    if lately.len() == MOST_REMEMBERED {
        lately.remove(0);
    }
    lately.push((url.to_owned(), Instant::now(), info.clone()));
}

/// Probes a web page URL with `yt-dlp --dump-single-json`, unless that was done a moment ago.
///
/// See [`ask`].
pub(crate) fn probe(
    request: &Request,
    data_dir: Option<&Path>,
    http: &Arc<Http>,
    runtime: &Handle,
) -> Result<Option<MediaInfo>> {
    if let Some(info) = remembered(&request.url) {
        return Ok(Some(info));
    }
    let found = ask(request, data_dir, http, runtime)?;
    if let Some(info) = &found {
        remember(&request.url, info);
    }
    Ok(found)
}

/// Returns `Ok(None)` when `yt-dlp` is missing or reports that the URL is unsupported,
/// allowing BloodLust to fall back cleanly to normal page handling.
fn ask(
    request: &Request,
    data_dir: Option<&Path>,
    http: &Arc<Http>,
    runtime: &Handle,
) -> Result<Option<MediaInfo>> {
    if !is_http_url(&request.url) {
        return Ok(None);
    }
    let tools = Tools::locate(data_dir);
    let Some(yt_dlp) = tools.yt_dlp.as_deref() else {
        return Ok(None);
    };

    let proxy = MediaProxy::start(runtime, Arc::clone(http), request.clone(), None)?;
    let network = http.network();
    let config = SessionFiles::create(request, &network, &proxy.url(), data_dir)?;

    match read_page(request, &tools, yt_dlp, &config) {
        Err(error)
            if may_be_outdated(&error.detail) && renew(&tools, yt_dlp, &config, data_dir) =>
        {
            read_page(request, &tools, yt_dlp, &config)
        }
        found => found,
    }
}

/// Sites change, and `yt-dlp` follows. It says itself which faults a newer one may not have. A server
/// that is not there is none of them.
fn may_be_outdated(fault: &str) -> bool {
    fault.contains("on the latest version")
}

/// Gets a newer `yt-dlp`, at most once a day. Only the one that came with BloodLust: any other
/// belongs to whoever installed it.
fn renew(tools: &Tools, yt_dlp: &Path, config: &SessionFiles, data_dir: Option<&Path>) -> bool {
    let ours = search_roots(data_dir)
        .iter()
        .any(|root| yt_dlp.parent() == Some(root));
    let Some(stamp) = data_dir.map(|dir| dir.join("yt-dlp-renewed")) else {
        return false;
    };
    let lately = fs::metadata(&stamp)
        .and_then(|about| about.modified())
        .is_ok_and(|then| then.elapsed().is_ok_and(|past| past < A_DAY));
    if !ours || lately || fs::write(&stamp, "").is_err() {
        return false;
    }
    let mut command = Command::new(yt_dlp);
    configure_child(&mut command);
    tools.tell(&mut command, config);
    command.arg("--update").stdin(Stdio::null());
    command
        .output()
        .is_ok_and(|done| String::from_utf8_lossy(&done.stdout).contains("Updated yt-dlp"))
}

fn read_page(
    request: &Request,
    tools: &Tools,
    yt_dlp: &Path,
    config: &SessionFiles,
) -> Result<Option<MediaInfo>> {
    let mut command = Command::new(yt_dlp);
    configure_child(&mut command);
    tools.tell(&mut command, config);
    command
        .arg("--dump-single-json")
        .arg("--no-playlist")
        .arg("--no-warnings")
        .arg("--no-color")
        .arg("--skip-download")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command.arg("--").arg(&request.url);

    let mut child = command.spawn().map_err(|err| {
        trouble(
            TroubleKind::Unable,
            format!("failed to start yt-dlp: {err}"),
        )
    })?;
    let killer = ProcessKiller::attach(&child);

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| trouble(TroubleKind::Unable, "yt-dlp stdout unavailable"))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| trouble(TroubleKind::Unable, "yt-dlp stderr unavailable"))?;

    let err_reader = thread::spawn(move || read_tail_lines(BufReader::new(stderr)));
    let raw_json = match read_bounded(stdout, MAX_PROBE_BYTES) {
        Ok(bytes) => bytes,
        Err(err) => {
            killer.kill_tree();
            let _ = child.kill();
            let _ = child.wait();
            let _ = err_reader.join();
            return Err(err);
        }
    };
    let status = child
        .wait()
        .map_err(|err| trouble(TroubleKind::Unable, format!("yt-dlp wait failed: {err}")))?;
    let err_lines = err_reader.join().unwrap_or_default();

    if !status.success() {
        let joined = err_lines.join(" | ");
        if is_unsupported_error(&joined) {
            return Ok(None);
        }
        return Err(trouble(
            TroubleKind::Unable,
            if joined.is_empty() {
                format!("yt-dlp exited with {status}")
            } else {
                joined
            },
        ));
    }

    formats::parse_info(&raw_json, tools.ffmpeg.is_some())
}

/// Downloads and merges the selected format into `job.part_path`, returning the final byte length.
pub(crate) fn download(
    job: &MediaJob,
    data_dir: Option<&Path>,
    http: &Arc<Http>,
    runtime: &Handle,
    share: Share,
    stop: &MediaStop,
    mut on_progress: impl FnMut(MediaProgress),
) -> Result<u64> {
    if !is_http_url(&job.request.url) {
        return Err(trouble(TroubleKind::Address, "unsupported media URL"));
    }
    let tools = Tools::locate(data_dir);
    let yt_dlp = tools.yt_dlp.as_deref().ok_or_else(|| {
        trouble(
            TroubleKind::Unable,
            "yt-dlp was not found beside BloodLust or in PATH",
        )
    })?;

    if stop.is_halted() {
        return Err(trouble(TroubleKind::Cut, "halted"));
    }

    let stage_dir = staging_dir(&job.part_path);
    fs::create_dir_all(&stage_dir).map_err(|err| {
        trouble(
            TroubleKind::Disk,
            format!("cannot create staging dir: {err}"),
        )
    })?;

    let proxy = MediaProxy::start(runtime, Arc::clone(http), job.request.clone(), Some(share))?;
    let network = http.network();
    let config = SessionFiles::create(&job.request, &network, &proxy.url(), data_dir)?;

    let output_template = stage_dir.join("media.%(ext)s");
    let mut command = Command::new(yt_dlp);
    configure_child(&mut command);
    tools.tell(&mut command, &config);
    let (texts, selector) = subtitles::split(&job.selector);
    texts.tell(&mut command);
    command
        .arg("--no-playlist")
        .arg("--no-warnings")
        .arg("--no-color")
        .arg("--no-mtime")
        .arg("--newline")
        .arg("--continue")
        .arg("--progress")
        .arg("--progress-template")
        .arg(format!(
            "download:{PROGRESS_PREFIX}%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s"
        ))
        .arg("-f")
        .arg(if selector.is_empty() {
            "bestvideo+bestaudio/best"
        } else {
            selector
        })
        .arg("-o")
        .arg(&output_template)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    if job.audio_only {
        command
            .arg("--extract-audio")
            .arg("--audio-format")
            .arg(if job.ext.is_empty() { "mp3" } else { &job.ext });
    } else if !job.ext.is_empty()
        && tools.ffmpeg.is_some()
        && !matches!(texts, subtitles::Wish::Alone(_))
    {
        command
            .arg("--merge-output-format")
            .arg(&job.ext)
            .arg("--remux-video")
            .arg(&job.ext);
    }

    command.arg("--").arg(&job.request.url);

    let mut child = command.spawn().map_err(|err| {
        trouble(
            TroubleKind::Unable,
            format!("failed to start yt-dlp: {err}"),
        )
    })?;
    let killer = ProcessKiller::attach(&child);

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| trouble(TroubleKind::Unable, "yt-dlp stdout unavailable"))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| trouble(TroubleKind::Unable, "yt-dlp stderr unavailable"))?;

    if !stop.attach(killer) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(trouble(TroubleKind::Cut, "halted"));
    }

    let err_reader = thread::spawn(move || read_tail_lines(BufReader::new(stderr)));

    let mut committed: u64 = 0;
    let mut current_stream: u64 = 0;
    let mut reader = BufReader::new(stdout);
    let mut raw = Vec::new();
    let mut read_error = false;
    loop {
        raw.clear();
        match reader.read_until(b'\n', &mut raw) {
            Ok(0) => break,
            Ok(_) => {
                if stop.is_halted() {
                    break;
                }
                let line = String::from_utf8_lossy(&raw);
                if let Some((downloaded, total)) = parse_progress_line(line.trim()) {
                    if downloaded < current_stream {
                        committed = committed.saturating_add(current_stream);
                    }
                    current_stream = downloaded;
                    let done = committed.saturating_add(current_stream);
                    let combined_total =
                        total.map(|whole| committed.saturating_add(whole).max(done));
                    on_progress(MediaProgress {
                        done,
                        total: combined_total,
                    });
                }
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => {
                read_error = true;
                break;
            }
        }
    }
    // Close our stdout read end before waiting so a child cannot block on a full pipe.
    drop(reader);

    if stop.is_halted() || read_error {
        if stop.is_halted() {
            stop.halt();
        }
        let _ = child.kill();
    }

    let status = child.wait();
    let err_lines = err_reader.join().unwrap_or_default();
    stop.detach();
    drop(config);
    drop(proxy);

    if stop.is_halted() {
        return Err(trouble(TroubleKind::Cut, "halted"));
    }

    let status =
        status.map_err(|err| trouble(TroubleKind::Unable, format!("yt-dlp wait failed: {err}")))?;

    if !status.success() {
        let joined = err_lines.join(" | ");
        return Err(trouble(
            TroubleKind::Unable,
            if joined.is_empty() {
                format!("yt-dlp exited with {status}")
            } else {
                joined
            },
        ));
    }

    let produced = find_produced_file(&stage_dir, &job.ext).ok_or_else(|| {
        trouble(
            TroubleKind::Disk,
            if job.ext.is_empty() {
                "yt-dlp finished but produced no output media file".to_owned()
            } else {
                format!("yt-dlp did not produce a .{} media file", job.ext)
            },
        )
    })?;

    let final_len = fs::metadata(&produced)
        .map_err(|err| trouble(TroubleKind::Disk, format!("cannot stat output file: {err}")))?
        .len();

    move_file_replace(&produced, &job.part_path)?;
    OpenOptions::new()
        .write(true)
        .open(&job.part_path)
        .and_then(|file| file.sync_all())
        .map_err(|err| trouble(TroubleKind::Disk, format!("cannot sync media: {err}")))?;
    let _ = fs::remove_dir_all(&stage_dir);

    on_progress(MediaProgress {
        done: final_len,
        total: Some(final_len),
    });
    Ok(final_len)
}

fn staging_dir(part_path: &Path) -> PathBuf {
    let mut name = part_path.as_os_str().to_os_string();
    name.push(".media");
    PathBuf::from(name)
}

fn find_produced_file(stage_dir: &Path, expected_ext: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(stage_dir).ok()?;
    let mut candidates = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let ext = path
            .extension()
            .and_then(OsStr::to_str)
            .unwrap_or_default()
            .to_ascii_lowercase();
        if matches!(ext.as_str(), "part" | "ytdl" | "temp") {
            continue;
        }
        candidates.push((path, ext));
    }
    // The ending of subtitles has their language in it.
    let own = stage_dir.join(format!("media.{expected_ext}"));
    if !expected_ext.is_empty() && own.is_file() {
        return Some(own);
    }
    if !expected_ext.is_empty() {
        if let Some((path, _)) = candidates.iter().find(|(path, ext)| {
            path.file_stem() == Some(OsStr::new("media")) && ext.eq_ignore_ascii_case(expected_ext)
        }) {
            return Some(path.clone());
        }
        return candidates
            .into_iter()
            .filter(|(_, ext)| ext.eq_ignore_ascii_case(expected_ext))
            .max_by_key(|(path, _)| fs::metadata(path).map_or(0, |meta| meta.len()))
            .map(|(path, _)| path);
    }
    if let Some((path, _)) = candidates
        .iter()
        .find(|(path, _)| path.file_stem() == Some(OsStr::new("media")))
    {
        return Some(path.clone());
    }
    candidates
        .into_iter()
        .max_by_key(|(path, _)| fs::metadata(path).map_or(0, |meta| meta.len()))
        .map(|(path, _)| path)
}

fn move_file_replace(from: &Path, to: &Path) -> Result<()> {
    if to.exists() {
        let _ = fs::remove_file(to);
    }
    if fs::rename(from, to).is_err() {
        fs::copy(from, to)
            .map_err(|err| trouble(TroubleKind::Disk, format!("cannot place media: {err}")))?;
        let _ = fs::remove_file(from);
    }
    Ok(())
}

fn search_roots(data_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Ok(exe) = env::current_exe()
        && let Some(dir) = exe.parent()
    {
        roots.push(dir.to_path_buf());
        roots.push(dir.join("bin"));
    }
    if let Some(dir) = data_dir {
        roots.push(dir.join("tools"));
        roots.push(dir.to_path_buf());
    }
    roots
}

fn find_binary(name: &str, roots: &[PathBuf]) -> Option<PathBuf> {
    let file_name = format!("{name}{}", env::consts::EXE_SUFFIX);
    for root in roots {
        let candidate = root.join(&file_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        let candidate = dir.join(&file_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn is_http_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

fn is_unsupported_error(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    lower.contains("unsupported url") || lower.contains("no video formats found")
}

fn read_bounded(mut reader: impl Read, limit: usize) -> Result<Vec<u8>> {
    let mut buf = Vec::new();
    let mut chunk = [0_u8; 16 * 1024];
    loop {
        let n = reader
            .read(&mut chunk)
            .map_err(|err| trouble(TroubleKind::Unable, format!("read failed: {err}")))?;
        if n == 0 {
            return Ok(buf);
        }
        let Some(slice) = chunk.get(..n) else {
            return Ok(buf);
        };
        if buf.len().saturating_add(slice.len()) > limit {
            return Err(trouble(
                TroubleKind::Large,
                "yt-dlp metadata exceeded limit",
            ));
        }
        buf.extend_from_slice(slice);
    }
}

fn read_tail_lines(mut reader: impl BufRead) -> Vec<String> {
    let mut lines = VecDeque::with_capacity(MAX_ERR_LINES);
    let mut raw = Vec::new();
    loop {
        raw.clear();
        match reader.read_until(b'\n', &mut raw) {
            Ok(0) => break,
            Ok(_) => {
                let text = String::from_utf8_lossy(&raw);
                let trimmed = text.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if lines.len() == MAX_ERR_LINES {
                    lines.pop_front();
                }
                lines.push_back(trimmed.to_owned());
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    lines.into()
}

fn parse_progress_line(line: &str) -> Option<(u64, Option<u64>)> {
    let rest = line.strip_prefix(PROGRESS_PREFIX)?;
    let mut parts = rest.split('|');
    let downloaded = parts.next()?.trim().parse::<u64>().ok()?;
    let total = parts
        .next()
        .and_then(|value| value.trim().parse::<u64>().ok());
    let estimate = parts
        .next()
        .and_then(|value| value.trim().parse::<u64>().ok());
    Some((downloaded, total.or(estimate)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_yt_dlp_progress_lines() {
        assert_eq!(
            parse_progress_line("BLOODLUST_PROG|1048576|4194304|NA"),
            Some((1_048_576, Some(4_194_304)))
        );
        assert_eq!(
            parse_progress_line("BLOODLUST_PROG|512|NA|2048"),
            Some((512, Some(2048)))
        );
        assert_eq!(parse_progress_line("[download] 10.0%"), None);
    }

    #[test]
    fn what_was_found_a_moment_ago_is_not_asked_for_again() {
        let url = "https://example.org/remembered";
        assert_eq!(remembered(url), None);
        let info = MediaInfo {
            title: "Carmilla".to_owned(),
            formats: Vec::new(),
        };
        remember(url, &info);
        assert_eq!(remembered(url), Some(info));
        assert_eq!(remembered("https://example.org/another"), None);
    }

    #[test]
    fn only_some_faults_ask_for_a_newer_yt_dlp() {
        assert!(may_be_outdated(
            "ERROR: [youtube] x: Unable to extract title; please report this issue on  https://github.com/yt-dlp/yt-dlp/issues?q= , filling out the appropriate issue template. Confirm you are on the latest version using  yt-dlp -U"
        ));
        assert!(!may_be_outdated(
            "ERROR: [generic] night: Unable to download webpage: Failed to establish a new connection"
        ));
        assert!(!may_be_outdated("Sign in to confirm you are not a bot"));
        assert!(!may_be_outdated("This video is DRM protected"));
    }

    #[test]
    fn reads_non_utf8_stderr_without_stopping() {
        let data: &[u8] = b"first line\n\xff\xfe bad bytes\nlast line\n";
        let lines = read_tail_lines(BufReader::new(data));
        assert_eq!(lines.len(), 3);
        assert_eq!(lines.first().map(String::as_str), Some("first line"));
        assert_eq!(lines.last().map(String::as_str), Some("last line"));
    }
}
