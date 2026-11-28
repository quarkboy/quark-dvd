//! Expandable, versioned DVD-Video authoring project schema (`.quark.json`),
//! serializer/deserializer, and headless disc build compiler.
//!
//! Studio-only authoring metadata (project notes, named scripts, named assets,
//! named menus/buttons, navigation link annotations, and UI preferences) is cleanly
//! separated from the compiled DVD-Video binary structures so the schema can evolve
//! without breaking disc builds.

pub mod bank_chapters;
pub mod json;
pub mod preflight;

use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use quark_es::mpeg2::analyze_mpeg2_video;
use quark_es::spu::{SpuEncodeConfig, encode_image_to_spu, encode_spu_packet, parse_sup_stream};
use quark_fs::{collect_extra_dir, write_dvd_iso_hybrid};
use quark_ifo::{CellSpec, DiscSpec, MenuSpec, TitleSpec, VtsSpec, compile_disc_with_progress};
use quark_mux::MuxSpuEvent;
use quark_spec::types::{PuoMask, VideoStandard};
use quark_spec::vm::VmCommand;
use quark_spec::vob::{ButtonInfo, Hli, HliGi};
use quark_verify::{VerificationReport, verify_video_ts};
use quark_vm::VmDomain;
use quark_vm::script::compile_script;

use crate::json::{JsonValue, json_escape, parse_json};

/// Current project schema version.
pub const PROJECT_SCHEMA_VERSION: u32 = 2;

/// Studio-only project metadata (never written to the DVD binary).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectMeta {
    /// Original disc selected during import, retained across saves and rebuilds.
    pub source_disc_path: String,
    pub name: String,
    pub author: String,
    pub description: String,
    pub notes: String,
}

impl Default for ProjectMeta {
    fn default() -> Self {
        Self {
            source_disc_path: String::new(),
            name: "Untitled DVD Project".to_string(),
            author: String::new(),
            description: String::new(),
            notes: String::new(),
        }
    }
}

/// Disc-wide mastering & authoring settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectSettings {
    pub volume_id: String,
    pub provider_id: String,
    pub standard: String,
    pub aspect: String,
    pub target_media: String,
    pub default_language: String,
    pub first_play_script: String,
    pub output_dir: String,
    pub iso_path: String,
    pub layer_break_pad_sectors: u32,
    pub layer_break_path: String,
    /// Region prohibition bitmask (`0x00` = Region-Free; bit `i` prohibits Region `i+1`).
    pub region_mask: u8,
    pub nbr_of_volumes: u16,
    pub volume_number: u16,
    pub disc_side: u8,
    /// Optional 2-letter ISO-3166 country code for `PTL_MAIT` (empty = omit unless a title sets a level).
    pub parental_country: String,
    /// Permit 4:3 Letterbox display on 16:9 video (`V_ATR`).
    pub permit_letterbox: bool,
    /// Permit 4:3 Pan-Scan display on 16:9 video (`V_ATR`).
    pub permit_pan_scan: bool,
    /// Optional host directory containing DVD-Video `JACKET_P` still pictures (`J00___5L/M/S.MP2`).
    pub jacket_p_dir: String,
    /// Optional host directory containing hybrid `DVD_ROM` files to include in the ISO/UDF image.
    pub dvd_rom_dir: String,
}

impl Default for ProjectSettings {
    fn default() -> Self {
        Self {
            volume_id: "QUARK_DVD".to_string(),
            provider_id: "QUARK-DVD STUDIO".to_string(),
            standard: "NTSC".to_string(),
            aspect: "16:9".to_string(),
            target_media: "DVD-5".to_string(),
            default_language: "en".to_string(),
            first_play_script: "jump_ss_vtsm(1, 1, 3);".to_string(),
            output_dir: "./authored-disc".to_string(),
            iso_path: "./authored-disc.iso".to_string(),
            layer_break_pad_sectors: 0,
            layer_break_path: "otp".to_string(),
            region_mask: 0,
            nbr_of_volumes: 1,
            volume_number: 1,
            disc_side: 1,
            parental_country: String::new(),
            permit_letterbox: true,
            permit_pan_scan: false,
            jacket_p_dir: String::new(),
            dvd_rom_dir: String::new(),
        }
    }
}

/// Named, categorized prepared media asset in the project's Asset Library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectAsset {
    pub id: String,
    pub name: String,
    pub category: String,
    pub path: String,
    pub folder: String,
    pub notes: String,
}

/// Named DVD-Script (`.qvm`) unit stored in the project file for reuse and readability.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedScript {
    pub id: String,
    pub name: String,
    pub domain: String,
    pub notes: String,
    pub source: String,
}

/// Interactive menu button (`BTN_IT` + studio-only name, preview graphic, and notes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectButton {
    pub id: u8,
    pub name: String,
    pub label: String,
    pub x1: u16,
    pub y1: u16,
    pub x2: u16,
    pub y2: u16,
    pub scheme: u8,
    pub up: u8,
    pub down: u8,
    pub left: u8,
    pub right: u8,
    pub auto_action: bool,
    pub command: String,
    pub image_path: String,
    pub notes: String,
}

/// Default 16-entry DVD-Video YCbCr CLUT (`0x00YYCbCr`).
pub const DEFAULT_PGC_CLUT: [u32; 16] = [
    0x0010_8080, // 0: Black
    0x00EB_8080, // 1: White
    0x00D2_9210, // 2: Gold / Yellow
    0x00AA_10A6, // 3: Cyan
    0x0051_F05A, // 4: Red
    0x0091_2236, // 5: Green
    0x0029_6EF0, // 6: Blue
    0x006B_DECA, // 7: Magenta
    0x0040_8080, // 8: Dark Gray
    0x0080_8080, // 9: Mid Gray
    0x00C0_8080, // 10: Light Gray
    0x00B8_9C28, // 11: Warm Amber
    0x0074_5CB8, // 12: Cornflower Blue
    0x009C_3848, // 13: Mint Green
    0x0066_D464, // 14: Coral
    0x0098_8488, // 15: Slate
];

/// Default 3 button highlight color schemes (`[select_color_contrast, action_color_contrast]`).
pub const DEFAULT_COLOR_SCHEMES: [[u32; 2]; 3] = [
    [0x2130_FFF0, 0x5120_FFF0],
    [0x3120_FFF0, 0x1320_FFF0],
    [0xE120_FFF0, 0x21E0_FFF0],
];

/// Original background and most recently rendered video for repeatable still artwork preparation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StillArtwork {
    pub source_video: String,
    pub prepared_video: String,
}

/// Named menu page (`VMGM` or `VTSM`) with studio metadata and DVD authoring parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectMenu {
    pub still_artwork: Option<StillArtwork>,
    pub language_unit: Option<u16>,
    pub bank_chapter_edits: Vec<bank_chapters::BankChapterEdit>,
    pub alternate_overlays: Vec<(u8, String)>,
    pub id: String,
    pub name: String,
    pub domain: String,
    pub vts: u8,
    pub menu_id: u8,
    pub still_time: u8,
    pub forced_selected_btn: u8,
    pub forced_activated_btn: u8,
    pub display_modes: String,
    pub uop_mask: u32,
    pub video_path: String,
    pub navigation_path: String,
    pub audio_path: String,
    pub background_image_path: String,
    pub overlay_image_path: String,
    pub pre_script: String,
    pub post_script: String,
    pub notes: String,
    pub clut: [u32; 16],
    pub color_schemes: [[u32; 2]; 3],
    pub buttons: Vec<ProjectButton>,
}

/// Named audio or subtitle track attached to a title.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackRef {
    pub physical_index: Option<u8>,
    pub label: String,
    pub language: String,
    pub path: String,
    /// DVD-Video `code_extension` (`1` = Normal, `2` = Visually Impaired / Large, `3` = Director's Comments / Children, `9` = Forced SPU, etc.).
    pub code_extension: u8,
    /// Audio `application_mode` (`0` = Unspecified, `1` = Karaoke, `2` = Surround).
    pub application_mode: u8,
    /// Subpicture display mode mapping (`"all"` | `"wide"` | `"letterbox"` | `"panscan"` | `"wide_lb"`).
    pub subp_modes: String,
}

/// Named chapter stop inside a title.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedChapter {
    pub name: String,
    pub gop_index: usize,
    /// Per-cell still pause in seconds (`0` = none, `1..=254` = seconds, `255` = infinite).
    pub still_time: u8,
    /// Seamless playback flag across the cell boundary.
    pub seamless: bool,
    /// Optional single DVD-VM command executed at the end of this cell.
    pub cell_cmd: String,
}

/// Named Title inside a VTS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectTitle {
    pub navigation_path: String,
    pub id: String,
    pub name: String,
    pub vts: u8,
    pub video_path: String,
    pub audio_tracks: Vec<TrackRef>,
    pub subtitle_tracks: Vec<TrackRef>,
    pub chapters: Vec<NamedChapter>,
    pub clut: [u32; 16],
    pub pre_script: String,
    pub post_script: String,
    pub uop_mask: u32,
    pub still_time: u8,
    pub pg_playback_mode: u8,
    pub next_pgc_nr: u16,
    pub prev_pgc_nr: u16,
    pub goup_pgc_nr: u16,
    pub parental_level: u8,
    pub notes: String,
}

/// Studio-only named link annotation for documenting navigation graph edges.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectLinkAnnotation {
    pub id: String,
    pub from_node: String,
    pub to_node: String,
    pub label: String,
    pub notes: String,
}

/// Studio owns the checkpoint schema. Preserve the validated JSON array across native loads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaybackRoutes(String);

/// Complete, expandable Quark DVD Studio project document (`.quark.json`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuarkProject {
    pub schema_version: u32,
    pub meta: ProjectMeta,
    pub settings: ProjectSettings,
    pub asset_folders: Vec<String>,
    pub assets: Vec<ProjectAsset>,
    pub scripts: Vec<NamedScript>,
    pub menus: Vec<ProjectMenu>,
    pub titles: Vec<ProjectTitle>,
    pub links: Vec<ProjectLinkAnnotation>,
    pub playback_routes: Option<PlaybackRoutes>,
}

