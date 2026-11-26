//! Expandable, versioned DVD-Video authoring project schema (`.quark.json`),
//! serializer/deserializer, and headless disc build compiler.
//!
//! Studio-only authoring metadata (project notes, named scripts, named assets,
//! named menus/buttons, navigation link annotations, and UI preferences) is cleanly
//! separated from the compiled DVD-Video binary structures so the schema can evolve
//! without breaking disc builds.

pub mod json;

use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use quark_es::audio::build_synthetic_ac3_stream;
use quark_es::mpeg2::build_synthetic_mpeg2_stream;
use quark_es::spu::{SpuEncodeConfig, encode_image_to_spu, encode_spu_packet, parse_sup_stream};
use quark_fs::build_dvd_iso;
use quark_ifo::{DiscSpec, MenuSpec, TitleSpec, VtsSpec, compile_disc};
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
    pub name: String,
    pub author: String,
    pub description: String,
    pub notes: String,
}

impl Default for ProjectMeta {
    fn default() -> Self {
        Self {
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
    pub command: String,
    pub image_path: String,
    pub notes: String,
}

/// Default 16-entry DVD-Video YCbCr CLUT (`0x00YYCbCr`).
pub const DEFAULT_PGC_CLUT: [u32; 16] = [
    0x0010_8080, // 0: Black
    0x00EB_8080, // 1: White
    0x00D2_1092, // 2: Gold / Yellow
    0x00AA_A610, // 3: Cyan
    0x0051_5AF0, // 4: Red
    0x0091_3622, // 5: Green
    0x0029_F06E, // 6: Blue
    0x006B_CADE, // 7: Magenta
    0x0040_8080, // 8: Dark Gray
    0x0080_8080, // 9: Mid Gray
    0x00C0_8080, // 10: Light Gray
    0x00B8_289C, // 11: Warm Amber
    0x0074_B85C, // 12: Cornflower Blue
    0x009C_4838, // 13: Mint Green
    0x0066_64D4, // 14: Coral
    0x0098_8884, // 15: Slate
];

/// Default 3 button highlight color schemes (`[select_color_contrast, action_color_contrast]`).
pub const DEFAULT_COLOR_SCHEMES: [[u32; 2]; 3] = [
    [0x2130_FF00, 0x5120_FF00],
    [0x3120_FF00, 0x1320_FF00],
    [0xE120_FF00, 0x21E0_FF00],
];

/// Named menu page (`VMGM` or `VTSM`) with studio metadata and DVD authoring parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectMenu {
    pub id: String,
    pub name: String,
    pub domain: String,
    pub vts: u8,
    pub menu_id: u8,
    pub still_time: u8,
    pub video_path: String,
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
    pub label: String,
    pub language: String,
    pub path: String,
}

/// Named chapter stop inside a title.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedChapter {
    pub name: String,
    pub gop_index: usize,
}

/// Named Title inside a VTS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectTitle {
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

/// Complete, expandable Quark DVD Studio project document (`.quark.json`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuarkProject {
    pub schema_version: u32,
    pub meta: ProjectMeta,
    pub settings: ProjectSettings,
    pub assets: Vec<ProjectAsset>,
    pub scripts: Vec<NamedScript>,
    pub menus: Vec<ProjectMenu>,
    pub titles: Vec<ProjectTitle>,
    pub links: Vec<ProjectLinkAnnotation>,
}

