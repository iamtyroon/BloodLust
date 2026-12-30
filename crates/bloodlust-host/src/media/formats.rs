//! Metadata parsing and format curation for `yt-dlp --dump-single-json` output.

use std::collections::BTreeMap;

use bloodlust_link::protocol::{MediaFormat, MediaInfo, TroubleKind};
use serde::Deserialize;
use serde_json::Value;

use super::subtitles;
use crate::trouble::{Result, trouble};

/// The most sizes shown in the picker, from the largest down.
const MOST_SIZES: usize = 8;

#[derive(Debug, Deserialize)]
struct RawInfo {
    title: Option<String>,
    ext: Option<String>,
    filesize: Option<u64>,
    filesize_approx: Option<u64>,
    #[serde(default)]
    formats: Vec<RawFormat>,
    /// What the film is spoken in.
    language: Option<String>,
    /// By language: those that somebody wrote, and those that a machine heard.
    subtitles: Option<BTreeMap<String, Value>>,
    automatic_captions: Option<BTreeMap<String, Value>>,
}

impl RawInfo {
    fn texts(&self) -> subtitles::Texts<'_> {
        let keys = |all: Option<&BTreeMap<String, Value>>| -> Vec<String> {
            all.into_iter()
                .flat_map(BTreeMap::keys)
                .cloned()
                .collect()
        };
        subtitles::Texts {
            written: keys(self.subtitles.as_ref()),
            heard: keys(self.automatic_captions.as_ref()),
            spoken: self.language.as_deref(),
        }
    }
}

#[derive(Debug, Deserialize)]
struct RawFormat {
    width: Option<u32>,
    height: Option<u32>,
    ext: Option<String>,
    vcodec: Option<String>,
    acodec: Option<String>,
    filesize: Option<u64>,
    filesize_approx: Option<u64>,
    tbr: Option<f64>,
}

impl RawFormat {
    fn has_video(&self) -> bool {
        self.vcodec.as_deref().is_some_and(|v| v != "none")
    }

    fn has_audio(&self) -> bool {
        self.acodec.as_deref().is_some_and(|a| a != "none")
    }

    /// What people call the size: 1080 for a film of 1920 x 1080, and for one of 1080 x 1920.
    fn lines(&self) -> Option<u32> {
        let height = self.height?;
        Some(self.width.map_or(height, |width| width.min(height)))
    }

    fn is_upright(&self) -> bool {
        self.has_video() && self.width.zip(self.height).is_some_and(|(w, h)| w < h)
    }

    /// H.264 plays everywhere.
    fn is_common(&self) -> bool {
        self.vcodec.as_deref().is_some_and(|v| v.starts_with("avc"))
    }

    fn estimated_size(&self) -> Option<u64> {
        self.filesize.or(self.filesize_approx)
    }

    fn clean_ext(&self) -> Option<String> {
        let ext = self.ext.as_deref()?.trim().to_ascii_lowercase();
        (!ext.is_empty() && ext.chars().all(|c| c.is_ascii_alphanumeric())).then_some(ext)
    }
}

/// Parses raw `yt-dlp --dump-single-json` bytes into selectable formats.
pub(super) fn parse_info(raw_json: &[u8], has_ffmpeg: bool) -> Result<Option<MediaInfo>> {
    let parsed: RawInfo = serde_json::from_slice(raw_json).map_err(|err| {
        trouble(
            TroubleKind::Unable,
            format!("invalid yt-dlp metadata: {err}"),
        )
    })?;

    let mut formats = if parsed.formats.is_empty() {
        single_format(raw_json, &parsed)
    } else {
        build_formats(&parsed, has_ffmpeg)
    };
    if formats.is_empty() {
        return Ok(None);
    }
    // Without ffmpeg nothing can be put into a film or turned into another kind of file.
    if has_ffmpeg {
        parsed.texts().join(&mut formats);
    }

    let title = sanitize_title(parsed.title.as_deref().unwrap_or("video"));
    Ok(Some(MediaInfo { title, formats }))
}