impl Default for QuarkProject {
    fn default() -> Self {
        Self {
            schema_version: PROJECT_SCHEMA_VERSION,
            playback_routes: None,
            meta: ProjectMeta::default(),
            settings: ProjectSettings::default(),
            asset_folders: Vec::new(),
            assets: Vec::new(),
            scripts: vec![NamedScript {
                id: "script_fp".to_string(),
                name: "First-Play Boot".to_string(),
                domain: "fp".to_string(),
                notes: "Jumps directly to VTS 1 Root Menu on disc insertion.".to_string(),
                source: "jump_ss_vtsm(1, 1, 3);".to_string(),
            }],
            menus: vec![ProjectMenu {
                language_unit: None,
                still_artwork: None,
                bank_chapter_edits: Vec::new(),
                alternate_overlays: Vec::new(),
                id: "menu_root".to_string(),
                name: "Main Root Menu".to_string(),
                domain: "VTSM".to_string(),
                vts: 1,
                menu_id: 3,
                still_time: 255,
                forced_selected_btn: 0,
                forced_activated_btn: 0,
                display_modes: "single".to_string(),
                uop_mask: 0,
                video_path: String::new(),
                navigation_path: String::new(),
                audio_path: String::new(),
                background_image_path: String::new(),
                overlay_image_path: String::new(),
                pre_script: "set_hl_btn(1);".to_string(),
                post_script: "link_pgcn(1);".to_string(),
                notes: String::new(),
                clut: DEFAULT_PGC_CLUT,
                color_schemes: DEFAULT_COLOR_SCHEMES,
                buttons: vec![
                    ProjectButton {
                        id: 1,
                        name: "btn_play".to_string(),
                        label: "Play Feature".to_string(),
                        x1: 120,
                        y1: 150,
                        x2: 360,
                        y2: 204,
                        scheme: 1,
                        up: 2,
                        down: 2,
                        left: 1,
                        right: 1,
                        auto_action: false,
                        command: "JumpVTS_TT 1".to_string(),
                        image_path: String::new(),
                        notes: String::new(),
                    },
                    ProjectButton {
                        id: 2,
                        name: "btn_restart".to_string(),
                        label: "Restart Menu".to_string(),
                        x1: 120,
                        y1: 230,
                        x2: 360,
                        y2: 284,
                        scheme: 1,
                        up: 1,
                        down: 1,
                        left: 2,
                        right: 2,
                        auto_action: false,
                        command: "LinkPGCN 1".to_string(),
                        image_path: String::new(),
                        notes: String::new(),
                    },
                ],
            }],
            titles: vec![ProjectTitle {
                navigation_path: String::new(),
                id: "title_main".to_string(),
                name: "Main Feature".to_string(),
                vts: 1,
                video_path: String::new(),
                audio_tracks: Vec::new(),
                subtitle_tracks: Vec::new(),
                chapters: vec![NamedChapter {
                    name: "Chapter 1".to_string(),
                    gop_index: 0,
                    still_time: 0,
                    seamless: false,
                    cell_cmd: String::new(),
                }],
                clut: DEFAULT_PGC_CLUT,
                pre_script: String::new(),
                post_script: "call_ss_vtsm(3, 1);".to_string(),
                uop_mask: 0,
                still_time: 0,
                pg_playback_mode: 0,
                next_pgc_nr: 0,
                prev_pgc_nr: 0,
                goup_pgc_nr: 0,
                parental_level: 0,
                notes: String::new(),
            }],
            links: vec![ProjectLinkAnnotation {
                id: "link_fp_root".to_string(),
                from_node: "FP".to_string(),
                to_node: "VTSM:1:1".to_string(),
                label: "Boot to Main Menu".to_string(),
                notes: String::new(),
            }],
        }
    }
}

/// Strips Windows verbatim UNC prefixes (`\\?\C:\...` -> `C:\...`, `\\?\UNC\...` -> `\\...`)
/// produced by `fs::canonicalize` so paths work cleanly with `ffmpeg`, `vspipe`, and UI fields.
pub fn clean_display_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        raw.into_owned()
    }
}