impl Default for QuarkProject {
    fn default() -> Self {
        Self {
            schema_version: PROJECT_SCHEMA_VERSION,
            meta: ProjectMeta::default(),
            settings: ProjectSettings::default(),
            assets: Vec::new(),
            scripts: vec![NamedScript {
                id: "script_fp".to_string(),
                name: "First-Play Boot".to_string(),
                domain: "fp".to_string(),
                notes: "Jumps directly to VTS 1 Root Menu on disc insertion.".to_string(),
                source: "jump_ss_vtsm(1, 1, 3);".to_string(),
            }],
            menus: vec![ProjectMenu {
                id: "menu_root".to_string(),
                name: "Main Root Menu".to_string(),
                domain: "VTSM".to_string(),
                vts: 1,
                menu_id: 3,
                still_time: 255,
                video_path: String::new(),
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
                        command: "LinkPGCN 1".to_string(),
                        image_path: String::new(),
                        notes: String::new(),
                    },
                ],
            }],
            titles: vec![ProjectTitle {
                id: "title_main".to_string(),
                name: "Main Feature".to_string(),
                vts: 1,
                video_path: String::new(),
                audio_tracks: Vec::new(),
                subtitle_tracks: Vec::new(),
                chapters: vec![NamedChapter {
                    name: "Chapter 1".to_string(),
                    gop_index: 0,
                }],
                clut: DEFAULT_PGC_CLUT,
                pre_script: String::new(),
                post_script: "call_ss_vtsm(3, 1);".to_string(),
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

impl QuarkProject {
    /// Loads a `.quark.json` project file from disk (supports both schema v2 and legacy v1).
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = fs::read_to_string(path).map_err(|e| format!("read {}: {e}", path.display()))?;
        Self::from_json_str(&text)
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
        if root.get("settings").is_some() || root.get_u64("schemaVersion").unwrap_or(1) >= 2 {
            Ok(parse_v2_project(&root))
        } else {
            Ok(parse_v1_project(&root))
        }
    }

    /// Serializes this project to clean, git-friendly formatted JSON (`schemaVersion: 2`).
    pub fn to_json_pretty(&self) -> String {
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
            "    \"isoPath\": \"{}\"",
            json_escape(&self.settings.iso_path)
        );
        let _ = writeln!(out, "  }},");

        let _ = write!(out, "  \"assets\": [");
        for (i, a) in self.assets.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let _ = write!(
                out,
                "\n    {{\"id\":\"{}\",\"name\":\"{}\",\"category\":\"{}\",\"path\":\"{}\",\"notes\":\"{}\"}}",
                json_escape(&a.id),
                json_escape(&a.name),
                json_escape(&a.category),
                json_escape(&a.path),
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
                "\n    {{\"id\":\"{}\",\"name\":\"{}\",\"domain\":\"{}\",\"vts\":{},\"menuId\":{},\"stillTime\":{},\"videoPath\":\"{}\",\"backgroundImagePath\":\"{}\",\"overlayImagePath\":\"{}\",\"preScript\":\"{}\",\"postScript\":\"{}\",\"notes\":\"{}\",\"clut\":[{}],\"colorSchemes\":[[{},{}],[{},{}],[{},{}]],\"buttons\":[",
                json_escape(&m.id),
                json_escape(&m.name),
                json_escape(&m.domain),
                m.vts,
                m.menu_id,
                m.still_time,
                json_escape(&m.video_path),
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
                    "{{\"id\":{},\"name\":\"{}\",\"label\":\"{}\",\"x1\":{},\"y1\":{},\"x2\":{},\"y2\":{},\"scheme\":{},\"up\":{},\"down\":{},\"left\":{},\"right\":{},\"command\":\"{}\",\"imagePath\":\"{}\",\"notes\":\"{}\"}}",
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
                "\n    {{\"id\":\"{}\",\"name\":\"{}\",\"vts\":{},\"videoPath\":\"{}\",\"preScript\":\"{}\",\"postScript\":\"{}\",\"notes\":\"{}\",\"clut\":[{}],\"audioTracks\":[",
                json_escape(&t.id),
                json_escape(&t.name),
                t.vts,
                json_escape(&t.video_path),
                json_escape(&t.pre_script),
                json_escape(&t.post_script),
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
                    "{{\"label\":\"{}\",\"language\":\"{}\",\"path\":\"{}\"}}",
                    json_escape(&tr.label),
                    json_escape(&tr.language),
                    json_escape(&tr.path)
                );
            }
            out.push_str("],\"subtitleTracks\":[");
            for (si, tr) in t.subtitle_tracks.iter().enumerate() {
                if si > 0 {
                    out.push(',');
                }
                let _ = write!(
                    out,
                    "{{\"label\":\"{}\",\"language\":\"{}\",\"path\":\"{}\"}}",
                    json_escape(&tr.label),
                    json_escape(&tr.language),
                    json_escape(&tr.path)
                );
            }
            out.push_str("],\"chapters\":[");
            for (ci, ch) in t.chapters.iter().enumerate() {
                if ci > 0 {
                    out.push(',');
                }
                let _ = write!(
                    out,
                    "{{\"name\":\"{}\",\"gopIndex\":{}}}",
                    json_escape(&ch.name),
                    ch.gop_index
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
        let _ = writeln!(out, "\n  ]");
        out.push_str("}\n");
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
                label: "Main Audio".to_string(),
                language: "en".to_string(),
                path: s.to_string(),
            });
        }
        if let Some(s) = root.get_str("subpPath")
            && !s.is_empty()
        {
            t.subtitle_tracks.push(TrackRef {
                label: "Subtitles 1".to_string(),
                language: "en".to_string(),
                path: s.to_string(),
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
                notes: a.get_str("notes").unwrap_or_default().to_string(),
            })
            .collect();
    }
    proj
}

