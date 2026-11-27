//! Media measurements retained across preflight runs while file stamps match.
use crate::chapter_preview::ChapterIndex;
use quark_project::{QuarkProject, preflight::Finding};
use quark_spec::types::AudioAttributes;
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(Debug, Clone, Copy)]
struct Measurement {
    ticks: u64,
    audio: Option<AudioAttributes>,
}

#[derive(Debug, Default)]
pub(crate) struct MediaCache {
    entries: HashMap<(PathBuf, bool), (u64, SystemTime, Measurement)>,
}

impl MediaCache {
    fn measure(&mut self, path: &str, audio: bool) -> Result<Measurement, String> {
        let path = Path::new(path.trim());
        let meta = fs::metadata(path).map_err(|e| e.to_string())?;
        let stamp = meta.modified().map_err(|e| e.to_string())?;
        let key = (path.to_owned(), audio);
        if let Some(&(size, mtime, value)) = self.entries.get(&key)
            && size == meta.len()
            && mtime == stamp
        {
            return Ok(value);
        }
        let value = if audio {
            let bytes = fs::read(path).map_err(|e| e.to_string())?;
            let info = quark_es::audio::analyze_audio_auto(&bytes).map_err(|e| e.to_string())?;
            Measurement {
                ticks: info.total_duration_ticks,
                audio: Some(info.to_audio_attributes([0, 0])),
            }
        } else {
            Measurement {
                ticks: ChapterIndex::default().duration(path)?,
                audio: None,
            }
        };
        self.entries.insert(key, (meta.len(), stamp, value));
        Ok(value)
    }
}

pub(crate) struct TrackTime<'a> {
    pub title: &'a str,
    pub label: &'a str,
    pub picture: u64,
    pub sound: u64,
}

pub(crate) struct SlotTrack<'a> {
    pub title: &'a quark_project::ProjectTitle,
    pub index: usize,
    pub attr: AudioAttributes,
}
pub(crate) struct TrackReport<'a> {
    pub durations: Vec<TrackTime<'a>>,
    pub conflicts: BTreeMap<(u8, usize), Vec<SlotTrack<'a>>>,
}
pub(crate) fn check<'a>(
    project: &'a QuarkProject,
    cache: &mut MediaCache,
    findings: &mut Vec<Finding>,
) -> TrackReport<'a> {
    let mut slots: BTreeMap<_, Vec<SlotTrack>> = BTreeMap::new();
    let mut times = Vec::new();
    for title in &project.titles {
        if title.audio_tracks.iter().all(|t| t.path.trim().is_empty()) {
            continue;
        }
        let picture = cache.measure(&title.video_path, false).ok();
        let assigned: Vec<_> = title
            .audio_tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| !t.path.trim().is_empty())
            .collect();
        let make_finding = |severity, message| Finding {
            severity,
            object: "title",
            id: title.id.clone(),
            field: "audio",
            button: None,
            path: None,
            message,
        };
        let layout = match title.audio_slots() {
            Ok(s) => s,
            Err(e) => {
                findings.push(make_finding("error", e));
                continue;
            }
        };
        for ((index, track), mapped) in assigned.into_iter().zip(layout) {
            let measured = match cache.measure(&track.path, true) {
                Ok(v) => v,
                Err(e) => {
                    if Path::new(track.path.trim()).is_file() {
                        findings.push(make_finding(
                            "error",
                            format!("Read audio {}: {e}", track.label),
                        ));
                    }
                    continue;
                }
            };
            let mut attr = measured.audio.expect("audio measurement");
            attr.language_code = track.language_code();
            for slot in mapped {
                slots
                    .entry((title.vts, slot + 1))
                    .or_default()
                    .push(SlotTrack { title, index, attr });
            }
            if let Some(video) = picture {
                times.push(TrackTime {
                    title: &title.name,
                    label: &track.label,
                    picture: video.ticks,
                    sound: measured.ticks,
                });
                // Allow ordinary audio frame rounding and sub-frame mux alignment.
                if video.ticks.abs_diff(measured.ticks) > 9000 {
                    let effect = if measured.ticks > video.ticks {
                        "Audio after the picture endpoint will be trimmed."
                    } else {
                        "Audio ends before the picture."
                    };
                    #[allow(clippy::cast_precision_loss)]
                    let message = format!(
                        "{} is {:.3} s; picture is {:.3} s. {effect}",
                        track.label,
                        measured.ticks as f64 / 90000.0,
                        video.ticks as f64 / 90000.0
                    );
                    findings.push(make_finding("warning", message));
                }
            }
        }
    }
    slots.retain(|_, tracks| {
        tracks
            .iter()
            .any(|t| !t.attr.compatible_slot(&tracks[0].attr))
    });
    for ((vts, slot), tracks) in &slots {
        findings.push(Finding {
            severity: "error",
            object: "title",
            id: tracks[0].title.id.clone(),
            field: "audioSlot",
            button: None,
            path: None,
            message: format!("VTS {vts} audio slot {slot} has incompatible track settings."),
        });
    }
    TrackReport {
        durations: times,
        conflicts: slots,
    }
}