impl QuarkProject {
    /// Loads a `.quark.json` project file from disk (supports both schema v2 and legacy v1).
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = fs::read_to_string(path).map_err(|e| format!("read {}: {e}", path.display()))?;
        Self::from_json_str(&text)
    }

    /// All distinct assigned media paths, including library files and editor artwork.
    pub fn media_paths(&self) -> std::collections::BTreeSet<&str> {
        let mut paths = std::collections::BTreeSet::new();
        paths.extend(self.assets.iter().map(|a| a.path.as_str()));
        for t in &self.titles {
            paths.extend([t.video_path.as_str(), t.navigation_path.as_str()]);
            paths.extend(
                t.audio_tracks
                    .iter()
                    .chain(&t.subtitle_tracks)
                    .map(|track| track.path.as_str()),
            );
        }
        for m in &self.menus {
            paths.extend([
                m.video_path.as_str(),
                m.audio_path.as_str(),
                m.navigation_path.as_str(),
                m.background_image_path.as_str(),
                m.overlay_image_path.as_str(),
            ]);
            if let Some(art) = &m.still_artwork {
                paths.extend([art.source_video.as_str(), art.prepared_video.as_str()]);
            }
            paths.extend(m.alternate_overlays.iter().map(|(_, path)| path.as_str()));
            paths.extend(m.buttons.iter().map(|b| b.image_path.as_str()));
        }
        paths.remove("");
        paths
    }

    /// Resolves project-relative media and output paths for a build, leaving serialized projects portable.
    pub fn resolve_paths(&mut self, base: &Path) {
        let resolve = |s: &mut String| {
            let raw = s.trim();
            // Keep a disconnected drive or UNC share recognizable when a project
            // authored on Windows is opened on another platform.
            let bytes = raw.as_bytes();
            let windows_absolute = raw.starts_with(r"\\")
                || (bytes.len() >= 3
                    && bytes[0].is_ascii_alphabetic()
                    && bytes[1] == b':'
                    && matches!(bytes[2], b'/' | b'\\'));
            if !raw.is_empty() && !windows_absolute && Path::new(raw).is_relative() {
                let path = base.join(raw);
                *s = clean_display_path(&path.canonicalize().unwrap_or(path));
            }
        };
        // The original importer recorded a path relative to the process that imported
        // the disc. Recover it when the project still lives below that working tree.
        let recorded = Path::new(&self.meta.source_disc_path);
        if recorded.is_relative()
            && !recorded.as_os_str().is_empty()
            && self.meta.description.strip_prefix("Imported from ")
                == Some(self.meta.source_disc_path.as_str())
            && let Some(found) = base
                .ancestors()
                .map(|p| p.join(recorded))
                .find(|p| p.exists())
        {
            self.meta.source_disc_path = clean_display_path(&found.canonicalize().unwrap_or(found));
        }
        resolve(&mut self.meta.source_disc_path);
        for asset in &mut self.assets {
            resolve(&mut asset.path);
        }
        for menu in &mut self.menus {
            resolve(&mut menu.video_path);
            resolve(&mut menu.navigation_path);
            resolve(&mut menu.audio_path);
            for (_, path) in &mut menu.alternate_overlays {
                resolve(path);
            }
            resolve(&mut menu.background_image_path);
            if let Some(art) = &mut menu.still_artwork {
                resolve(&mut art.source_video);
                resolve(&mut art.prepared_video);
            }
            resolve(&mut menu.overlay_image_path);
            for button in &mut menu.buttons {
                resolve(&mut button.image_path);
            }
        }
        for title in &mut self.titles {
            resolve(&mut title.video_path);
            resolve(&mut title.navigation_path);
            for track in title
                .audio_tracks
                .iter_mut()
                .chain(&mut title.subtitle_tracks)
            {
                resolve(&mut track.path);
            }
        }
        resolve(&mut self.settings.output_dir);
        resolve(&mut self.settings.iso_path);
    }

    pub fn iso_target(&self) -> Option<&Path> {
        let path = self.settings.iso_path.trim();
        (!path.is_empty()).then(|| Path::new(path))
    }

    /// Saves this project document as formatted `.quark.json`.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|e| format!("create dir: {e}"))?;
        }
        fs::write(path, self.to_json_pretty()).map_err(|e| format!("write {}: {e}", path.display()))
    }

    /// Parses either a schema v2 structured project or a legacy v1 Studio project JSON.
    pub fn from_json_str(text: &str) -> Result<Self, String> {
        let root = parse_json(text)?;
        if let Some(value) = root.get("schemaVersion") {
            match value.as_u64() {
                Some(1 | 2) => (),
                _ => return Err(format!("unsupported project schemaVersion {value:?}")),
            }
        }
        validate_project_numbers(&root)?;
        if root
            .get("playbackRoutes")
            .is_some_and(|v| v.as_array().is_none())
        {
            return Err("playbackRoutes must be an array".into());
        }
        if root.get("settings").is_some() || root.get_u64("schemaVersion") == Some(2) {
            Ok(parse_v2_project(&root))
        } else {
            Ok(parse_v1_project(&root))
        }
    }

    /// Serializes this project to clean, git-friendly formatted JSON (`schemaVersion: 2`).
    pub fn to_json_pretty(&self) -> String {
        self.serialize_project(true)
    }

    /// Inputs used for the build fingerprint omit playback tests, which do not alter the DVD.
    pub fn disc_inputs_json(&self) -> String {
        self.serialize_project(false)
    }

    fn serialize_project(&self, include_routes: bool) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "{{");
        let _ = writeln!(out, "  \"schemaVersion\": {},", self.schema_version);
        let _ = writeln!(out, "  \"meta\": {{");
        let _ = writeln!(out, "    \"name\": \"{}\",", json_escape(&self.meta.name));
        let _ = writeln!(
            out,
            "    \"author\": \"{}\",",
            json_escape(&self.meta.author)
        );
        let _ = writeln!(
            out,
            "    \"description\": \"{}\",",
            json_escape(&self.meta.description)
        );
        if !self.meta.source_disc_path.is_empty() {
            let _ = writeln!(
                out,
                "    \"sourceDiscPath\": \"{}\",",
                json_escape(&self.meta.source_disc_path)
            );
        }
        let _ = writeln!(out, "    \"notes\": \"{}\"", json_escape(&self.meta.notes));
        let _ = writeln!(out, "  }},");

        let _ = writeln!(out, "  \"settings\": {{");
        let _ = writeln!(
            out,
            "    \"volumeId\": \"{}\",",
            json_escape(&self.settings.volume_id)
        );
        let _ = writeln!(
            out,
            "    \"providerId\": \"{}\",",
            json_escape(&self.settings.provider_id)
        );
        let _ = writeln!(
            out,
            "    \"standard\": \"{}\",",
            json_escape(&self.settings.standard)
        );
        let _ = writeln!(
            out,
            "    \"aspect\": \"{}\",",
            json_escape(&self.settings.aspect)
        );
        let _ = writeln!(
            out,
            "    \"targetMedia\": \"{}\",",
            json_escape(&self.settings.target_media)
        );
        let _ = writeln!(
            out,
            "    \"defaultLanguage\": \"{}\",",
            json_escape(&self.settings.default_language)
        );
        let _ = writeln!(
            out,
            "    \"firstPlayScript\": \"{}\",",
            json_escape(&self.settings.first_play_script)
        );
        let _ = writeln!(
            out,
            "    \"outputDir\": \"{}\",",
            json_escape(&self.settings.output_dir)
        );
        let _ = writeln!(
            out,
            "    \"isoPath\": \"{}\",",
            json_escape(&self.settings.iso_path)
        );
        let _ = writeln!(
            out,
            "    \"layerBreakPadSectors\": {},",
            self.settings.layer_break_pad_sectors
        );
        let _ = writeln!(
            out,
            "    \"layerBreakPath\": \"{}\",",
            json_escape(&self.settings.layer_break_path)
        );
        let _ = writeln!(out, "    \"regionMask\": {},", self.settings.region_mask);
        let _ = writeln!(
            out,
            "    \"nbrOfVolumes\": {},",
            self.settings.nbr_of_volumes
        );
        let _ = writeln!(
            out,
            "    \"volumeNumber\": {},",
            self.settings.volume_number
        );
        let _ = writeln!(out, "    \"discSide\": {},", self.settings.disc_side);
        let _ = writeln!(
            out,
            "    \"parentalCountry\": \"{}\",",
            json_escape(&self.settings.parental_country)
        );
        let _ = writeln!(
            out,
            "    \"permitLetterbox\": {},",
            self.settings.permit_letterbox
        );
        let _ = writeln!(
            out,
            "    \"permitPanScan\": {},",
            self.settings.permit_pan_scan
        );
        let _ = writeln!(
            out,
            "    \"jacketPDir\": \"{}\",",
            json_escape(&self.settings.jacket_p_dir)
        );
        let _ = writeln!(
            out,
            "    \"dvdRomDir\": \"{}\"",
            json_escape(&self.settings.dvd_rom_dir)
        );
        let _ = writeln!(out, "  }},");

        let _ = write!(out, "  \"assetFolders\": [");
        for (i, f) in self.asset_folders.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let _ = write!(out, "\"{}\"", json_escape(f));
        }
        let _ = writeln!(out, "],");

        let _ = write!(out, "  \"assets\": [");
        for (i, a) in self.assets.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let _ = write!(
                out,
                "\n    {{\"id\":\"{}\",\"name\":\"{}\",\"category\":\"{}\",\"path\":\"{}\",\"folder\":\"{}\",\"notes\":\"{}\"}}",
                json_escape(&a.id),
                json_escape(&a.name),
                json_escape(&a.category),
                json_escape(&a.path),
                json_escape(&a.folder),
                json_escape(&a.notes)
            );
        }
        let _ = writeln!(out, "\n  ],");

        let _ = write!(out, "  \"scripts\": [");
        for (i, s) in self.scripts.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let _ = write!(
                out,
                "\n    {{\"id\":\"{}\",\"name\":\"{}\",\"domain\":\"{}\",\"notes\":\"{}\",\"source\":\"{}\"}}",
                json_escape(&s.id),
                json_escape(&s.name),
                json_escape(&s.domain),
                json_escape(&s.notes),
                json_escape(&s.source)
            );
        }
        let _ = writeln!(out, "\n  ],");

        let _ = write!(out, "  \"menus\": [");
        for (i, m) in self.menus.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let _ = write!(
                out,
                "\n    {{\"id\":\"{}\",\"name\":\"{}\",\"domain\":\"{}\",\"vts\":{},\"menuId\":{},\"languageUnit\":{},{}{}\"alternateOverlays\":[{}],\"stillTime\":{},\"forcedSelectedBtn\":{},\"forcedActivatedBtn\":{},\"displayModes\":\"{}\",\"uopMask\":{},\"videoPath\":\"{}\",\"navigationPath\":\"{}\",\"audioPath\":\"{}\",\"backgroundImagePath\":\"{}\",\"overlayImagePath\":\"{}\",\"preScript\":\"{}\",\"postScript\":\"{}\",\"notes\":\"{}\",\"clut\":[{}],\"colorSchemes\":[[{},{}],[{},{}],[{},{}]],\"buttons\":[",
                json_escape(&m.id),
                json_escape(&m.name),
                json_escape(&m.domain),
                m.vts,
                m.menu_id,
                m.language_unit.map_or("null".into(), |v| v.to_string()),
                m.still_artwork
                    .as_ref()
                    .map_or_else(String::new, |art| format!(
                        "\"stillArtwork\":{{\"sourceVideo\":\"{}\",\"preparedVideo\":\"{}\"}},",
                        json_escape(&art.source_video),
                        json_escape(&art.prepared_video)
                    )),
                if m.bank_chapter_edits.is_empty() {
                    String::new()
                } else {
                    let rows = m.bank_chapter_edits.iter().map(|edit| {
                        let bank_chapters::BankChapter {group,button,title,part} = edit.source;
                        format!(r#"{{"group":{group},"button":{button},"title":{title},"part":{part},"target":{}}}"#,edit.target)
                    }).collect::<Vec<_>>().join(",");
                    format!(r#""bankChapterEdits":[{rows}],"#)
                },
                m.alternate_overlays
                    .iter()
                    .map(|(idx, path)| format!(
                        r#"{{"index":{idx},"path":"{}"}}"#,
                        json_escape(path)
                    ))
                    .collect::<Vec<_>>()
                    .join(","),
                m.still_time,
                m.forced_selected_btn,
                m.forced_activated_btn,
                json_escape(&m.display_modes),
                m.uop_mask,
                json_escape(&m.video_path),
                json_escape(&m.navigation_path),
                json_escape(&m.audio_path),
                json_escape(&m.background_image_path),
                json_escape(&m.overlay_image_path),
                json_escape(&m.pre_script),
                json_escape(&m.post_script),
                json_escape(&m.notes),
                m.clut
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(","),
                m.color_schemes[0][0],
                m.color_schemes[0][1],
                m.color_schemes[1][0],
                m.color_schemes[1][1],
                m.color_schemes[2][0],
                m.color_schemes[2][1],
            );
            for (bi, b) in m.buttons.iter().enumerate() {
                if bi > 0 {
                    out.push(',');
                }
                let _ = write!(
                    out,
                    "{{\"id\":{},\"name\":\"{}\",\"label\":\"{}\",\"x1\":{},\"y1\":{},\"x2\":{},\"y2\":{},\"scheme\":{},\"up\":{},\"down\":{},\"left\":{},\"right\":{},\"autoAction\":{},\"command\":\"{}\",\"imagePath\":\"{}\",\"notes\":\"{}\"}}",
                    b.id,
                    json_escape(&b.name),
                    json_escape(&b.label),
                    b.x1,
                    b.y1,
                    b.x2,
                    b.y2,
                    b.scheme,
                    b.up,
                    b.down,
                    b.left,
                    b.right,
                    b.auto_action,
                    json_escape(&b.command),
                    json_escape(&b.image_path),
                    json_escape(&b.notes)
                );
            }
            out.push_str("]}");
        }
        let _ = writeln!(out, "\n  ],");

        let _ = write!(out, "  \"titles\": [");
        for (i, t) in self.titles.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let _ = write!(
                out,
                "\n    {{\"id\":\"{}\",\"name\":\"{}\",\"vts\":{},\"videoPath\":\"{}\",\"navigationPath\":\"{}\",\"preScript\":\"{}\",\"postScript\":\"{}\",\"uopMask\":{},\"stillTime\":{},\"pgPlaybackMode\":{},\"nextPgcNr\":{},\"prevPgcNr\":{},\"goupPgcNr\":{},\"parentalLevel\":{},\"notes\":\"{}\",\"clut\":[{}],\"audioTracks\":[",
                json_escape(&t.id),
                json_escape(&t.name),
                t.vts,
                json_escape(&t.video_path),
                json_escape(&t.navigation_path),
                json_escape(&t.pre_script),
                json_escape(&t.post_script),
                t.uop_mask,
                t.still_time,
                t.pg_playback_mode,
                t.next_pgc_nr,
                t.prev_pgc_nr,
                t.goup_pgc_nr,
                t.parental_level,
                json_escape(&t.notes),
                t.clut
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
            );
            for (ai, tr) in t.audio_tracks.iter().enumerate() {
                if ai > 0 {
                    out.push(',');
                }
                let _ = write!(
                    out,
                    "{{\"physicalIndex\":{},\"label\":\"{}\",\"language\":\"{}\",\"path\":\"{}\",\"codeExtension\":{},\"applicationMode\":{},\"subpModes\":\"{}\"}}",
                    tr.physical_index.map_or("null".into(), |n| n.to_string()),
                    json_escape(&tr.label),
                    json_escape(&tr.language),
                    json_escape(&tr.path),
                    tr.code_extension,
                    tr.application_mode,
                    json_escape(&tr.subp_modes)
                );
            }
            out.push_str("],\"subtitleTracks\":[");
            for (si, tr) in t.subtitle_tracks.iter().enumerate() {
                if si > 0 {
                    out.push(',');
                }
                let _ = write!(
                    out,
                    "{{\"physicalIndex\":{},\"label\":\"{}\",\"language\":\"{}\",\"path\":\"{}\",\"codeExtension\":{},\"applicationMode\":{},\"subpModes\":\"{}\"}}",
                    tr.physical_index.map_or("null".into(), |n| n.to_string()),
                    json_escape(&tr.label),
                    json_escape(&tr.language),
                    json_escape(&tr.path),
                    tr.code_extension,
                    tr.application_mode,
                    json_escape(&tr.subp_modes)
                );
            }
            out.push_str("],\"chapters\":[");
            for (ci, ch) in t.chapters.iter().enumerate() {
                if ci > 0 {
                    out.push(',');
                }
                let _ = write!(
                    out,
                    "{{\"name\":\"{}\",\"gopIndex\":{},\"stillTime\":{},\"seamless\":{},\"cellCmd\":\"{}\"}}",
                    json_escape(&ch.name),
                    ch.gop_index,
                    ch.still_time,
                    ch.seamless,
                    json_escape(&ch.cell_cmd)
                );
            }
            out.push_str("]}");
        }
        let _ = writeln!(out, "\n  ],");

        let _ = write!(out, "  \"links\": [");
        for (i, l) in self.links.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let _ = write!(
                out,
                "\n    {{\"id\":\"{}\",\"fromNode\":\"{}\",\"toNode\":\"{}\",\"label\":\"{}\",\"notes\":\"{}\"}}",
                json_escape(&l.id),
                json_escape(&l.from_node),
                json_escape(&l.to_node),
                json_escape(&l.label),
                json_escape(&l.notes)
            );
        }
        out.push_str("\n  ]");
        if include_routes && let Some(routes) = &self.playback_routes {
            let _ = write!(out, ",\n  \"playbackRoutes\": {}", routes.0);
        }
        out.push_str("\n}\n");
        out
    }
}