/// With only one format there is no list of them, and the answer itself is the format.
fn single_format(raw_json: &[u8], info: &RawInfo) -> Vec<MediaFormat> {
    #[derive(Deserialize)]
    struct Single {
        url: Option<String>,
        #[serde(flatten)]
        format: RawFormat,
    }
    let Ok(Single {
        url: Some(_),
        format,
    }) = serde_json::from_slice(raw_json)
    else {
        return Vec::new();
    };
    let Some(ext) = format.clean_ext() else {
        return Vec::new();
    };
    vec![MediaFormat {
        label: format!("Best quality ({})", ext.to_ascii_uppercase()),
        selector: "best/bestvideo+bestaudio".to_owned(),
        ext,
        size: info.filesize.or(info.filesize_approx),
        audio_only: false,
    }]
}

fn sanitize_title(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|ch| match ch {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = collapsed.trim_matches(['.', ' ']);
    if trimmed.is_empty() {
        "video".to_owned()
    } else {
        trimmed.chars().take(120).collect()
    }
}

fn build_formats(info: &RawInfo, has_ffmpeg: bool) -> Vec<MediaFormat> {
    let mut best_audio_size: Option<u64> = None;
    let mut best_audio_tbr: f64 = -1.0;
    // Whether it is H.264, and how large it is. The better of two is the greater one.
    let mut heights: BTreeMap<u32, (bool, Option<u64>)> = BTreeMap::new();
    let mut single_file_tiers: BTreeMap<u32, (String, Option<u64>)> = BTreeMap::new();
    let mut any_video = false;
    let side = if info.formats.iter().any(RawFormat::is_upright) {
        "width"
    } else {
        "height"
    };

    for format in &info.formats {
        if format.has_audio() && !format.has_video() {
            let tbr = format.tbr.unwrap_or(0.0);
            if tbr >= best_audio_tbr {
                best_audio_tbr = tbr;
                best_audio_size = format.estimated_size().or(best_audio_size);
            }
        }
        if format.has_video() {
            any_video = true;
            if let Some(height) = format.lines() {
                if has_ffmpeg || format.has_audio() {
                    let new = (format.is_common(), format.estimated_size());
                    heights
                        .entry(height)
                        .and_modify(|existing| *existing = new.max(*existing))
                        .or_insert(new);
                }
                if format.has_audio()
                    && let Some(ext) = format.clean_ext()
                {
                    let size = format.estimated_size();
                    single_file_tiers
                        .entry(height)
                        .and_modify(|(cur_ext, cur_size)| {
                            let prefer_new = (ext == "mp4" && cur_ext != "mp4")
                                || (ext == *cur_ext && size > *cur_size);
                            if prefer_new {
                                cur_ext.clone_from(&ext);
                                *cur_size = size;
                            }
                        })
                        .or_insert((ext, size));
                }
            }
        }
    }

    let mut out = Vec::new();
    if !any_video && !info.formats.is_empty() {
        let size = best_audio_size.or(info.filesize).or(info.filesize_approx);
        if has_ffmpeg {
            for (label, ext) in [
                ("Audio (M4A)", "m4a"),
                ("Audio (MP3)", "mp3"),
                ("Audio (Opus)", "opus"),
            ] {
                out.push(MediaFormat {
                    label: label.to_owned(),
                    selector: "bestaudio/best".to_owned(),
                    ext: ext.to_owned(),
                    size,
                    audio_only: true,
                });
            }
        } else {
            let ext = info
                .ext
                .as_deref()
                .map(str::to_ascii_lowercase)
                .filter(|e| !e.is_empty() && e.chars().all(|c| c.is_ascii_alphanumeric()))
                .unwrap_or_else(|| "m4a".to_owned());
            out.push(MediaFormat {
                label: "Best audio".to_owned(),
                selector: format!("bestaudio[ext={ext}]/bestaudio/best"),
                ext,
                size,
                audio_only: false,
            });
        }
        return out;
    }

    let top_single = single_file_tiers.values().next_back();
    let best_ext = if has_ffmpeg {
        "mp4".to_owned()
    } else if let Some((ext, _)) = top_single {
        ext.clone()
    } else {
        info.ext
            .as_deref()
            .map(str::to_ascii_lowercase)
            .filter(|e| !e.is_empty() && e.chars().all(|c| c.is_ascii_alphanumeric()))
            .unwrap_or_else(|| "mp4".to_owned())
    };
    let top_size = heights
        .values()
        .next_back()
        .and_then(|(_, size)| *size)
        .map(|video| video.saturating_add(best_audio_size.unwrap_or(0)))
        .or(info.filesize)
        .or(info.filesize_approx);

    out.push(MediaFormat {
        label: if has_ffmpeg {
            "Best quality (MP4)".to_owned()
        } else {
            format!("Best single-file quality ({})", best_ext.to_ascii_uppercase())
        },
        selector: if has_ffmpeg {
            "bestvideo[ext=mp4]+bestaudio[ext=m4a]/bestvideo[vcodec^=avc]+bestaudio[acodec^=mp4a]/best[ext=mp4]/bestvideo+bestaudio/best".to_owned()
        } else {
            format!("best[ext={best_ext}]")
        },
        ext: best_ext,
        size: top_size,
        audio_only: false,
    });

    if has_ffmpeg {
        for (tier, (_, video_size)) in heights.iter().rev().take(MOST_SIZES) {
            let total = video_size.map(|video| video.saturating_add(best_audio_size.unwrap_or(0)));
            out.push(MediaFormat {
                label: format!("{tier}p MP4"),
                selector: format!(
                    "bestvideo[{side}={tier}][vcodec^=avc]+bestaudio[ext=m4a]/bestvideo[{side}<={tier}][ext=mp4]+bestaudio[ext=m4a]/best[{side}<={tier}][ext=mp4]/bestvideo[{side}<={tier}]+bestaudio/best[{side}<={tier}]"
                ),
                ext: "mp4".to_owned(),
                size: total,
                audio_only: false,
            });
        }
        out.push(MediaFormat {
            label: "Best quality (MKV)".to_owned(),
            selector: "bestvideo+bestaudio/best".to_owned(),
            ext: "mkv".to_owned(),
            size: top_size,
            audio_only: false,
        });
        for (label, ext) in [
            ("Audio only (M4A)", "m4a"),
            ("Audio only (MP3)", "mp3"),
            ("Audio only (Opus)", "opus"),
        ] {
            out.push(MediaFormat {
                label: label.to_owned(),
                selector: "bestaudio/best".to_owned(),
                ext: ext.to_owned(),
                size: best_audio_size,
                audio_only: true,
            });
        }
    } else {
        for (tier, (ext, size)) in single_file_tiers.iter().rev().take(MOST_SIZES) {
            out.push(MediaFormat {
                label: format!("{tier}p ({})", ext.to_ascii_uppercase()),
                selector: format!("best[{side}<={tier}][ext={ext}]"),
                ext: ext.clone(),
                size: *size,
                audio_only: false,
            });
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_windows_unsafe_titles() {
        assert_eq!(
            sanitize_title("Episode 01: A/B? <Test>* \"Final\"..."),
            "Episode 01 A B Test Final"
        );
        assert_eq!(sanitize_title("   ...   "), "video");
    }

    #[test]
    fn curates_formats_with_bundled_ffmpeg() {
        let info = RawInfo {
            title: Some("Sample".to_owned()),
            ext: Some("mp4".to_owned()),
            filesize: None,
            filesize_approx: None,
            language: None,
            subtitles: None,
            automatic_captions: None,
            formats: vec![
                RawFormat {
                    width: None,
                    height: Some(1080),
                    ext: Some("mp4".to_owned()),
                    vcodec: Some("avc1".to_owned()),
                    acodec: Some("none".to_owned()),
                    filesize: Some(10_000_000),
                    filesize_approx: None,
                    tbr: Some(3000.0),
                },
                RawFormat {
                    width: None,
                    height: Some(720),
                    ext: Some("mp4".to_owned()),
                    vcodec: Some("avc1".to_owned()),
                    acodec: Some("none".to_owned()),
                    filesize: Some(5_000_000),
                    filesize_approx: None,
                    tbr: Some(1500.0),
                },
                RawFormat {
                    width: None,
                    height: None,
                    ext: Some("m4a".to_owned()),
                    vcodec: Some("none".to_owned()),
                    acodec: Some("mp4a".to_owned()),
                    filesize: Some(1_000_000),
                    filesize_approx: None,
                    tbr: Some(128.0),
                },
            ],
        };
        let formats = build_formats(&info, true);
        let labels: Vec<&str> = formats.iter().map(|f| f.label.as_str()).collect();
        assert_eq!(
            labels,
            vec![
                "Best quality (MP4)",
                "1080p MP4",
                "720p MP4",
                "Best quality (MKV)",
                "Audio only (M4A)",
                "Audio only (MP3)",
                "Audio only (Opus)",
            ]
        );
        assert_eq!(formats.get(1).and_then(|f| f.size), Some(11_000_000));
    }

    #[test]
    fn no_ffmpeg_matches_actual_container_extension() {
        let info = RawInfo {
            title: Some("WebM Only".to_owned()),
            ext: Some("webm".to_owned()),
            filesize: None,
            filesize_approx: None,
            language: None,
            subtitles: None,
            automatic_captions: None,
            formats: vec![RawFormat {
                width: None,
                height: Some(720),
                ext: Some("webm".to_owned()),
                vcodec: Some("vp9".to_owned()),
                acodec: Some("opus".to_owned()),
                filesize: Some(4_000_000),
                filesize_approx: None,
                tbr: Some(1200.0),
            }],
        };
        let formats = build_formats(&info, false);
        assert_eq!(formats.len(), 2);
        assert_eq!(formats.first().map(|f| f.ext.as_str()), Some("webm"));
        assert_eq!(
            formats.first().map(|f| f.selector.as_str()),
            Some("best[ext=webm]")
        );
        assert_eq!(formats.get(1).map(|f| f.ext.as_str()), Some("webm"));
        assert_eq!(
            formats.get(1).map(|f| f.selector.as_str()),
            Some("best[height<=720][ext=webm]")
        );
    }

    #[test]
    fn upright_videos_have_sizes_and_the_common_codec_counts() {
        let json = br#"{"title": "Short", "ext": "mp4", "formats": [
            {"width": 1080, "height": 1920, "ext": "webm", "vcodec": "vp9", "acodec": "none", "filesize": 9000},
            {"width": 1080, "height": 1920, "ext": "mp4", "vcodec": "avc1", "acodec": "none", "filesize": 5000},
            {"width": 606, "height": 1080, "ext": "mp4", "vcodec": "avc1", "acodec": "none", "filesize": 2000},
            {"ext": "m4a", "vcodec": "none", "acodec": "mp4a", "filesize": 100}
        ]}"#;
        let info = parse_info(json, true).unwrap().unwrap();
        let full = info.formats.get(1).unwrap();
        assert_eq!((full.label.as_str(), full.size), ("1080p MP4", Some(5100)));
        assert!(
            full.selector
                .starts_with("bestvideo[width=1080][vcodec^=avc]")
        );
        assert_eq!(info.formats.get(2).unwrap().label, "606p MP4");
    }

    #[test]
    fn subtitles_come_with_the_film_and_as_files() {
        let json = br#"{"title": "Clip", "ext": "mp4", "language": "de", "formats": [
            {"width": 1280, "height": 720, "ext": "mp4", "vcodec": "avc1", "acodec": "mp4a", "filesize": 9}],
            "subtitles": {"en": [{"ext": "vtt"}], "live_chat": []},
            "automatic_captions": {"de-orig": [], "fr": []}}"#;
        let info = parse_info(json, true).unwrap().unwrap();
        let first = info.formats.first().unwrap();
        assert!(first.selector.starts_with("subs:en;bestvideo"));
        let sound = info.formats.iter().find(|own| own.audio_only).unwrap();
        assert!(sound.selector.starts_with("bestaudio"));
        let files: Vec<_> = info
            .formats
            .iter()
            .filter(|own| own.label.starts_with("Subtitles"))
            .map(|own| (&*own.label, &*own.selector, &*own.ext))
            .collect();
        assert_eq!(
            files,
            [
                ("Subtitles (en)", "only-subs:en;", "en.srt"),
                (
                    "Subtitles (de, automatic)",
                    "only-subs:de-orig;",
                    "de-orig.srt"
                ),
            ]
        );
        let plain = parse_info(json, false).unwrap().unwrap();
        assert!(
            !plain
                .formats
                .iter()
                .any(|own| own.selector.contains("subs"))
        );
    }

    #[test]
    fn a_single_format_is_offered_as_it_is() {
        let json = br#"{"title": "Clip", "ext": "webm", "url": "https://a.org/clip.webm", "filesize_approx": 7}"#;
        let info = parse_info(json, true).unwrap().unwrap();
        assert_eq!(info.formats.len(), 1);
        let only = info.formats.first().unwrap();
        assert_eq!(
            (only.ext.as_str(), only.size, only.audio_only),
            ("webm", Some(7), false)
        );
        assert_eq!(parse_info(br#"{"title": "A list"}"#, true).unwrap(), None);
    }
}