fn parse_v2_project(root: &JsonValue) -> QuarkProject {
    let mut proj = QuarkProject {
        schema_version: root
            .get_u64("schemaVersion")
            .unwrap_or(u64::from(PROJECT_SCHEMA_VERSION)) as u32,
        ..QuarkProject::default()
    };

    if let Some(meta) = root.get("meta") {
        proj.meta = ProjectMeta {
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
        };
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
                id: m
                    .get_str("id")
                    .map_or_else(|| format!("menu_{i}"), str::to_string),
                name: m.get_str("name").unwrap_or("Menu").to_string(),
                domain: m.get_str("domain").unwrap_or("VTSM").to_string(),
                vts: m.get_u64("vts").unwrap_or(1) as u8,
                menu_id: m.get_u64("menuId").unwrap_or(3) as u8,
                still_time: m.get_u64("stillTime").unwrap_or(255) as u8,
                video_path: m.get_str("videoPath").unwrap_or_default().to_string(),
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
                                label: tr.get_str("label").unwrap_or("Audio").to_string(),
                                language: tr.get_str("language").unwrap_or("en").to_string(),
                                path: tr.get_str("path").unwrap_or_default().to_string(),
                            })
                            .collect()
                    }),
                subtitle_tracks: t
                    .get("subtitleTracks")
                    .and_then(JsonValue::as_array)
                    .map_or_else(Vec::new, |arr| {
                        arr.iter()
                            .map(|tr| TrackRef {
                                label: tr.get_str("label").unwrap_or("Subtitles").to_string(),
                                language: tr.get_str("language").unwrap_or("en").to_string(),
                                path: tr.get_str("path").unwrap_or_default().to_string(),
                            })
                            .collect()
                    }),
                chapters: t.get("chapters").and_then(JsonValue::as_array).map_or_else(
                    || {
                        vec![NamedChapter {
                            name: "Chapter 1".to_string(),
                            gop_index: 0,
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

fn lang_code_2(s: &str) -> [u8; 2] {
    let b = s.as_bytes();
    if b.len() >= 2 {
        [b[0].to_ascii_lowercase(), b[1].to_ascii_lowercase()]
    } else {
        *b"en"
    }
}

fn compile_button_cmd(raw: &str, domain: VmDomain) -> Result<VmCommand, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(VmCommand::NOP);
    }
    let normalized = if trimmed.contains('(') || trimmed.ends_with(';') {
        trimmed.to_string()
    } else {
        let parts: Vec<&str> = trimmed.split_whitespace().collect();
        match parts.as_slice() {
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
        }
    };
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
        vmgm_menus.push(compile_menu_spec(m, VmDomain::Vmgm, standard)?);
    }
    if vmgm_menus.is_empty() {
        vmgm_menus.push(MenuSpec {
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
            menus.push(compile_menu_spec(m, VmDomain::Vtsm, standard)?);
        }

        let mut titles = Vec::new();
        for t in project.titles.iter().filter(|t| t.vts.max(1) == vts_nr) {
            let video_es = if t.video_path.trim().is_empty() {
                build_synthetic_mpeg2_stream(standard, 6, 12)
            } else {
                fs::read(t.video_path.trim())
                    .map_err(|e| format!("read title video `{}`: {e}", t.video_path))?
            };
            let mut audio_tracks = Vec::new();
            for tr in &t.audio_tracks {
                if !tr.path.trim().is_empty() {
                    let bytes = fs::read(tr.path.trim())
                        .map_err(|e| format!("read audio `{}`: {e}", tr.path))?;
                    audio_tracks.push((lang_code_2(&tr.language), bytes));
                }
            }
            if audio_tracks.is_empty() {
                audio_tracks.push((
                    lang_code_2(&project.settings.default_language),
                    build_synthetic_ac3_stream(80),
                ));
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
                            stream_idx: s_idx as u8,
                            pts_offset_ticks: ev.pts_90khz,
                            packet: ev.packet,
                        });
                    }
                }
            }
            let chapter_gops: Vec<usize> = if t.chapters.is_empty() {
                vec![0]
            } else {
                t.chapters.iter().map(|c| c.gop_index).collect()
            };
            titles.push(TitleSpec {
                video_es,
                audio_tracks,
                spu_events,
                chapter_gops,
                clut: Some(t.clut),
                pre_script: t.pre_script.clone(),
                post_script: t.post_script.clone(),
                uop_ctl: PuoMask(0),
            });
        }
        if titles.is_empty() {
            titles.push(TitleSpec {
                video_es: build_synthetic_mpeg2_stream(standard, 6, 12),
                audio_tracks: vec![(*b"en", build_synthetic_ac3_stream(80))],
                spu_events: Vec::new(),
                chapter_gops: vec![0],
                clut: None,
                pre_script: String::new(),
                post_script: "call_ss_vtsm(3, 1);".to_string(),
                uop_ctl: PuoMask(0),
            });
        }

        title_sets.push(VtsSpec {
            language_code: lang_code_2(&project.settings.default_language),
            menus,
            titles,
        });
    }

    let disc_spec = DiscSpec {
        volume_id: volume_id.clone(),
        provider_id: project.settings.provider_id.clone(),
        standard,
        first_play_script: project.settings.first_play_script.clone(),
        vmgm_language: lang_code_2(&project.settings.default_language),
        vmgm_menus,
        title_sets,
    };

    let compiled = compile_disc(&disc_spec).map_err(|e| format!("compile disc: {e}"))?;
    let out_root =
        override_out_dir.unwrap_or_else(|| Path::new(project.settings.output_dir.trim()));
    compiled
        .write_video_ts(out_root)
        .map_err(|e| format!("write VIDEO_TS to {}: {e}", out_root.display()))?;
    let video_ts_dir = out_root.join("VIDEO_TS");
    let verification = verify_video_ts(&video_ts_dir);

    let iso_target = override_iso_path.or_else(|| {
        let s = project.settings.iso_path.trim();
        if s.is_empty() {
            None
        } else {
            Some(Path::new(s))
        }
    });
    let iso_written = if let Some(iso_path) = iso_target {
        if let Some(parent) = iso_path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|e| format!("create iso dir: {e}"))?;
        }
        let iso = build_dvd_iso(&compiled, 0);
        iso.write_to_file(iso_path)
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