fn parse_button(v: &JsonValue, fallback_id: u8) -> ProjectButton {
    let id = v.get_u64("id").map_or(fallback_id, |n| n as u8);
    ProjectButton {
        id,
        name: v
            .get_str("name")
            .map_or_else(|| format!("btn_{id}"), str::to_string),
        label: v
            .get_str("label")
            .map_or_else(|| format!("Button {id}"), str::to_string),
        x1: v.get_u64("x1").unwrap_or(100) as u16,
        y1: v.get_u64("y1").unwrap_or(100) as u16,
        x2: v.get_u64("x2").unwrap_or(300) as u16,
        y2: v.get_u64("y2").unwrap_or(150) as u16,
        scheme: v.get_u64("scheme").unwrap_or(1) as u8,
        up: v.get_u64("up").unwrap_or(u64::from(id)) as u8,
        down: v.get_u64("down").unwrap_or(u64::from(id)) as u8,
        left: v.get_u64("left").unwrap_or(u64::from(id)) as u8,
        right: v.get_u64("right").unwrap_or(u64::from(id)) as u8,
        auto_action: v.get_bool("autoAction").unwrap_or(false),
        command: v
            .get_str("command")
            .map_or_else(|| "JumpVTS_TT 1".to_string(), str::to_string),
        image_path: v.get_str("imagePath").unwrap_or_default().to_string(),
        notes: v.get_str("notes").unwrap_or_default().to_string(),
    }
}

fn parse_v1_project(root: &JsonValue) -> QuarkProject {
    let mut proj = QuarkProject::default();
    if let Some(s) = root.get_str("volumeId") {
        proj.settings.volume_id = s.to_string();
    }
    if let Some(s) = root.get_str("standard") {
        proj.settings.standard = s.to_string();
    }
    if let Some(s) = root.get_str("outputDir") {
        proj.settings.output_dir = s.to_string();
    }
    if let Some(s) = root.get_str("isoPath") {
        proj.settings.iso_path = s.to_string();
    }
    if let Some(t) = proj.titles.first_mut() {
        if let Some(s) = root.get_str("videoPath") {
            t.video_path = s.to_string();
        }
        if let Some(s) = root.get_str("audioPath")
            && !s.is_empty()
        {
            t.audio_tracks.push(TrackRef {
                physical_index: None,
                label: "Main Audio".to_string(),
                language: "en".to_string(),
                path: s.to_string(),
                code_extension: 1,
                application_mode: 0,
                subp_modes: "all".to_string(),
            });
        }
        if let Some(s) = root.get_str("subpPath")
            && !s.is_empty()
        {
            t.subtitle_tracks.push(TrackRef {
                physical_index: None,
                label: "Subtitles 1".to_string(),
                language: "en".to_string(),
                path: s.to_string(),
                code_extension: 1,
                application_mode: 0,
                subp_modes: "all".to_string(),
            });
        }
    }
    if let Some(m) = proj.menus.first_mut() {
        if let Some(s) = root.get_str("menuVideoPath") {
            m.video_path = s.to_string();
        }
        if let Some(s) = root.get_str("menuBackgroundImage") {
            m.background_image_path = s.to_string();
        }
        if let Some(s) = root.get_str("menuOverlayImage") {
            m.overlay_image_path = s.to_string();
        }
        if let Some(btns) = root.get("buttons").and_then(JsonValue::as_array) {
            m.buttons = btns
                .iter()
                .enumerate()
                .map(|(i, b)| parse_button(b, (i + 1) as u8))
                .collect();
        }
    }
    if let Some(folders) = root.get("assetFolders").and_then(JsonValue::as_array) {
        proj.asset_folders = folders
            .iter()
            .filter_map(JsonValue::as_str)
            .map(str::to_string)
            .collect();
    }
    if let Some(assets) = root.get("assets").and_then(JsonValue::as_array) {
        proj.assets = assets
            .iter()
            .enumerate()
            .map(|(i, a)| ProjectAsset {
                id: a
                    .get_str("id")
                    .map_or_else(|| format!("asset_{i}"), str::to_string),
                name: a.get_str("name").unwrap_or_default().to_string(),
                category: a.get_str("category").unwrap_or("video").to_string(),
                path: a.get_str("path").unwrap_or_default().to_string(),
                folder: a.get_str("folder").unwrap_or_default().to_string(),
                notes: a.get_str("notes").unwrap_or_default().to_string(),
            })
            .collect();
    }
    proj
}

fn validate_project_numbers(root: &JsonValue) -> Result<(), String> {
    fn fields(value: &JsonValue, names: &[&str], max: u64) -> Result<(), String> {
        for &name in names {
            if let Some(raw) = value.get(name)
                && raw.as_u64().is_none_or(|v| v > max)
            {
                return Err(format!("{name} must be a whole number from 0 to {max}"));
            }
        }
        Ok(())
    }
    fn items<'a>(value: &'a JsonValue, name: &str) -> &'a [JsonValue] {
        value
            .get(name)
            .and_then(JsonValue::as_array)
            .unwrap_or_default()
    }
    fn buttons(owner: &JsonValue) -> Result<(), String> {
        for b in items(owner, "buttons") {
            fields(
                b,
                &["id", "scheme", "up", "down", "left", "right"],
                u64::from(u8::MAX),
            )?;
            fields(b, &["x1", "y1", "x2", "y2"], u64::from(u16::MAX))?;
        }
        Ok(())
    }
    buttons(root)?;
    for owner in items(root, "menus").iter().chain(items(root, "titles")) {
        fields(owner, &["vts", "menuId", "stillTime"], u64::from(u8::MAX))?;
        buttons(owner)?;
        for ch in items(owner, "chapters") {
            fields(ch, &["gopIndex"], u64::from(u32::MAX))?;
        }
        for color in items(owner, "clut").iter().chain(
            items(owner, "colorSchemes")
                .iter()
                .filter_map(JsonValue::as_array)
                .flatten(),
        ) {
            if color.as_u64().is_none_or(|n| n > u64::from(u32::MAX)) {
                return Err("palette and highlight colors must be unsigned 32-bit integers".into());
            }
        }
    }
    Ok(())
}

