//! Fast build revision and output identity checks; media are identified by path,
//! byte length and modification time so opening a project never rereads a feature film.
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::time::UNIX_EPOCH;

use quark_json::JsonWriter;
use quark_project::QuarkProject;

struct Stamp(u64);

impl Stamp {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
    fn add(&mut self, bytes: &[u8]) {
        for b in (bytes.len() as u64).to_le_bytes().iter().chain(bytes) {
            self.0 ^= u64::from(*b);
            self.0 = self.0.wrapping_mul(0x0100_0000_01b3);
        }
    }
    fn finish(self) -> String {
        format!("v1-{:016x}", self.0)
    }
}

fn file_state(path: &Path) -> Option<(u64, u128)> {
    let meta = path.metadata().ok()?;
    if !meta.is_file() {
        return None;
    }
    Some((
        meta.len(),
        meta.modified()
            .ok()?
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_nanos(),
    ))
}

pub(crate) fn revision(project: &QuarkProject) -> (String, u64) {
    let mut stamp = Stamp::new();
    stamp.add(project.disc_inputs_json().as_bytes());
    let mut paths = BTreeSet::new();
    let mut streams = Vec::new();
    for title in &project.titles {
        streams.push(title.video_path.as_str());
        paths.insert(title.navigation_path.as_str());
        for track in title.audio_tracks.iter().chain(&title.subtitle_tracks) {
            streams.push(&track.path);
        }
    }
    for menu in &project.menus {
        streams.extend([menu.video_path.as_str(), menu.audio_path.as_str()]);
        paths.extend([
            menu.navigation_path.as_str(),
            menu.overlay_image_path.as_str(),
        ]);
        for (_, path) in &menu.alternate_overlays {
            paths.insert(path.as_str());
        }
    }
    paths.extend(streams.iter().copied());
    let mut lengths = BTreeMap::new();
    for p in paths.into_iter().filter(|p| !p.is_empty()) {
        stamp.add(p.as_bytes());
        if let Some((len, modified)) = file_state(Path::new(p)) {
            stamp.add(&len.to_le_bytes());
            stamp.add(&modified.to_le_bytes());
            lengths.insert(p, len);
        }
    }
    let stream_bytes = streams.into_iter().filter_map(|p| lengths.get(p)).sum();
    (stamp.finish(), stream_bytes)
}

fn output_stamp(path: &Path) -> Option<String> {
    let (bytes, modified) = file_state(path)?;
    Some(format!("{bytes}:{modified}"))
}

fn folder_stamp(dir: &Path) -> Option<String> {
    if !dir.join("VIDEO_TS.IFO").is_file() {
        return None;
    }
    let mut files = BTreeMap::new();
    for item in fs::read_dir(dir).ok()? {
        let path = item.ok()?.path();
        if path.extension().and_then(|s| s.to_str()).is_some_and(|s| {
            ["vob", "ifo", "bup"]
                .iter()
                .any(|e| s.eq_ignore_ascii_case(e))
        }) {
            files.insert(path.file_name()?.to_owned(), output_stamp(&path)?);
        }
    }
    let mut hash = Stamp::new();
    for (name, state) in files {
        hash.add(name.as_encoded_bytes());
        hash.add(state.as_bytes());
    }
    Some(hash.finish())
}

pub(crate) fn output_stamps(folder: &Path, iso: Option<&Path>) -> (Option<String>, Option<String>) {
    (folder_stamp(folder), iso.and_then(output_stamp))
}

pub(crate) fn inspect_outputs(folder: &Path, iso: Option<&Path>) -> String {
    let (folder, iso) = output_stamps(folder, iso);
    let mut w = JsonWriter::new();
    w.object(|o| {
        o.field("folder", folder.as_deref());
        o.field("iso", iso.as_deref());
    });
    w.finish()
}