fn compile_menu_spec(
    m: &ProjectMenu,
    domain: VmDomain,
    standard: VideoStandard,
) -> Result<MenuSpec, String> {
    let menu_video = if m.video_path.trim().is_empty() {
        build_synthetic_mpeg2_stream(standard, 1, 6)
    } else {
        fs::read(m.video_path.trim())
            .map_err(|e| format!("read menu video `{}`: {e}", m.video_path))?
    };

    let mut buttons = Vec::with_capacity(m.buttons.len());
    for b in &m.buttons {
        let cmd = compile_button_cmd(&b.command, domain)?;
        buttons.push(ButtonInfo {
            color_scheme: b.scheme.clamp(1, 3),
            x_start: b.x1,
            x_end: b.x2.max(b.x1.saturating_add(4)),
            auto_action: false,
            y_start: b.y1,
            y_end: b.y2.max(b.y1.saturating_add(4)),
            up: b.up.max(1),
            down: b.down.max(1),
            left: b.left.max(1),
            right: b.right.max(1),
            command: cmd,
        });
    }
    if buttons.len() > 36 {
        return Err(format!(
            "menu `{}` has {} buttons, exceeding the DVD-Video hardware maximum of 36",
            m.name,
            buttons.len()
        ));
    }
    let hli = if buttons.is_empty() {
        None
    } else {
        let btn_count = buttons.len() as u8;
        Some(Hli {
            gi: HliGi {
                hli_ss: 1,
                hli_s_ptm: 45_000,
                hli_e_ptm: 0xFFFF_FFFF,
                btn_se_e_ptm: 0xFFFF_FFFF,
                btn_md_groups: 1,
                btn_group_types: [1, 0, 0],
                btn_offset: 0,
                nr_of_buttons: btn_count,
                nr_of_numeric_buttons: btn_count,
                forced_selected_btn: 1,
                forced_activated_btn: 0,
            },
            color_schemes: [
                (m.color_schemes[0][0], m.color_schemes[0][1]),
                (m.color_schemes[1][0], m.color_schemes[1][1]),
                (m.color_schemes[2][0], m.color_schemes[2][1]),
            ],
            buttons,
        })
    };

    let spu_events = build_menu_spu_events(m, standard)?;
    Ok(MenuSpec {
        menu_id: m.menu_id,
        still_time: m.still_time,
        pre_script: m.pre_script.clone(),
        post_script: m.post_script.clone(),
        video_es: Some(menu_video),
        audio_es: None,
        hli,
        spu_events,
        clut: Some(m.clut),
        uop_ctl: PuoMask(0),
    })
}