fn parse_v2_project(root: &JsonValue) -> QuarkProject {
    let mut proj = QuarkProject {
        playback_routes: root
            .get("playbackRoutes")
            .filter(|v| v.as_array().is_some())
            .map(|v| PlaybackRoutes(quark_json::to_json_string(v))),
        schema_version: root
            .get_u64("schemaVersion")
            .unwrap_or(u64::from(PROJECT_SCHEMA_VERSION)) as u32,
        ..QuarkProject::default()
    };

    if let Some(meta) = root.get("meta") {
        proj.meta = ProjectMeta {
            source_disc_path: meta
                .get_str("sourceDiscPath")
                .or_else(|| {
                    // Studio's original importer saved the source in its generated description.
                    (meta.get_str("notes")?
                        == "Demuxed elementary streams are stored in ./assets/.")
                        .then(|| meta.get_str("description")?.strip_prefix("Imported from "))
                        .flatten()
                })
                .unwrap_or_default()
                .to_owned(),
            name: meta
                .get_str("name")
                .unwrap_or("Untitled DVD Project")
                .to_string(),
            author: meta.get_str("author").unwrap_or_default().to_string(),
            description: meta.get_str("description").unwrap_or_default().to_string(),
            notes: meta.get_str("notes").unwrap_or_default().to_string(),
        };
    }
    if let Some(s) = root.get("settings") {
        proj.settings = ProjectSettings {
            volume_id: s.get_str("volumeId").unwrap_or("QUARK_DVD").to_string(),
            provider_id: s
                .get_str("providerId")
                .unwrap_or("QUARK-DVD STUDIO")
                .to_string(),
            standard: s.get_str("standard").unwrap_or("NTSC").to_string(),
            aspect: s.get_str("aspect").unwrap_or("16:9").to_string(),
            target_media: s.get_str("targetMedia").unwrap_or("DVD-5").to_string(),
            default_language: s.get_str("defaultLanguage").unwrap_or("en").to_string(),
            first_play_script: s
                .get_str("firstPlayScript")
                .unwrap_or("jump_ss_vtsm(1, 1, 3);")
                .to_string(),
            output_dir: s
                .get_str("outputDir")
                .unwrap_or("./authored-disc")
                .to_string(),
            iso_path: s.get_str("isoPath").unwrap_or_default().to_string(),
            layer_break_pad_sectors: s.get_u64("layerBreakPadSectors").unwrap_or(0) as u32,
            layer_break_path: s.get_str("layerBreakPath").unwrap_or("otp").to_string(),
            region_mask: s.get_u64("regionMask").unwrap_or(0) as u8,
            nbr_of_volumes: s.get_u64("nbrOfVolumes").unwrap_or(1).max(1) as u16,
            volume_number: s.get_u64("volumeNumber").unwrap_or(1).max(1) as u16,
            disc_side: s.get_u64("discSide").unwrap_or(1).clamp(1, 2) as u8,
            parental_country: s.get_str("parentalCountry").unwrap_or_default().to_string(),
            permit_letterbox: s.get_bool("permitLetterbox").unwrap_or(true),
            permit_pan_scan: s.get_bool("permitPanScan").unwrap_or(false),
            jacket_p_dir: s.get_str("jacketPDir").unwrap_or_default().to_string(),
            dvd_rom_dir: s.get_str("dvdRomDir").unwrap_or_default().to_string(),
        };
    }
    if let Some(folders) = root.get("assetFolders").and_then(JsonValue::as_array) {
        proj.asset_folders = folders
            .iter()
            .filter_map(JsonValue::as_str)
            .map(str::to_string)
            .collect();
    }
    if let Some(assets) = root.get("assets").and_then(JsonValue::as_array) {
        proj.assets = assets
            .iter()
            .enumerate()
            .map(|(i, a)| ProjectAsset {
                id: a
                    .get_str("id")
                    .map_or_else(|| format!("asset_{i}"), str::to_string),
                name: a.get_str("name").unwrap_or_default().to_string(),
                category: a.get_str("category").unwrap_or("video").to_string(),
                path: a.get_str("path").unwrap_or_default().to_string(),
                folder: a.get_str("folder").unwrap_or_default().to_string(),
                notes: a.get_str("notes").unwrap_or_default().to_string(),
            })
            .collect();
    }
    if let Some(scripts) = root.get("scripts").and_then(JsonValue::as_array) {
        proj.scripts = scripts
            .iter()
            .enumerate()
            .map(|(i, s)| NamedScript {
                id: s
                    .get_str("id")
                    .map_or_else(|| format!("script_{i}"), str::to_string),
                name: s.get_str("name").unwrap_or("Script").to_string(),
                domain: s.get_str("domain").unwrap_or("fp").to_string(),
                notes: s.get_str("notes").unwrap_or_default().to_string(),
                source: s.get_str("source").unwrap_or_default().to_string(),
            })
            .collect();
    }
    if let Some(menus) = root.get("menus").and_then(JsonValue::as_array) {
        proj.menus = menus
            .iter()
            .enumerate()
            .map(|(i, m)| ProjectMenu {
                language_unit: m.get_u64("languageUnit").and_then(|n| n.try_into().ok()),
                still_artwork: m.get("stillArtwork").and_then(|art| {
                    Some(StillArtwork {
                        source_video: art.get_str("sourceVideo")?.into(),
                        prepared_video: art.get_str("preparedVideo")?.into(),
                    })
                }),
                bank_chapter_edits: m
                    .get_array("bankChapterEdits")
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|row| {
                        let source = bank_chapters::BankChapter {
                            group: row.get_u64("group")?.try_into().ok()?,
                            button: row.get_u64("button")?.try_into().ok()?,
                            title: row.get_u64("title")?.try_into().ok()?,
                            part: row.get_u64("part")?.try_into().ok()?,
                        };
                        let target = row.get_u64("target")?.try_into().ok()?;
                        (1..=1023)
                            .contains(&target)
                            .then_some(bank_chapters::BankChapterEdit { source, target })
                    })
                    .collect(),
                alternate_overlays: m
                    .get("alternateOverlays")
                    .and_then(JsonValue::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|o| {
                        Some((
                            o.get_u64("index")?.try_into().ok()?,
                            o.get_str("path")?.to_owned(),
                        ))
                    })
                    .collect(),
                id: m
                    .get_str("id")
                    .map_or_else(|| format!("menu_{i}"), str::to_string),
                name: m.get_str("name").unwrap_or("Menu").to_string(),
                domain: m.get_str("domain").unwrap_or("VTSM").to_string(),
                vts: m.get_u64("vts").unwrap_or(1) as u8,
                menu_id: m.get_u64("menuId").unwrap_or(3) as u8,
                still_time: m.get_u64("stillTime").unwrap_or(255) as u8,
                forced_selected_btn: m.get_u64("forcedSelectedBtn").unwrap_or(0) as u8,
                forced_activated_btn: m.get_u64("forcedActivatedBtn").unwrap_or(0) as u8,
                display_modes: m.get_str("displayModes").unwrap_or("single").to_string(),
                uop_mask: m.get_u64("uopMask").unwrap_or(0) as u32,
                video_path: m.get_str("videoPath").unwrap_or_default().to_string(),
                navigation_path: m.get_str("navigationPath").unwrap_or_default().to_owned(),
                audio_path: m.get_str("audioPath").unwrap_or_default().to_owned(),
                background_image_path: m
                    .get_str("backgroundImagePath")
                    .unwrap_or_default()
                    .to_string(),
                overlay_image_path: m
                    .get_str("overlayImagePath")
                    .unwrap_or_default()
                    .to_string(),
                pre_script: m
                    .get_str("preScript")
                    .unwrap_or("set_hl_btn(1);")
                    .to_string(),
                post_script: m
                    .get_str("postScript")
                    .unwrap_or("link_pgcn(1);")
                    .to_string(),
                notes: m.get_str("notes").unwrap_or_default().to_string(),
                clut: m
                    .get("clut")
                    .and_then(JsonValue::as_array)
                    .filter(|arr| arr.len() == 16)
                    .map_or(DEFAULT_PGC_CLUT, |arr| {
                        let mut c = DEFAULT_PGC_CLUT;
                        for (ci, v) in arr.iter().enumerate() {
                            c[ci] = v.as_u64().unwrap_or(u64::from(c[ci])) as u32;
                        }
                        c
                    }),
                color_schemes: m
                    .get("colorSchemes")
                    .and_then(JsonValue::as_array)
                    .filter(|arr| arr.len() == 3)
                    .map_or(DEFAULT_COLOR_SCHEMES, |arr| {
                        let mut cs = DEFAULT_COLOR_SCHEMES;
                        for (si, pair) in arr.iter().enumerate() {
                            if let Some(p) = pair.as_array()
                                && p.len() == 2
                            {
                                cs[si][0] = p[0].as_u64().unwrap_or(u64::from(cs[si][0])) as u32;
                                cs[si][1] = p[1].as_u64().unwrap_or(u64::from(cs[si][1])) as u32;
                            }
                        }
                        cs
                    }),
                buttons: m.get("buttons").and_then(JsonValue::as_array).map_or_else(
                    Vec::new,
                    |arr| {
                        arr.iter()
                            .enumerate()
                            .map(|(bi, b)| parse_button(b, (bi + 1) as u8))
                            .collect()
                    },
                ),
            })
            .collect();
    }
    if let Some(titles) = root.get("titles").and_then(JsonValue::as_array) {
        proj.titles = titles
            .iter()
            .enumerate()
            .map(|(i, t)| ProjectTitle {
                navigation_path: t.get_str("navigationPath").unwrap_or_default().to_owned(),
                id: t
                    .get_str("id")
                    .map_or_else(|| format!("title_{i}"), str::to_string),
                name: t.get_str("name").unwrap_or("Title").to_string(),
                vts: t.get_u64("vts").unwrap_or(1) as u8,
                video_path: t.get_str("videoPath").unwrap_or_default().to_string(),
                audio_tracks: t
                    .get("audioTracks")
                    .and_then(JsonValue::as_array)
                    .map_or_else(Vec::new, |arr| {
                        arr.iter()
                            .map(|tr| TrackRef {
                                physical_index: tr
                                    .get_u64("physicalIndex")
                                    .and_then(|v| v.try_into().ok()),
                                label: tr.get_str("label").unwrap_or("Audio").to_string(),
                                language: tr.get_str("language").unwrap_or("en").to_string(),
                                path: tr.get_str("path").unwrap_or_default().to_string(),
                                code_extension: tr.get_u64("codeExtension").unwrap_or(1) as u8,
                                application_mode: tr.get_u64("applicationMode").unwrap_or(0) as u8,
                                subp_modes: tr.get_str("subpModes").unwrap_or("all").to_string(),
                            })
                            .collect()
                    }),
                subtitle_tracks: t
                    .get("subtitleTracks")
                    .and_then(JsonValue::as_array)
                    .map_or_else(Vec::new, |arr| {
                        arr.iter()
                            .map(|tr| TrackRef {
                                physical_index: tr
                                    .get_u64("physicalIndex")
                                    .and_then(|v| v.try_into().ok()),
                                label: tr.get_str("label").unwrap_or("Subtitles").to_string(),
                                language: tr.get_str("language").unwrap_or("en").to_string(),
                                path: tr.get_str("path").unwrap_or_default().to_string(),
                                code_extension: tr.get_u64("codeExtension").unwrap_or(1) as u8,
                                application_mode: tr.get_u64("applicationMode").unwrap_or(0) as u8,
                                subp_modes: tr.get_str("subpModes").unwrap_or("all").to_string(),
                            })
                            .collect()
                    }),
                chapters: t.get("chapters").and_then(JsonValue::as_array).map_or_else(
                    || {
                        vec![NamedChapter {
                            name: "Chapter 1".to_string(),
                            gop_index: 0,
                            still_time: 0,
                            seamless: false,
                            cell_cmd: String::new(),
                        }]
                    },
                    |arr| {
                        arr.iter()
                            .enumerate()
                            .map(|(ci, ch)| NamedChapter {
                                name: ch
                                    .get_str("name")
                                    .map_or_else(|| format!("Chapter {}", ci + 1), str::to_string),
                                gop_index: ch.get_u64("gopIndex").unwrap_or(0) as usize,
                                still_time: ch.get_u64("stillTime").unwrap_or(0) as u8,
                                seamless: ch.get_bool("seamless").unwrap_or(false),
                                cell_cmd: ch.get_str("cellCmd").unwrap_or_default().to_string(),
                            })
                            .collect()
                    },
                ),
                clut: t
                    .get("clut")
                    .and_then(JsonValue::as_array)
                    .map_or(DEFAULT_PGC_CLUT, |arr| {
                        let mut c = DEFAULT_PGC_CLUT;
                        for (i, v) in arr.iter().take(16).enumerate() {
                            if let Some(n) = v.as_u64() {
                                c[i] = n as u32;
                            }
                        }
                        c
                    }),
                pre_script: t.get_str("preScript").unwrap_or_default().to_string(),
                post_script: t
                    .get_str("postScript")
                    .unwrap_or("call_ss_vtsm(3, 1);")
                    .to_string(),
                uop_mask: t.get_u64("uopMask").unwrap_or(0) as u32,
                still_time: t.get_u64("stillTime").unwrap_or(0) as u8,
                pg_playback_mode: t.get_u64("pgPlaybackMode").unwrap_or(0) as u8,
                next_pgc_nr: t.get_u64("nextPgcNr").unwrap_or(0) as u16,
                prev_pgc_nr: t.get_u64("prevPgcNr").unwrap_or(0) as u16,
                goup_pgc_nr: t.get_u64("goupPgcNr").unwrap_or(0) as u16,
                parental_level: t.get_u64("parentalLevel").unwrap_or(0) as u8,
                notes: t.get_str("notes").unwrap_or_default().to_string(),
            })
            .collect();
    }
    if let Some(links) = root.get("links").and_then(JsonValue::as_array) {
        proj.links = links
            .iter()
            .enumerate()
            .map(|(i, l)| ProjectLinkAnnotation {
                id: l
                    .get_str("id")
                    .map_or_else(|| format!("link_{i}"), str::to_string),
                from_node: l.get_str("fromNode").unwrap_or_default().to_string(),
                to_node: l.get_str("toNode").unwrap_or_default().to_string(),
                label: l.get_str("label").unwrap_or_default().to_string(),
                notes: l.get_str("notes").unwrap_or_default().to_string(),
            })
            .collect();
    }
    proj
}

/// Output summary returned by `build_project`.
#[derive(Debug, Clone)]
pub struct ProjectBuildResult {
    pub volume_id: String,
    pub video_ts_dir: String,
    pub iso_path: Option<String>,
    pub total_sectors: u32,
    pub files: Vec<String>,
    pub verification: VerificationReport,
}

fn menu_language(project: &QuarkProject, domain: &str, vts: u8) -> Result<[u8; 2], String> {
    let mut units = project
        .menus
        .iter()
        .filter(|m| {
            m.domain.eq_ignore_ascii_case(domain) && (domain == "VMGM" || m.vts.max(1) == vts)
        })
        .filter_map(|m| m.language_unit);
    let Some(unit) = units.next() else {
        return Ok(lang_code_2(&project.settings.default_language));
    };
    if units.any(|other| other != unit) {
        return Err(format!("multiple menu languages in {domain} {vts}"));
    }
    Ok(unit.to_be_bytes())
}

impl TrackRef {
    pub fn language_code(&self) -> [u8; 2] {
        track_language(&self.language)
    }
}
impl ProjectTitle {
    pub fn audio_slots(&self) -> Result<Vec<Vec<usize>>, String> {
        let layout = load_layout(&self.navigation_path)?;
        Ok(self
            .audio_tracks
            .iter()
            .filter(|t| !t.path.trim().is_empty())
            .enumerate()
            .map(|(i, t)| {
                quark_ifo::logical_audio_slots(layout.as_ref(), t.physical_index.unwrap_or(i as u8))
            })
            .collect())
    }
}

fn track_language(s: &str) -> [u8; 2] {
    if s.is_empty() { [0; 2] } else { lang_code_2(s) }
}

fn lang_code_2(s: &str) -> [u8; 2] {
    let b = s.as_bytes();
    if b.len() >= 2 {
        [b[0].to_ascii_lowercase(), b[1].to_ascii_lowercase()]
    } else {
        *b"en"
    }
}

/// Accept the legacy one-line button mnemonics used by existing Studio projects.
pub fn button_qvm_source(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return raw.to_string();
    }
    if trimmed.contains('(') || trimmed.ends_with(';') || trimmed.contains('\n') {
        raw.to_string()
    } else {
        let parts: Vec<&str> = trimmed.split_whitespace().collect();
        let instruction = match parts.as_slice() {
            [op, arg] if op.eq_ignore_ascii_case("JumpVTS_TT") => format!("jump_vts_tt({arg});"),
            [op, arg] if op.eq_ignore_ascii_case("JumpTT") => format!("jump_tt({arg});"),
            [op, arg] if op.eq_ignore_ascii_case("LinkPGCN") => format!("link_pgcn({arg});"),
            [op, arg] if op.eq_ignore_ascii_case("LinkCN") => format!("link_cn({arg});"),
            [op, arg] if op.eq_ignore_ascii_case("LinkPGN") => format!("link_pgn({arg});"),
            [op, arg] if op.eq_ignore_ascii_case("SetHL_BTN") => format!("set_hl_btn({arg});"),
            [op] if op.eq_ignore_ascii_case("RSM") => "rsm;".to_string(),
            [op] if op.eq_ignore_ascii_case("Exit") => "exit;".to_string(),
            [op] if op.eq_ignore_ascii_case("NOP") => "nop;".to_string(),
            _ => format!("{trimmed};"),
        };
        let leading = &raw[..raw.len() - raw.trim_start().len()];
        format!("{leading}{instruction}")
    }
}

fn compile_button_cmd(raw: &str, domain: VmDomain) -> Result<VmCommand, String> {
    let trimmed = raw.trim();
    let normalized = button_qvm_source(raw);
    let cmds = compile_script(&normalized, domain)
        .map_err(|e| format!("button command `{trimmed}`: {e}"))?;
    if cmds.len() > 1 {
        return Err(format!(
            "button command `{trimmed}` compiled to {} VM commands; DVD-Video HLI allows at most 1 command per button",
            cmds.len()
        ));
    }
    Ok(cmds.into_iter().next().unwrap_or(VmCommand::NOP))
}

/// The physical menu streams used by both the Studio proof and disc authoring.
pub fn menu_spu_events(
    m: &ProjectMenu,
    standard: VideoStandard,
) -> Result<Vec<MuxSpuEvent>, String> {
    let mut spu_events = build_menu_spu_events(m, standard)?;
    for (idx, path) in &m.alternate_overlays {
        let data = fs::read(path).map_err(|e| format!("read menu overlay {path}: {e}"))?;
        for ev in parse_sup_stream(&data).map_err(|e| format!("parse menu overlay {path}: {e}"))? {
            spu_events.push(MuxSpuEvent {
                stream_idx: *idx,
                pts_offset_ticks: ev.pts_90khz,
                packet: ev.packet,
            });
        }
    }
    Ok(spu_events)
}

fn build_menu_spu_events(
    menu: &ProjectMenu,
    standard: VideoStandard,
) -> Result<Vec<MuxSpuEvent>, String> {
    let frame_h: u16 = if standard == VideoStandard::Pal {
        576
    } else {
        480
    };
    let base_cfg = SpuEncodeConfig {
        x_start: 0,
        y_start: 0,
        width: 720,
        height: frame_h,
        colors: [3, 2, 1, 0],
        contrast: [15, 15, 15, 0],
        forced: true,
        duration_ticks: None,
    };

    if !menu.overlay_image_path.trim().is_empty() {
        let bytes = fs::read(menu.overlay_image_path.trim())
            .map_err(|e| format!("read menu overlay `{}`: {e}", menu.overlay_image_path))?;
        if Path::new(menu.overlay_image_path.trim())
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("sup"))
        {
            return parse_sup_stream(&bytes)
                .map(|events| {
                    events
                        .into_iter()
                        .map(|ev| MuxSpuEvent {
                            stream_idx: 0,
                            pts_offset_ticks: ev.pts_90khz,
                            packet: ev.packet,
                        })
                        .collect()
                })
                .map_err(|e| format!("parse menu SUP: {e}"));
        }
        let pkt = encode_image_to_spu(&bytes, &base_cfg)
            .map_err(|e| format!("encode menu overlay SPU: {e}"))?;
        return Ok(vec![MuxSpuEvent {
            stream_idx: 0,
            pts_offset_ticks: 0,
            packet: pkt,
        }]);
    }

    if menu.buttons.is_empty() {
        return Ok(Vec::new());
    }

    // Auto-generate clean 2-pixel button highlight outlines so buttons highlight visibly on real players!
    let mut pixels = vec![0u8; 720 * usize::from(frame_h)];
    for b in &menu.buttons {
        let x1 = usize::from(b.x1.min(718));
        let x2 = usize::from(b.x2.min(719));
        let y1 = usize::from(b.y1.min(frame_h - 2));
        let y2 = usize::from(b.y2.min(frame_h - 1));
        for x in x1..=x2 {
            pixels[y1 * 720 + x] = 1;
            if y1 + 1 < usize::from(frame_h) {
                pixels[(y1 + 1) * 720 + x] = 1;
            }
            pixels[y2 * 720 + x] = 1;
            if y2 > 0 {
                pixels[(y2 - 1) * 720 + x] = 1;
            }
        }
        for y in y1..=y2 {
            pixels[y * 720 + x1] = 1;
            if x1 + 1 < 720 {
                pixels[y * 720 + x1 + 1] = 1;
            }
            pixels[y * 720 + x2] = 1;
            if x2 > 0 {
                pixels[y * 720 + x2 - 1] = 1;
            }
        }
    }
    let pkt = encode_spu_packet(&pixels, &base_cfg)
        .map_err(|e| format!("encode auto menu highlight SPU: {e}"))?;
    Ok(vec![MuxSpuEvent {
        stream_idx: 0,
        pts_offset_ticks: 0,
        packet: pkt,
    }])
}

/// Compiles a `QuarkProject` into a full `VIDEO_TS/` structure, verifies it with `quark-verify`,
/// and optionally masters a UDF 1.02 / ISO 9660 Bridge `.iso` image.
pub fn build_project(
    project: &QuarkProject,
    override_out_dir: Option<&Path>,
    override_iso_path: Option<&Path>,
) -> Result<ProjectBuildResult, String> {
    build_project_with_progress(project, override_out_dir, override_iso_path, |_| true)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuildStep<'a> {
    ReadMenu(&'a str),
    ReadTitle(&'a str),
    Compile,
    Mux {
        vts: u8,
        title: usize,
        done: usize,
        total: usize,
    },
    StageFiles,
    Verify,
    Publish,
    MasterIso,
}

/// Runs the same authoring pipeline used by the CLI. A rejected checkpoint
/// aborts before publication. Once Publish is accepted the outputs finish writing.
pub fn build_project_with_progress(
    project: &QuarkProject,
    override_out_dir: Option<&Path>,
    override_iso_path: Option<&Path>,
    mut progress: impl FnMut(BuildStep<'_>) -> bool,
) -> Result<ProjectBuildResult, String> {
    let mut checkpoint = |step| {
        if progress(step) {
            Ok(())
        } else {
            Err("Build cancelled.".to_owned())
        }
    };
    let out_root =
        override_out_dir.unwrap_or_else(|| Path::new(project.settings.output_dir.trim()));
    let iso_target = override_iso_path.or_else(|| project.iso_target());
    preflight::check_output_paths(project, out_root, iso_target, None, None)?;
    let standard = if project.settings.standard.eq_ignore_ascii_case("pal") {
        VideoStandard::Pal
    } else {
        VideoStandard::Ntsc
    };
    let volume_id = if project.settings.volume_id.trim().is_empty() {
        "QUARK_DVD".to_string()
    } else {
        project.settings.volume_id.trim().to_ascii_uppercase()
    };

    let max_vts = project
        .titles
        .iter()
        .map(|t| t.vts.max(1))
        .chain(
            project
                .menus
                .iter()
                .filter(|m| m.domain.eq_ignore_ascii_case("VTSM"))
                .map(|m| m.vts.max(1)),
        )
        .max()
        .unwrap_or(1);

    let mut vmgm_menus = Vec::new();
    for m in project
        .menus
        .iter()
        .filter(|m| m.domain.eq_ignore_ascii_case("VMGM"))
    {
        checkpoint(BuildStep::ReadMenu(&m.name))?;
        vmgm_menus.push(compile_menu_spec(m, VmDomain::Vmgm, standard)?);
    }
    if vmgm_menus.is_empty() {
        vmgm_menus.push(MenuSpec {
            layout: None,
            menu_id: 2,
            still_time: 0,
            pre_script: "jump_ss_vtsm(1, 1, 3);".to_string(),
            post_script: String::new(),
            video_es: None,
            audio_es: None,
            hli: None,
            spu_events: Vec::new(),
            clut: None,
            uop_ctl: PuoMask(0),
        });
    }

    let mut title_sets = Vec::new();
    for vts_nr in 1..=max_vts {
        let mut menus = Vec::new();
        for m in project
            .menus
            .iter()
            .filter(|m| m.domain.eq_ignore_ascii_case("VTSM") && m.vts.max(1) == vts_nr)
        {
            checkpoint(BuildStep::ReadMenu(&m.name))?;
            menus.push(compile_menu_spec(m, VmDomain::Vtsm, standard)?);
        }

        let mut titles = Vec::new();
        for t in project.titles.iter().filter(|t| t.vts.max(1) == vts_nr) {
            checkpoint(BuildStep::ReadTitle(&t.name))?;
            let video_es = if t.video_path.trim().is_empty() {
                black_video(standard).to_vec()
            } else {
                fs::read(t.video_path.trim())
                    .map_err(|e| format!("read title video `{}`: {e}", t.video_path))?
            };
            let mut audio_tracks = Vec::new();
            let mut audio_ids = Vec::new();
            let mut audio_extensions = Vec::new();
            for tr in &t.audio_tracks {
                if !tr.path.trim().is_empty() {
                    let bytes = fs::read(tr.path.trim())
                        .map_err(|e| format!("read audio `{}`: {e}", tr.path))?;
                    audio_ids.push(tr.physical_index.unwrap_or(audio_tracks.len() as u8));
                    audio_tracks.push((track_language(&tr.language), bytes));
                    audio_extensions.push((tr.code_extension, tr.application_mode));
                }
            }
            let mut spu_events = Vec::new();
            for (s_idx, tr) in t.subtitle_tracks.iter().enumerate() {
                if !tr.path.trim().is_empty() {
                    let bytes = fs::read(tr.path.trim())
                        .map_err(|e| format!("read subp `{}`: {e}", tr.path))?;
                    let parsed = parse_sup_stream(&bytes)
                        .map_err(|e| format!("parse .sup `{}`: {e}", tr.path))?;
                    for ev in parsed {
                        spu_events.push(MuxSpuEvent {
                            stream_idx: tr.physical_index.unwrap_or(s_idx as u8),
                            pts_offset_ticks: ev.pts_90khz,
                            packet: ev.packet,
                        });
                    }
                }
            }
            let subp_extensions: Vec<(u8, u8)> = t
                .subtitle_tracks
                .iter()
                .map(|tr| {
                    let mask = match tr.subp_modes.as_str() {
                        "wide" => 1,
                        "letterbox" => 2,
                        "panscan" => 4,
                        "wide_lb" => 3,
                        _ => 0,
                    };
                    (tr.code_extension, mask)
                })
                .collect();
            let chapter_gops: Vec<usize> = if t.chapters.is_empty() {
                vec![0]
            } else {
                t.chapters.iter().map(|c| c.gop_index).collect()
            };
            let chapter_cells: Vec<CellSpec> = t
                .chapters
                .iter()
                .map(|c| CellSpec {
                    still_time: c.still_time,
                    seamless: c.seamless,
                    cell_cmd: c.cell_cmd.clone(),
                })
                .collect();
            titles.push(TitleSpec {
                audio_ids,
                subp_ids: t
                    .subtitle_tracks
                    .iter()
                    .enumerate()
                    .map(|(i, t)| t.physical_index.unwrap_or(i as u8))
                    .collect(),
                layout: load_layout(&t.navigation_path)?,
                subtitle_languages: t
                    .subtitle_tracks
                    .iter()
                    .map(|tr| track_language(&tr.language))
                    .collect(),
                video_es,
                audio_tracks,
                audio_extensions,
                subp_extensions,
                spu_events,
                chapter_gops,
                chapter_cells,
                clut: Some(t.clut),
                pre_script: t.pre_script.clone(),
                post_script: t.post_script.clone(),
                uop_ctl: PuoMask(t.uop_mask),
                still_time: t.still_time,
                pg_playback_mode: t.pg_playback_mode,
                next_pgc_nr: t.next_pgc_nr,
                prev_pgc_nr: t.prev_pgc_nr,
                goup_pgc_nr: t.goup_pgc_nr,
                parental_level: t.parental_level,
            });
        }
        if titles.is_empty() {
            return Err(format!(
                "VTS {vts_nr} has no titles; add a title or renumber the title sets"
            ));
        }

        title_sets.push(VtsSpec {
            language_code: menu_language(project, "VTSM", vts_nr)?,
            menus,
            titles,
        });
    }

    let parental_country = {
        let b = project.settings.parental_country.trim().as_bytes();
        if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1].is_ascii_alphabetic() {
            Some([b[0].to_ascii_uppercase(), b[1].to_ascii_uppercase()])
        } else {
            None
        }
    };

    let disc_spec = DiscSpec {
        volume_id: volume_id.clone(),
        provider_id: project.settings.provider_id.clone(),
        standard,
        first_play_script: project.settings.first_play_script.clone(),
        vmgm_language: menu_language(project, "VMGM", 0)?,
        vmgm_menus,
        title_sets,
        region_mask: project.settings.region_mask,
        nbr_of_volumes: project.settings.nbr_of_volumes,
        volume_number: project.settings.volume_number,
        disc_side: project.settings.disc_side,
        parental_country,
        permit_letterbox: project.settings.permit_letterbox,
        permit_pan_scan: project.settings.permit_pan_scan,
    };

    let order: Vec<_> = project.titles.iter().map(|t| t.vts.max(1)).collect();
    checkpoint(BuildStep::Compile)?;
    let compiled = compile_disc_with_progress(&disc_spec, &order, |vts, title, done, total| {
        checkpoint(BuildStep::Mux {
            vts,
            title,
            done,
            total,
        })
        .is_ok()
    })
    .map_err(|e| format!("compile disc: {e}"))?;
    drop(disc_spec);
    checkpoint(BuildStep::StageFiles)?;
    let verification = compiled
        .write_video_ts_checked(out_root, |staged| {
            checkpoint(BuildStep::Verify).map_err(std::io::Error::other)?;
            let report = verify_video_ts(staged);
            if let Some(error) = report
                .diagnostics
                .iter()
                .find(|d| d.severity == quark_verify::Severity::Error)
            {
                return Err(std::io::Error::other(format!(
                    "{} at {}: {}",
                    error.code, error.location, error.message
                )));
            }
            checkpoint(BuildStep::Publish).map_err(std::io::Error::other)?;
            Ok(report)
        })
        .map_err(|e| format!("write VIDEO_TS to {}: {e}", out_root.display()))?;
    let video_ts_dir = out_root.join("VIDEO_TS");

    // Collect optional hybrid JACKET_P and DVD_ROM directories and mirror them to out_root.
    let mut extra_dirs = Vec::new();
    for (dir_name, host_str) in [
        ("JACKET_P", project.settings.jacket_p_dir.trim()),
        ("DVD_ROM", project.settings.dvd_rom_dir.trim()),
    ] {
        if !host_str.is_empty()
            && let Some(ed) = collect_extra_dir(dir_name, Path::new(host_str))
                .map_err(|e| format!("collect {dir_name}: {e}"))?
        {
            let dest_dir = out_root.join(&ed.name);
            fs::create_dir_all(&dest_dir)
                .map_err(|e| format!("create {}: {e}", dest_dir.display()))?;
            for (fname, src, _) in &ed.files {
                fs::copy(src, dest_dir.join(fname))
                    .map_err(|e| format!("copy {dir_name}/{fname}: {e}"))?;
            }
            extra_dirs.push(ed);
        }
    }

    let iso_written = if let Some(iso_path) = iso_target {
        progress(BuildStep::MasterIso);
        if let Some(parent) = iso_path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|e| format!("create iso dir: {e}"))?;
        }
        write_dvd_iso_hybrid(
            &compiled,
            project.settings.layer_break_pad_sectors,
            &extra_dirs,
            iso_path,
        )
        .map_err(|e| format!("write ISO {}: {e}", iso_path.display()))?;
        Some(iso_path.to_string_lossy().to_string())
    } else {
        None
    };

    Ok(ProjectBuildResult {
        volume_id,
        video_ts_dir: video_ts_dir.to_string_lossy().to_string(),
        iso_path: iso_written,
        total_sectors: compiled.total_sectors,
        files: compiled.files.iter().map(|f| f.name.clone()).collect(),
        verification,
    })
}

// Closed 12-picture GOPs, 720x480 at 30000/1001 or 720x576 at 25 fps, 16:9.
fn black_video(standard: VideoStandard) -> &'static [u8] {
    match standard {
        VideoStandard::Ntsc => include_bytes!("../media/black_ntsc.m2v"),
        VideoStandard::Pal => include_bytes!("../media/black_pal.m2v"),
    }
}

fn load_layout(path: &str) -> Result<Option<quark_ifo::pgc_layout::PgcLayout>, String> {
    if path.is_empty() {
        return Ok(None);
    }
    let data = fs::read(path).map_err(|e| format!("read navigation layout {path}: {e}"))?;
    quark_ifo::pgc_layout::PgcLayout::parse(&data)
        .map(Some)
        .map_err(|e| format!("navigation layout {path}: {e}"))
}

fn compile_menu_spec(
    m: &ProjectMenu,
    domain: VmDomain,
    standard: VideoStandard,
) -> Result<MenuSpec, String> {
    let menu_video = if !m.video_path.trim().is_empty() {
        Some(
            fs::read(m.video_path.trim())
                .map_err(|e| format!("read menu video `{}`: {e}", m.video_path))?,
        )
    } else if m.buttons.is_empty()
        && m.overlay_image_path.is_empty()
        && m.background_image_path.is_empty()
    {
        None
    } else if !m.background_image_path.trim().is_empty() {
        return Err(format!(
            "Menu `{}` needs encoded video for its selected background image",
            m.name
        ));
    } else {
        let black = black_video(standard);
        let info = analyze_mpeg2_video(black).map_err(|e| e.to_string())?;
        Some(black[..info.gops[0].end_offset].to_vec())
    };

    let frame_height = if standard == VideoStandard::Pal {
        576
    } else {
        480
    };
    let (layout, hli) = menu_navigation_for_height(m, domain, frame_height)?;
    let spu_events = menu_spu_events(m, standard)?;
    Ok(MenuSpec {
        layout,
        menu_id: m.menu_id,
        still_time: m.still_time,
        pre_script: m.pre_script.clone(),
        post_script: m.post_script.clone(),
        video_es: menu_video,
        audio_es: if m.audio_path.is_empty() {
            None
        } else {
            Some(
                fs::read(&m.audio_path)
                    .map_err(|e| format!("read menu audio {}: {e}", m.audio_path))?,
            )
        },
        hli,
        spu_events,
        clut: Some(m.clut),
        uop_ctl: PuoMask(m.uop_mask),
    })
}

/// Compile the menu's authored button banks and physical cell layout without reading media.
pub fn menu_navigation(
    m: &ProjectMenu,
    domain: VmDomain,
) -> Result<(Option<quark_ifo::pgc_layout::PgcLayout>, Option<Hli>), String> {
    menu_navigation_for_height(m, domain, 480)
}

fn menu_navigation_for_height(
    m: &ProjectMenu,
    domain: VmDomain,
    frame_height: u16,
) -> Result<(Option<quark_ifo::pgc_layout::PgcLayout>, Option<Hli>), String> {
    let mut layout = load_layout(&m.navigation_path)?;
    let imported = layout.is_some();
    let mut buttons = Vec::with_capacity(m.buttons.len());
    for b in &m.buttons {
        let direction = |target: u8| if imported { target } else { target.max(1) };
        let end = |start: u16, stop: u16| {
            if imported {
                stop
            } else {
                stop.max(start.saturating_add(4))
            }
        };
        buttons.push(ButtonInfo {
            color_scheme: if imported {
                b.scheme
            } else {
                b.scheme.clamp(1, 3)
            },
            x_start: b.x1,
            x_end: end(b.x1, b.x2),
            auto_action: b.auto_action,
            y_start: b.y1,
            y_end: end(b.y1, b.y2),
            up: direction(b.up),
            down: direction(b.down),
            left: direction(b.left),
            right: direction(b.right),
            command: compile_button_cmd(&b.command, domain)?,
        });
    }
    let mode_types: Vec<u8> = match m.display_modes.as_str() {
        "wide_lb" => vec![1, 2],
        "wide_ps" => vec![1, 4],
        "wide_lb_ps" => vec![1, 2, 4],
        _ => vec![1],
    };
    let mode_count = mode_types.len();
    let max_btns = quark_es::menu_modes::max_buttons_for_modes(mode_count);
    if buttons.len() > max_btns {
        return Err(format!(
            "menu `{}` has {} buttons, exceeding the DVD-Video hardware maximum of {} for {} display mode(s)",
            m.name,
            buttons.len(),
            max_btns,
            mode_count
        ));
    }
    let hli = if buttons.is_empty() {
        None
    } else {
        let btn_count = buttons.len() as u8;
        // A forced PCI highlight overrides the pre-command on DVD players.
        // Keep the two in agreement for authored menus with a fixed entry button.
        let pre = compile_script(&m.pre_script, domain).map_err(|e| e.to_string())?;
        let focus = if m.forced_selected_btn > 0 && m.forced_selected_btn <= btn_count {
            m.forced_selected_btn
        } else {
            (1..=btn_count)
                .find(|&id| pre.as_slice() == [VmCommand::set_hl_btn(id)])
                .unwrap_or(1)
        };
        let forced_act = if m.forced_activated_btn <= btn_count {
            m.forced_activated_btn
        } else {
            0
        };
        let mut group_types = [0u8; 3];
        for (gi, &ty) in mode_types.iter().enumerate() {
            group_types[gi] = ty;
        }
        let final_buttons = if mode_count == 1 || imported {
            buttons
        } else {
            // DVD-Video hardware players index button group `gi` at `gi * max_btns + bi`
            // inside the 36-entry `BTN_IT` table (stride 18 for 2 modes, 12 for 3 modes).
            let mut all = vec![ButtonInfo::default(); 36];
            for (gi, &ty) in mode_types.iter().enumerate() {
                for (bi, b) in buttons.iter().enumerate() {
                    let mut proj = *b;
                    if ty == 2 {
                        let (x1, y1, x2, y2) = quark_es::menu_modes::project_rect_16x9_to_letterbox(
                            b.x_start,
                            b.y_start,
                            b.x_end,
                            b.y_end,
                            frame_height,
                        );
                        proj.x_start = x1;
                        proj.y_start = y1;
                        proj.x_end = x2;
                        proj.y_end = y2;
                    } else if ty == 4 {
                        let (x1, y1, x2, y2) = quark_es::menu_modes::project_rect_16x9_to_panscan(
                            b.x_start, b.y_start, b.x_end, b.y_end,
                        );
                        proj.x_start = x1;
                        proj.y_start = y1;
                        proj.x_end = x2;
                        proj.y_end = y2;
                    }
                    all[gi * max_btns + bi] = proj;
                }
            }
            all
        };
        Some(Hli {
            gi: HliGi {
                hli_ss: 1,
                hli_s_ptm: 45_000,
                hli_e_ptm: 0xFFFF_FFFF,
                btn_se_e_ptm: 0xFFFF_FFFF,
                btn_md_groups: mode_count as u8,
                btn_group_types: group_types,
                btn_offset: 0,
                nr_of_buttons: btn_count,
                nr_of_numeric_buttons: btn_count,
                forced_selected_btn: focus,
                forced_activated_btn: forced_act,
            },
            color_schemes: [
                (m.color_schemes[0][0], m.color_schemes[0][1]),
                (m.color_schemes[1][0], m.color_schemes[1][1]),
                (m.color_schemes[2][0], m.color_schemes[2][1]),
            ],
            buttons: final_buttons,
        })
    };

    if let Some(layout) = &mut layout {
        // The designer exposes the first active button set. Apply edits to its repetitions,
        // retaining all other program-specific commands and authored selection flags.
        if let Some(first) = layout
            .highlights
            .iter()
            .map(|h| &h.hli)
            .find(|h| h.gi.hli_ss != 0)
            .cloned()
        {
            for entry in &mut layout.highlights {
                let src = &mut entry.hli;
                if src.gi.hli_ss == 0 {
                    continue;
                }
                let repeats_primary = src.button_group(0) == first.button_group(0);
                // Capture which alternate slots originally inherited the primary command
                // before independently retargeting any of them.
                let groups = usize::from(src.gi.btn_md_groups.clamp(1, 3));
                let stride = 36 / groups;
                let inherits: Vec<_> = if repeats_primary && groups > 1 {
                    src.buttons
                        .iter()
                        .enumerate()
                        .map(|(i, b)| {
                            first
                                .button_group(0)
                                .get(i % stride)
                                .is_some_and(|orig| orig.command == b.command)
                        })
                        .collect()
                } else {
                    Vec::new()
                };
                bank_chapters::apply(&first, src, &m.bank_chapter_edits);
                if repeats_primary {
                    if let Some(edited) = &hli {
                        let mut buttons = edited.buttons.clone();
                        for (btn, original) in buttons.iter_mut().zip(&src.buttons) {
                            btn.auto_action = original.auto_action;
                        }
                        if buttons.len() != usize::from(src.gi.nr_of_buttons) {
                            src.gi.nr_of_buttons = buttons.len() as u8;
                            src.gi.nr_of_numeric_buttons =
                                src.gi.nr_of_numeric_buttons.min(src.gi.nr_of_buttons);
                            if src.gi.forced_selected_btn > src.gi.nr_of_buttons {
                                src.gi.forced_selected_btn = 0;
                            }
                            if src.gi.forced_activated_btn > src.gi.nr_of_buttons {
                                src.gi.forced_activated_btn = 0;
                            }
                        }
                        let groups = usize::from(src.gi.btn_md_groups.clamp(1, 3));
                        let stride = 36 / groups;
                        if buttons.len() > stride {
                            return Err(format!(
                                "menu {} exceeds {stride} buttons per display mode",
                                m.name
                            ));
                        }
                        if groups == 1 {
                            src.buttons = buttons;
                        } else {
                            for group in 1..groups {
                                for (i, edited) in buttons.iter().enumerate() {
                                    let slot = &mut src.buttons[group * stride + i];
                                    if let Some(original) = first.button_group(0).get(i) {
                                        if edited.command != original.command
                                            && inherits[group * stride + i]
                                        {
                                            slot.command = edited.command;
                                        }
                                        if edited.up != original.up {
                                            slot.up = edited.up;
                                        }
                                        if edited.down != original.down {
                                            slot.down = edited.down;
                                        }
                                        if edited.left != original.left {
                                            slot.left = edited.left;
                                        }
                                        if edited.right != original.right {
                                            slot.right = edited.right;
                                        }
                                    } else {
                                        *slot = *edited;
                                    }
                                }
                            }
                            src.buttons[..buttons.len()].copy_from_slice(&buttons);
                        }
                    } else {
                        *src = Hli::default();
                    }
                }
                if src.color_schemes == first.color_schemes
                    && let Some(edited) = &hli
                {
                    src.color_schemes = edited.color_schemes;
                }
            }
        } else if hli.is_some() {
            layout.highlights.clear();
        }
    }
    Ok((layout, hli))
}

#[cfg(test)]
mod scene_menu_tests {
    use super::*;

    #[test]
    fn authored_pci_agrees_with_fixed_parent_highlight() {
        let mut menu = QuarkProject::default().menus.remove(0);
        let mut second = menu.buttons[0].clone();
        second.id = 2;
        menu.buttons = vec![menu.buttons[0].clone(), second];
        menu.pre_script = "set_hl_btn(2);".into();
        let spec = compile_menu_spec(&menu, VmDomain::Vtsm, VideoStandard::Ntsc).unwrap();
        assert_eq!(spec.hli.unwrap().gi.forced_selected_btn, 2);
    }
}
