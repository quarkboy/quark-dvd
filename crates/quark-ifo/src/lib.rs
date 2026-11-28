//! Multi-VTS DVD-Video IFO/BUP compiler, 1 GiB VOB splitter, 32 KiB ECC layout engine,
//! `CellTimes.txt` GOP snapper, and `Get VTS Sectors` repair utility.
//!
//! Supports commercial DVD-Video mastering metadata: Region Mask (`VMG_CAT`), Box-Set
//! volumes/side, Parental Management (`PTL_MAIT`), multi-mode 16:9+4:3 menu button groups,
//! PGC Random/Shuffle playback, per-cell still/seamless/commands, and audio/SPU IFO attributes.

pub mod celltimes;
pub mod fix_sectors;
pub mod pgc_layout;

use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::Path;

use quark_es::audio::analyze_audio_auto;
use quark_es::mpeg2::analyze_mpeg2_video;
use quark_mux::{DEFAULT_INITIAL_PTM, MuxAudioTrack, MuxJob, MuxSpuEvent};
use quark_spec::ifo::{
    CellAddrEntry, CellAddrTable, MenuLanguageUnit, PgcEntry, PgciUt, Pgcit, PttEntry, TimeMap,
    TitleInfo, VmgIfo, VobuAddrMap, VtsIfo, VtsPttSrpt, VtsTmapti,
};
use quark_spec::pgc::{CellPlayback, CellPosition, Pgc, PgcCommandTable};
use quark_spec::types::{
    AudioAttributes, DvdTime, FrameRate, PuoMask, SubpictureAttributes, VideoAttributes,
    VideoStandard,
};
use quark_spec::vob::Hli;
use quark_spec::{
    DVD_SPEC_VERSION_1_1, ECC_BLOCK_SECTORS, MAX_VOB_FILE_SIZE, MAX_VTS_COUNT, SECTOR_SIZE,
};
use quark_vm::VmDomain;
use quark_vm::script::compile_script;

pub fn logical_audio_slots(layout: Option<&pgc_layout::PgcLayout>, physical: u8) -> Vec<usize> {
    let slots: Vec<_> = layout
        .filter(|l| !l.audio_attrs.is_empty() || !l.subp_attrs.is_empty())
        .into_iter()
        .flat_map(|l| l.pgc.audio_control.iter().enumerate())
        .filter(|(_, c)| **c & 0x8700 == 0x8000 | u16::from(physical) << 8)
        .map(|(i, _)| i)
        .collect();
    if slots.is_empty() {
        vec![usize::from(physical)]
    } else {
        slots
    }
}

/// Errors returned while compiling a DVD-Video disc structure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IfoError {
    InvalidSpec(String),
    Es(quark_es::EsError),
    Mux(quark_mux::MuxError),
    MuxAt(String, quark_mux::MuxError),
    Vm(quark_vm::VmError),
    Spec(quark_spec::SpecError),
}

impl From<quark_es::EsError> for IfoError {
    fn from(v: quark_es::EsError) -> Self {
        Self::Es(v)
    }
}
impl From<quark_mux::MuxError> for IfoError {
    fn from(v: quark_mux::MuxError) -> Self {
        Self::Mux(v)
    }
}
impl From<quark_vm::VmError> for IfoError {
    fn from(v: quark_vm::VmError) -> Self {
        Self::Vm(v)
    }
}
impl From<quark_spec::SpecError> for IfoError {
    fn from(v: quark_spec::SpecError) -> Self {
        Self::Spec(v)
    }
}

impl fmt::Display for IfoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidSpec(m) => write!(f, "invalid disc spec: {m}"),
            Self::Es(e) => write!(f, "{e}"),
            Self::Mux(e) => write!(f, "{e}"),
            Self::MuxAt(object, e) => write!(f, "{object}: {e}"),
            Self::Vm(e) => write!(f, "{e}"),
            Self::Spec(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for IfoError {}

pub type IfoResult<T> = Result<T, IfoError>;

/// Specification for a menu PGC (in `VMGM` or `VTSM`).
#[derive(Debug, Clone)]
pub struct MenuSpec {
    /// Entry menu ID (`2` = Title Menu in VMGM; `3` = Root, `4` = Subp, `5` = Audio, `6` = Angle, `7` = PTT in VTSM; `0` = non-entry PGC).
    pub menu_id: u8,
    pub layout: Option<pgc_layout::PgcLayout>,
    pub still_time: u8,
    pub pre_script: String,
    pub post_script: String,
    /// Optional elementary MPEG-2 video stream for this menu (if `None`, produces a dummy PGC).
    pub video_es: Option<Vec<u8>>,
    /// Optional elementary audio stream for a motion/still-with-audio menu.
    pub audio_es: Option<Vec<u8>>,
    /// Optional Highlight Information (`HLI`) buttons.
    pub hli: Option<Hli>,
    /// Optional SPU overlay events.
    pub spu_events: Vec<MuxSpuEvent>,
    /// Optional 16-entry YCbCr PGC Color Look-Up Table (`0x00YYCbCr`).
    pub clut: Option<[u32; 16]>,
    pub uop_ctl: PuoMask,
}

/// Optional per-chapter/cell playback flags for authored titles.
#[derive(Debug, Clone, Default)]
pub struct CellSpec {
    /// Per-cell still time in seconds (`0` = none, `1..=254` = seconds, `255` = infinite).
    pub still_time: u8,
    /// Seamless playback joint with previous cell (automatically cleared if previous cell has a still pause or cell command).
    pub seamless: bool,
    /// Optional single DVD-VM command executed at the end of this cell.
    pub cell_cmd: String,
}

/// Specification for a single Title inside a VTS.
#[derive(Debug, Clone)]
pub struct TitleSpec {
    pub audio_ids: Vec<u8>,
    pub subp_ids: Vec<u8>,
    pub layout: Option<pgc_layout::PgcLayout>,
    /// Elementary MPEG-1/2 video stream bytes.
    pub video_es: Vec<u8>,
    /// Elementary audio tracks (`(language_code, bytes)`).
    pub audio_tracks: Vec<([u8; 2], Vec<u8>)>,
    /// Optional `(code_extension, application_mode)` per audio track.
    pub audio_extensions: Vec<(u8, u8)>,
    /// Language of each logical subtitle track in stream-index order.
    pub subtitle_languages: Vec<[u8; 2]>,
    /// Optional `(code_extension, display_mode_mask)` per subtitle track.
    pub subp_extensions: Vec<(u8, u8)>,
    /// Pre-encoded SPU events.
    pub spu_events: Vec<MuxSpuEvent>,
    /// 0-based GOP indices where chapters/cells begin (defaults to `[0]`).
    pub chapter_gops: Vec<usize>,
    /// Optional per-chapter cell settings (aligned with `chapter_gops`).
    pub chapter_cells: Vec<CellSpec>,
    /// Optional 16-entry YCbCr PGC Color Look-Up Table (`0x00YYCbCr`) for subtitle streams.
    pub clut: Option<[u32; 16]>,
    pub pre_script: String,
    pub post_script: String,
    pub uop_ctl: PuoMask,
    pub still_time: u8,
    pub pg_playback_mode: u8,
    pub next_pgc_nr: u16,
    pub prev_pgc_nr: u16,
    pub goup_pgc_nr: u16,
    /// Parental level (`0` = none/unrated, `1..=8` = G..NC-17/Adult).
    pub parental_level: u8,
}

/// Specification for one Video Title Set (`VTS_xx`).
#[derive(Debug, Clone)]
pub struct VtsSpec {
    pub language_code: [u8; 2],
    pub menus: Vec<MenuSpec>,
    pub titles: Vec<TitleSpec>,
}

/// Complete declarative authoring specification for a DVD-Video disc.
#[derive(Debug, Clone)]
pub struct DiscSpec {
    pub volume_id: String,
    pub provider_id: String,
    pub standard: VideoStandard,
    pub first_play_script: String,
    pub vmgm_language: [u8; 2],
    pub vmgm_menus: Vec<MenuSpec>,
    pub title_sets: Vec<VtsSpec>,
    /// Region prohibition bitmask (`0x00` = Region-Free; bit `i` prohibits Region `i+1`).
    pub region_mask: u8,
    pub nbr_of_volumes: u16,
    pub volume_number: u16,
    pub disc_side: u8,
    /// Optional 2-letter ISO-3166 country code (e.g. `*b"US"`) to emit `PTL_MAIT`.
    pub parental_country: Option<[u8; 2]>,
    /// Permit 4:3 Letterbox display on 16:9 video (`V_ATR`).
    pub permit_letterbox: bool,
    /// Permit 4:3 Pan-Scan display on 16:9 video (`V_ATR`).
    pub permit_pan_scan: bool,
}

/// A single physical file inside `VIDEO_TS` in strict DVD-Video sector order.
#[derive(Debug, Clone)]
pub struct DiscFile {
    /// Uppercase 8.3 filename (e.g., `"VIDEO_TS.IFO"`, `"VTS_01_1.VOB"`).
    pub name: String,
    /// Exact sector-aligned file bytes.
    pub data: Vec<u8>,
    /// Number of zero padding sectors to insert *before* this file on optical media
    /// (used for 32 KiB ECC separation between `.IFO` and `.BUP`).
    pub pre_gap_sectors: u32,
}

/// Compiled DVD-Video disc ready to be written to `VIDEO_TS/` or mastered into an `.iso`.
#[derive(Debug, Clone)]
pub struct CompiledDisc {
    pub volume_id: String,
    pub files: Vec<DiscFile>,
    pub total_sectors: u32,
}

impl CompiledDisc {
    /// Writes all compiled files into `root/VIDEO_TS/` (plus an empty `root/AUDIO_TS/`).
    pub fn write_video_ts(&self, root: &Path) -> io::Result<()> {
        self.write_video_ts_checked(root, |_| Ok(()))
    }

    /// Validates the freshly written generation before replacing an existing directory.
    pub fn write_video_ts_checked<T>(
        &self,
        root: &Path,
        check: impl FnOnce(&Path) -> io::Result<T>,
    ) -> io::Result<T> {
        let video_ts = root.join("VIDEO_TS");
        let audio_ts = root.join("AUDIO_TS");
        fs::create_dir_all(&audio_ts)?;
        let staging = root.join(".quark-video-ts-publish");
        fs::create_dir(&staging).map_err(|e| {
            io::Error::new(
                e.kind(),
                format!("cannot reserve {} for publication: {e}", staging.display()),
            )
        })?;
        let new = staging.join("new");
        let previous = staging.join("previous");
        let result = (|| {
            fs::create_dir(&new)?;
            for file in &self.files {
                if !is_authored_filename(&file.name) {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!("invalid authored file name {}", file.name),
                    ));
                }
                let mut output = fs::File::create_new(new.join(&file.name))?;
                output.write_all(&file.data)?;
                output.sync_all()?;
            }
            let checked = check(&new)?;
            match fs::symlink_metadata(&video_ts) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    fs::rename(&new, &video_ts)?;
                    return Ok(checked);
                }
                Ok(meta) if meta.is_dir() => (),
                Ok(_) => return Err(io::Error::other("VIDEO_TS is not a directory")),
                Err(e) => return Err(e),
            }
            for entry in fs::read_dir(&video_ts)? {
                let entry = entry?;
                if !entry.file_type()?.is_file() {
                    return Err(io::Error::other(format!(
                        "cannot preserve non-file entry {}",
                        entry.path().display()
                    )));
                }
                let name = entry.file_name();
                if !name.to_str().is_some_and(is_authored_filename) {
                    let target = new.join(name);
                    if fs::hard_link(entry.path(), &target).is_err() {
                        fs::copy(entry.path(), target)?;
                    }
                }
            }
            fs::rename(&video_ts, &previous)?;
            if let Err(e) = fs::rename(&new, &video_ts) {
                fs::rename(&previous, &video_ts).map_err(|restore| {
                    io::Error::other(format!(
                        "publish failed ({e}); previous VIDEO_TS saved at {}: {restore}",
                        previous.display()
                    ))
                })?;
                return Err(e);
            }
            fs::remove_dir_all(&previous)?;
            Ok(checked)
        })();
        // Keep the previous generation available if restoring or cleaning it failed.
        if !previous.try_exists()? {
            fs::remove_dir_all(&staging)?;
        }
        result
    }
}

fn is_authored_filename(name: &str) -> bool {
    let Some((stem, extension)) = name.rsplit_once('.') else {
        return false;
    };
    if stem == "VIDEO_TS" {
        return matches!(extension, "IFO" | "BUP" | "VOB");
    }
    matches!(
        stem.as_bytes(),
        [
            b'V',
            b'T',
            b'S',
            b'_',
            b'0'..=b'9',
            b'0'..=b'9',
            b'_',
            b'0'..=b'9'
        ]
    ) && (extension == "VOB" || (stem.ends_with("_0") && matches!(extension, "IFO" | "BUP")))
}

fn check_stream_issues(issues: &[quark_es::ComplianceIssue]) -> Result<(), IfoError> {
    if let Some(issue) = issues
        .iter()
        .find(|issue| issue.severity == quark_es::IssueSeverity::Error)
    {
        return Err(IfoError::InvalidSpec(issue.to_string()));
    }
    Ok(())
}

struct CompiledVts {
    vts_nr: u8,
    ifo_bytes: Vec<u8>,
    menu_vob: Option<Vec<u8>>,
    title_vob_chunks: Vec<Vec<u8>>,
    bup_pre_gap: u32,
    total_sectors: u32,
    title_chapter_counts: Vec<u16>,
}

/// GOP indices used for physical cells, programs and DVD part-of-title entries.
#[derive(Debug)]
pub struct TitleNavigation {
    pub cell_gops: Vec<usize>,
    pub program_gops: Vec<usize>,
    pub chapters: Vec<usize>,
}

pub fn title_navigation(
    chapter_gops: &[usize],
    layout: Option<&pgc_layout::PgcLayout>,
) -> IfoResult<TitleNavigation> {
    let mut cell_gops = chapter_gops.to_vec();
    let mut program_gops = chapter_gops.to_vec();
    if let Some(layout) = layout {
        cell_gops.extend_from_slice(&layout.cell_start_gops);
        for &cell in &layout.pgc.program_map {
            let gop = cell
                .checked_sub(1)
                .and_then(|c| layout.cell_start_gops.get(usize::from(c)))
                .ok_or_else(|| {
                    IfoError::InvalidSpec("title program references missing cell".into())
                })?;
            program_gops.push(*gop);
        }
    }
    cell_gops.push(0);
    cell_gops.sort_unstable();
    cell_gops.dedup();
    program_gops.push(0);
    program_gops.sort_unstable();
    program_gops.dedup();
    if cell_gops.len() > 255 {
        return Err(IfoError::InvalidSpec("title exceeds 255 cells".into()));
    }
    let mut chapters = if layout.is_some() {
        chapter_gops.to_vec()
    } else {
        program_gops.clone()
    };
    if chapters.is_empty() {
        chapters.push(0);
    }
    Ok(TitleNavigation {
        cell_gops,
        program_gops,
        chapters,
    })
}

/// Compiles a complete multi-VTS `DiscSpec` into sector-accurate `.IFO`, `.BUP`, and `.VOB` files.
pub fn compile_disc(spec: &DiscSpec) -> IfoResult<CompiledDisc> {
    compile_disc_in_title_order(spec, &[])
}

/// Compiles TT_SRPT in the supplied global title order. Each number selects the next local title in that VTS.
pub fn compile_disc_in_title_order(spec: &DiscSpec, order: &[u8]) -> IfoResult<CompiledDisc> {
    compile_disc_with_progress(spec, order, |_, _, _, _| true)
}

/// Reports VTS and title numbers, then completed and total VOBUs during the title mux.
pub fn compile_disc_with_progress(
    spec: &DiscSpec,
    order: &[u8],
    mut progress: impl FnMut(u8, usize, usize, usize) -> bool,
) -> IfoResult<CompiledDisc> {
    if spec.title_sets.is_empty() || spec.title_sets.len() > usize::from(MAX_VTS_COUNT) {
        return Err(IfoError::InvalidSpec(format!(
            "title_sets count must be 1..={MAX_VTS_COUNT} (got {})",
            spec.title_sets.len()
        )));
    }

    let (default_video_attr, zero_time, frame_rate) = match spec.standard {
        VideoStandard::Ntsc => (
            VideoAttributes::ntsc_16x9_mpeg2(),
            DvdTime::ZERO_NTSC,
            FrameRate::Ntsc2997,
        ),
        VideoStandard::Pal => (
            VideoAttributes::pal_16x9_mpeg2(),
            DvdTime::ZERO_PAL,
            FrameRate::Pal25,
        ),
    };

    // --- 1. Compile First-Play PGC & VMGM ---
    let mut fp_pgc = Pgc::dummy(zero_time);
    fp_pgc.commands = PgcCommandTable {
        pre_commands: compile_script(&spec.first_play_script, VmDomain::FirstPlay)?,
        post_commands: Vec::new(),
        cell_commands: Vec::new(),
    };

    let (vmgm_vob, vmgm_pgci_ut, vmgm_c_adt, vmgm_vobu_admap, vmgm_video_attr, vmgm_audio_attr) =
        compile_menu_domain(
            &spec.vmgm_menus,
            spec.vmgm_language,
            VmDomain::Vmgm,
            default_video_attr,
            zero_time,
            frame_rate,
        )?;

    // --- 2. Compile each VTS ---
    let mut compiled_vts_list: Vec<CompiledVts> = Vec::with_capacity(spec.title_sets.len());

    for (idx, vts_spec) in spec.title_sets.iter().enumerate() {
        let vts_nr = (idx + 1) as u8;
        if vts_spec.titles.is_empty() {
            return Err(IfoError::InvalidSpec(format!(
                "VTS {vts_nr} must contain at least one title"
            )));
        }

        let (vtsm_vob, vtsm_pgci_ut, vtsm_c_adt, vtsm_vobu_admap, vtsm_video_attr, vtsm_audio_attr) =
            compile_menu_domain(
                &vts_spec.menus,
                vts_spec.language_code,
                VmDomain::Vtsm,
                default_video_attr,
                zero_time,
                frame_rate,
            )?;

        // Mux all titles in this VTS into a unified VTS title VOB stream
        let mut title_vob_chunks = Vec::new();
        let mut title_sectors = 0u32;
        let mut vts_c_adt_cells: Vec<CellAddrEntry> = Vec::new();
        let mut vts_vobu_sectors: Vec<u32> = Vec::new();
        let mut pgcit_entries: Vec<PgcEntry> = Vec::new();
        let mut ptt_titles: Vec<Vec<PttEntry>> = Vec::new();
        let mut tmaps: Vec<TimeMap> = Vec::new();
        let mut title_chapter_counts: Vec<u16> = Vec::new();

        let mut vts_video_attr = default_video_attr;
        let original = vts_spec
            .titles
            .iter()
            .filter_map(|t| t.layout.as_ref())
            .find(|l| !l.audio_attrs.is_empty() || !l.subp_attrs.is_empty());
        let mut vts_audio_attrs: Vec<AudioAttributes> =
            original.map_or_else(Vec::new, |l| l.audio_attrs.clone());
        let mut audio_seen = [false; 8];
        let mut sub_seen = [false; 32];
        let mut vts_subp_attrs = original.map_or_else(Vec::new, |l| l.subp_attrs.clone());

        for (t_idx, title) in vts_spec.titles.iter().enumerate() {
            if !progress(vts_nr, t_idx + 1, 0, 0) {
                return Err(quark_mux::MuxError::Cancelled.into());
            }
            let vob_id = (t_idx + 1) as u16;
            let video_info = analyze_mpeg2_video(&title.video_es)?;
            check_stream_issues(&video_info.issues)?;
            let video_attr = video_info.to_video_attributes();
            if video_info.standard != spec.standard || (t_idx > 0 && video_attr != vts_video_attr) {
                return Err(IfoError::InvalidSpec(format!(
                    "Incompatible video attributes in VTS {vts_nr} title {}",
                    t_idx + 1
                )));
            }
            vts_video_attr = video_attr;

            let source = title
                .layout
                .as_ref()
                .filter(|l| !l.audio_attrs.is_empty() || !l.subp_attrs.is_empty());
            let mut audio_control = [0u16; 8];
            let mut subp_control = [0u32; 32];
            let mut parsed_audio = Vec::with_capacity(title.audio_tracks.len());
            for (i, (lang, bytes)) in title.audio_tracks.iter().enumerate() {
                let physical = title.audio_ids.get(i).copied().unwrap_or(i as u8);
                if physical >= 8 {
                    return Err(IfoError::InvalidSpec("audio stream index exceeds 7".into()));
                }
                let info = analyze_audio_auto(bytes)?;
                check_stream_issues(&info.issues)?;
                let mut attr = info.to_audio_attributes(*lang);
                if let Some(&(code_ext, app_mode)) = title.audio_extensions.get(i) {
                    attr.code_extension = code_ext;
                    attr.application_mode = app_mode;
                }
                for slot in logical_audio_slots(source, physical) {
                    audio_control[slot] = 0x8000 | u16::from(physical) << 8;
                    if slot > vts_audio_attrs.len() {
                        return Err(IfoError::InvalidSpec(
                            "gap in logical audio stream table".into(),
                        ));
                    }
                    if let Some(existing) = vts_audio_attrs.get_mut(slot) {
                        if audio_seen[slot] && !existing.compatible_slot(&attr) {
                            return Err(IfoError::InvalidSpec(format!(
                                "Incompatible VTS {vts_nr} audio slot {}",
                                slot + 1
                            )));
                        }
                        let channels = if audio_seen[slot] {
                            existing.channels.max(attr.channels)
                        } else {
                            attr.channels
                        };
                        *existing = AudioAttributes {
                            channels,
                            code_extension: if source.is_some() {
                                existing.code_extension
                            } else {
                                attr.code_extension
                            },
                            application_info: existing.application_info,
                            application_mode: if source.is_some() {
                                existing.application_mode
                            } else {
                                attr.application_mode
                            },
                            ..attr
                        };
                    } else {
                        vts_audio_attrs.push(attr);
                    }
                    audio_seen[slot] = true;
                }
                parsed_audio.push((bytes.as_slice(), info));
            }
            let count = if title.subp_ids.is_empty() {
                title
                    .spu_events
                    .iter()
                    .map(|s| usize::from(s.stream_idx) + 1)
                    .max()
                    .unwrap_or(0)
                    .max(title.subtitle_languages.len())
            } else {
                title.subp_ids.len()
            };
            for i in 0..count {
                let physical = title.subp_ids.get(i).copied().unwrap_or(i as u8);
                if physical >= 32 {
                    return Err(IfoError::InvalidSpec(
                        "subtitle stream index exceeds 31".into(),
                    ));
                }
                let slots: Vec<_> = source
                    .into_iter()
                    .flat_map(|l| l.pgc.subp_control.iter().copied().enumerate())
                    .filter(|(_, c)| {
                        c & 0x8000_0000 != 0
                            && [0, 8, 16, 24]
                                .iter()
                                .any(|s| ((c >> s) & 31) == u32::from(physical))
                    })
                    .collect();
                let (subp_code_ext, subp_disp_mask) =
                    title.subp_extensions.get(i).copied().unwrap_or((1, 0));
                let fallback_word = if subp_disp_mask == 0 {
                    0x8000_0000 | (u32::from(physical) * 0x0101_0101)
                } else {
                    let p = u32::from(physical);
                    let wide = if (subp_disp_mask & 1) != 0 { p } else { 0 };
                    let lb = if (subp_disp_mask & 2) != 0 { p } else { 0 };
                    let ps = if (subp_disp_mask & 4) != 0 { p } else { 0 };
                    0x8000_0000 | (p << 24) | (wide << 16) | (lb << 8) | ps
                };
                let fallback = [(usize::from(physical), fallback_word)];
                let mapped = if slots.is_empty() {
                    &fallback[..]
                } else {
                    slots.as_slice()
                };
                for &(slot, control) in mapped {
                    subp_control[slot] = control;
                    let indexed = title
                        .subtitle_languages
                        .get(i)
                        .copied()
                        .unwrap_or(vts_spec.language_code);
                    // One physical overlay can be shared by several logical languages.
                    let lang = if mapped.len() > 1 {
                        source
                            .and_then(|l| l.subp_attrs.get(slot))
                            .map_or(indexed, |a| a.language_code)
                    } else {
                        indexed
                    };
                    if slot > vts_subp_attrs.len() {
                        return Err(IfoError::InvalidSpec(
                            "gap in logical subtitle table".into(),
                        ));
                    }
                    let mut attr = SubpictureAttributes::rle(lang);
                    attr.code_extension = subp_code_ext;
                    if let Some(existing) = vts_subp_attrs.get_mut(slot) {
                        if sub_seen[slot] && existing.language_code != lang {
                            return Err(IfoError::InvalidSpec(format!(
                                "Conflicting language for VTS {vts_nr} subtitle {}",
                                slot + 1
                            )));
                        }
                        existing.language_code = lang;
                        existing.language_present = attr.language_present;
                        if source.is_none() {
                            existing.code_extension = attr.code_extension;
                        }
                    } else {
                        vts_subp_attrs.push(attr);
                    }
                    sub_seen[slot] = true;
                }
            }
            let audio_tracks: Vec<MuxAudioTrack<'_>> = parsed_audio
                .iter()
                .map(|(data, info)| MuxAudioTrack {
                    data,
                    info: info.clone(),
                })
                .collect();

            if let Some(layout) = &title.layout {
                layout.validate_cells(video_info.gops.len())?;
            }
            let TitleNavigation {
                cell_gops,
                program_gops,
                chapters,
            } = title_navigation(&title.chapter_gops, title.layout.as_ref())?;
            let base_sector = title_sectors;
            let mux_out = quark_mux::mux_vob_with_progress(
                &MuxJob {
                    video_data: &title.video_es,
                    video_info: video_info.clone(),
                    audio_tracks,
                    spu_events: title.spu_events.clone(),
                    vob_id,
                    cell_start_gops: cell_gops.clone(),
                    hli: None,
                    uop_ctl: title.uop_ctl,
                    initial_ptm: DEFAULT_INITIAL_PTM,
                },
                title
                    .layout
                    .as_ref()
                    .map_or(&[][..], |l| l.highlights.as_slice()),
                title
                    .layout
                    .as_ref()
                    .filter(|l| l.cell_start_gops == cell_gops)
                    .map_or(&[][..], |l| l.timing.as_slice()),
                &title.audio_ids,
                |done, total| progress(vts_nr, t_idx + 1, done, total),
            )
            .map_err(|e| IfoError::MuxAt(format!("VTS {vts_nr} title {}", t_idx + 1), e))?;

            // Patch absolute VTS-relative LBNs if base_sector > 0
            let mut vob_bytes = mux_out.vob_bytes;
            if base_sector > 0 {
                patch_vob_lbn_offset(&mut vob_bytes, &mux_out.vobu_sectors, base_sector);
            }
            title_sectors += (vob_bytes.len() / SECTOR_SIZE) as u32;

            for &sec in &mux_out.vobu_sectors {
                vts_vobu_sectors.push(base_sector + sec);
            }

            let total_dur = ticks_to_dvd_time(video_info.total_duration_ticks, frame_rate);
            let mut pgc = Pgc::dummy(total_dur);
            pgc.prohibited_ops = title.uop_ctl;
            if let Some(layout) = &title.layout {
                pgc.next_pgc_nr = layout.pgc.next_pgc_nr;
                pgc.prev_pgc_nr = layout.pgc.prev_pgc_nr;
                pgc.goup_pgc_nr = layout.pgc.goup_pgc_nr;
                pgc.pg_playback_mode = layout.pgc.pg_playback_mode;
                pgc.still_time = layout.pgc.still_time;
                pgc.prohibited_ops = layout.pgc.prohibited_ops;
            } else {
                pgc.next_pgc_nr = title.next_pgc_nr;
                pgc.prev_pgc_nr = title.prev_pgc_nr;
                pgc.goup_pgc_nr = title.goup_pgc_nr;
                pgc.pg_playback_mode = title.pg_playback_mode;
                pgc.still_time = title.still_time;
            }
            pgc.audio_control = audio_control;
            pgc.subp_control = subp_control;
            if let Some(clut) = title.clut {
                for (dst, &word) in pgc.palette.iter_mut().zip(&clut) {
                    *dst = quark_spec::types::YCbCrColor {
                        y: ((word >> 16) & 0xFF) as u8,
                        cr: ((word >> 8) & 0xFF) as u8,
                        cb: (word & 0xFF) as u8,
                    };
                }
            }
            pgc.commands = PgcCommandTable {
                pre_commands: compile_script(&title.pre_script, VmDomain::VtsTitle)?,
                post_commands: compile_script(&title.post_script, VmDomain::VtsTitle)?,
                cell_commands: title
                    .layout
                    .as_ref()
                    .map_or_else(Vec::new, |l| l.pgc.commands.cell_commands.clone()),
            };

            // Derive IFO cell times and the elapsed-time seek map from the emitted NAV packs.
            let mut elapsed = vec![0u64];
            for &sector in &mux_out.vobu_sectors {
                let start = sector as usize * SECTOR_SIZE;
                let nav = quark_spec::vob::NavPack::parse(&vob_bytes[start..start + SECTOR_SIZE])?;
                let duration = nav.pci.vobu_e_ptm.wrapping_sub(nav.pci.vobu_s_ptm);
                elapsed.push(elapsed.last().copied().unwrap() + u64::from(duration));
            }
            let total_ticks = *elapsed.last().unwrap();
            pgc.playback_time = ticks_to_dvd_time(total_ticks, frame_rate);
            let mut ptts = Vec::new();
            for (c_idx, cell) in mux_out.cell_entries.iter().enumerate() {
                let abs_start = base_sector + cell.start_sector;
                let abs_last = base_sector + cell.last_sector;
                vts_c_adt_cells.push(CellAddrEntry {
                    vob_id: cell.vob_id,
                    cell_id: cell.cell_id,
                    start_sector: abs_start,
                    last_sector: abs_last,
                });
                let cell_num = (c_idx + 1) as u8;
                if program_gops.binary_search(&cell_gops[c_idx]).is_ok() {
                    pgc.program_map.push(cell_num);
                }
                let first = mux_out
                    .vobu_sectors
                    .partition_point(|&s| s < cell.start_sector);
                let end = mux_out
                    .vobu_sectors
                    .partition_point(|&s| s <= cell.last_sector);
                let duration = ticks_to_dvd_time(elapsed[end] - elapsed[first], frame_rate);
                let mut playback = CellPlayback::simple(abs_start, abs_last, duration);
                if let Some(l) = &title.layout {
                    let original = l
                        .cell_start_gops
                        .partition_point(|&g| g <= cell_gops[c_idx])
                        - 1;
                    let mut cell_info = l.pgc.cell_playback[original];
                    cell_info.first_sector = abs_start;
                    cell_info.last_sector = abs_last;
                    cell_info.first_ilvu_end_sector = 0;
                    cell_info.playback_time = duration;
                    if cell_gops.get(c_idx + 1) != l.cell_start_gops.get(original + 1) {
                        cell_info.cell_cmd_nr = 0;
                        cell_info.cell_still_time = 0;
                    }
                    playback = cell_info;
                } else if let Some(cs) = title.chapter_cells.get(c_idx) {
                    playback.cell_still_time = cs.still_time;
                    let prev_allows_seamless = pgc
                        .cell_playback
                        .last()
                        .is_some_and(|p| p.cell_still_time == 0 && p.cell_cmd_nr == 0);
                    playback.seamless_play = cs.seamless && prev_allows_seamless;
                    let cmd_src = cs.cell_cmd.trim();
                    if !cmd_src.is_empty() {
                        let compiled = compile_script(cmd_src, VmDomain::VtsTitle)?;
                        if let Some(&first_cmd) = compiled.first() {
                            pgc.commands.cell_commands.push(first_cmd);
                            playback.cell_cmd_nr = pgc.commands.cell_commands.len() as u8;
                        }
                    }
                }
                playback.last_vobu_start_sector = base_sector + mux_out.vobu_sectors[end - 1];
                pgc.cell_playback.push(playback);
                pgc.cell_position.push(CellPosition {
                    vob_id: cell.vob_id,
                    cell_id: cell.cell_id,
                });
            }
            for gop in chapters {
                let pgn = program_gops.binary_search(&gop).unwrap() + 1;
                if pgn > pgc.program_map.len() {
                    return Err(IfoError::InvalidSpec(
                        "chapter lies outside title video".into(),
                    ));
                }
                ptts.push(PttEntry {
                    pgcn: (t_idx + 1) as u16,
                    pgn: pgn as u16,
                });
            }

            title_chapter_counts.push(ptts.len() as u16);
            ptt_titles.push(ptts);
            let parental_mask = if title.parental_level > 0 {
                1u16 << (title.parental_level.clamp(1, 8) - 1)
            } else {
                0
            };
            pgcit_entries.push(PgcEntry {
                category_byte0: 0x80 | ((t_idx + 1) as u8 & 0x7F),
                block_mode: 0,
                parental_mask,
                pgc,
            });
            tmaps.push(TimeMap {
                time_unit: 1,
                entries: (90_000..total_ticks)
                    .step_by(90_000)
                    .map(|t| {
                        base_sector + mux_out.vobu_sectors[elapsed.partition_point(|&e| e <= t) - 1]
                    })
                    .collect(),
            });
            append_vob_segments(&mut title_vob_chunks, vob_bytes, MAX_VOB_FILE_SIZE as usize);
        }

        if title_vob_chunks.len() > 9 {
            return Err(IfoError::InvalidSpec(format!(
                "VTS {vts_nr} exceeds 9 VOB segments (9 GiB max per VTS)"
            )));
        }

        if vts_video_attr.aspect_ratio == quark_spec::types::AspectRatio::Ratio16x9 {
            vts_video_attr.permit_letterbox = spec.permit_letterbox;
            vts_video_attr.permit_pan_scan = spec.permit_pan_scan;
        }

        let mut vts_ifo = VtsIfo {
            vts_last_sector: 0,
            vtsi_last_sector: 0,
            spec_version: DVD_SPEC_VERSION_1_1,
            vts_category: 0,
            vtsm_vobs_sector: 0,
            vtstt_vobs_sector: 0,
            vtsm_video_attr,
            vtsm_audio_attr,
            vtsm_subp_attr: vtsm_vob
                .as_ref()
                .map(|_| SubpictureAttributes::rle(vts_spec.language_code)),
            vts_video_attr,
            vts_audio_attrs,
            vts_subp_attrs,
            ptt_srpt: VtsPttSrpt { titles: ptt_titles },
            pgcit: Pgcit {
                entries: pgcit_entries,
            },
            vtsm_pgci_ut,
            tmapti: Some(VtsTmapti { maps: tmaps }),
            vtsm_c_adt,
            vtsm_vobu_admap,
            vts_c_adt: CellAddrTable {
                nr_of_vobs: vts_spec.titles.len() as u16,
                cells: vts_c_adt_cells,
            },
            vts_vobu_admap: VobuAddrMap {
                vobu_start_sectors: vts_vobu_sectors,
            },
        };

        // Two-pass sector calculation + 32 KiB (16-sector) ECC separation between IFO and BUP
        let probe = vts_ifo.serialize()?;
        let vtsi_sectors = (probe.len() / SECTOR_SIZE) as u32;
        let menu_sectors = vtsm_vob
            .as_ref()
            .map_or(0u32, |b| (b.len() / SECTOR_SIZE) as u32);
        let intervening = menu_sectors + title_sectors;
        let bup_pre_gap = ECC_BLOCK_SECTORS.saturating_sub(vtsi_sectors + intervening);

        vts_ifo.vtsm_vobs_sector = if menu_sectors > 0 { vtsi_sectors } else { 0 };
        vts_ifo.vtstt_vobs_sector = vtsi_sectors + menu_sectors;
        let total_vts_sectors =
            vtsi_sectors + menu_sectors + title_sectors + bup_pre_gap + vtsi_sectors;
        vts_ifo.vts_last_sector = total_vts_sectors - 1;
        let ifo_bytes = vts_ifo.serialize()?;

        compiled_vts_list.push(CompiledVts {
            vts_nr,
            ifo_bytes,
            menu_vob: vtsm_vob,
            title_vob_chunks,
            bup_pre_gap,
            total_sectors: total_vts_sectors,
            title_chapter_counts,
        });
    }

    // --- 3. Assemble VIDEO_TS.IFO with exact TT_SRPT vts_start_sector offsets ---
    let mut provider_id = [b' '; 32];
    let prov_bytes = spec.provider_id.as_bytes();
    let copy_len = prov_bytes.len().min(32);
    provider_id[..copy_len].copy_from_slice(&prov_bytes[..copy_len]);

    let mut titles = Vec::new();
    let mut any_parental = spec.parental_country.is_some();
    for (vts_idx, vts) in compiled_vts_list.iter().enumerate() {
        for (tt_idx, &nr_of_ptts) in vts.title_chapter_counts.iter().enumerate() {
            let title_spec = spec
                .title_sets
                .get(vts_idx)
                .and_then(|vs| vs.titles.get(tt_idx));
            let level = title_spec.map_or(0, |t| t.parental_level);
            let is_random_or_shuffle = title_spec.is_some_and(|t| t.pg_playback_mode != 0);
            if level > 0 {
                any_parental = true;
            }
            titles.push(TitleInfo {
                playback_type: if is_random_or_shuffle { 0x7C } else { 0x3C },
                nr_of_angles: 1,
                nr_of_ptts,
                parental_id: if level > 0 {
                    u16::from(level.clamp(1, 8))
                } else {
                    0
                },
                vts_nr: vts.vts_nr,
                vts_title_nr: (tt_idx + 1) as u8,
                vts_start_sector: 0, // patched below
            });
        }
    }

    if titles.len() > usize::from(quark_spec::MAX_TITLE_COUNT) {
        return Err(IfoError::InvalidSpec(
            "DVD-Video permits at most 99 titles".into(),
        ));
    }
    if !order.is_empty() {
        if order.len() != titles.len() {
            return Err(IfoError::InvalidSpec(
                "global and local title counts differ".into(),
            ));
        }
        let mut ordered = Vec::with_capacity(titles.len());
        for &vts in order {
            let index = titles
                .iter()
                .position(|title| title.vts_nr == vts)
                .ok_or_else(|| IfoError::InvalidSpec(format!("no remaining title in VTS {vts}")))?;
            ordered.push(titles.remove(index));
        }
        titles = ordered;
    }

    let nbr_of_volumes = spec.nbr_of_volumes.max(1);
    let volume_number = spec.volume_number.clamp(1, nbr_of_volumes);
    let disc_side = spec.disc_side.clamp(1, 2);
    let ptl_mait = if any_parental {
        Some(quark_spec::ifo::PtlMait::standard_country(
            spec.parental_country.unwrap_or(*b"US"),
            compiled_vts_list.len() as u16,
        ))
    } else {
        None
    };

    let mut vmg_ifo = VmgIfo {
        vmg_last_sector: 0,
        vmgi_last_sector: 0,
        spec_version: DVD_SPEC_VERSION_1_1,
        vmg_category: u32::from(spec.region_mask) << 16,
        nbr_of_volumes,
        volume_number,
        disc_side,
        nr_of_title_sets: compiled_vts_list.len() as u16,
        provider_id,
        vmg_pos_code: 0,
        vmgm_vobs_sector: 0,
        vmgm_video_attr,
        vmgm_audio_attr,
        vmgm_subp_attr: vmgm_vob
            .as_ref()
            .map(|_| SubpictureAttributes::rle(spec.vmgm_language)),
        first_play_pgc: fp_pgc,
        titles,
        vmgm_pgci_ut,
        ptl_mait,
        vmgm_c_adt,
        vmgm_vobu_admap,
    };

    let vmg_probe = vmg_ifo.serialize()?;
    let vmgi_sectors = (vmg_probe.len() / SECTOR_SIZE) as u32;
    let vmgm_vob_sectors = vmgm_vob
        .as_ref()
        .map_or(0u32, |b| (b.len() / SECTOR_SIZE) as u32);
    let vmg_bup_gap = ECC_BLOCK_SECTORS.saturating_sub(vmgi_sectors + vmgm_vob_sectors);
    let vmg_total_sectors = vmgi_sectors + vmgm_vob_sectors + vmg_bup_gap + vmgi_sectors;
    vmg_ifo.vmgm_vobs_sector = if vmgm_vob_sectors > 0 {
        vmgi_sectors
    } else {
        0
    };
    vmg_ifo.vmg_last_sector = vmg_total_sectors - 1;

    // Assign exact `vts_start_sector` for every title in TT_SRPT
    let mut running_sector = vmg_total_sectors;
    let mut vts_starts = Vec::with_capacity(compiled_vts_list.len());
    for vts in &compiled_vts_list {
        vts_starts.push(running_sector);
        running_sector += vts.total_sectors;
    }
    for t in &mut vmg_ifo.titles {
        t.vts_start_sector = vts_starts[usize::from(t.vts_nr - 1)];
    }
    let headers: Vec<_> = compiled_vts_list
        .iter()
        .map(|vts| vts.ifo_bytes.as_slice())
        .collect();
    let vmg_bytes = vmg_ifo.serialize_with_vts_attributes(&headers)?;

    // --- 4. Emit DiscFile list in strict DVD-Video physical sector order ---
    let mut files = Vec::new();
    files.push(DiscFile {
        name: "VIDEO_TS.IFO".to_string(),
        data: vmg_bytes.clone(),
        pre_gap_sectors: 0,
    });
    if let Some(vob) = vmgm_vob {
        files.push(DiscFile {
            name: "VIDEO_TS.VOB".to_string(),
            data: vob,
            pre_gap_sectors: 0,
        });
    }
    files.push(DiscFile {
        name: "VIDEO_TS.BUP".to_string(),
        data: vmg_bytes,
        pre_gap_sectors: vmg_bup_gap,
    });

    for vts in compiled_vts_list {
        let nr = vts.vts_nr;
        files.push(DiscFile {
            name: format!("VTS_{nr:02}_0.IFO"),
            data: vts.ifo_bytes.clone(),
            pre_gap_sectors: 0,
        });
        if let Some(mvob) = vts.menu_vob {
            files.push(DiscFile {
                name: format!("VTS_{nr:02}_0.VOB"),
                data: mvob,
                pre_gap_sectors: 0,
            });
        }
        for (seg_idx, chunk) in vts.title_vob_chunks.into_iter().enumerate() {
            files.push(DiscFile {
                name: format!("VTS_{nr:02}_{}.VOB", seg_idx + 1),
                data: chunk,
                pre_gap_sectors: 0,
            });
        }
        files.push(DiscFile {
            name: format!("VTS_{nr:02}_0.BUP"),
            data: vts.ifo_bytes,
            pre_gap_sectors: vts.bup_pre_gap,
        });
    }

    Ok(CompiledDisc {
        volume_id: spec.volume_id.clone(),
        files,
        total_sectors: running_sector,
    })
}

#[allow(clippy::type_complexity)]
fn compile_menu_domain(
    menus: &[MenuSpec],
    language_code: [u8; 2],
    domain: VmDomain,
    default_video_attr: VideoAttributes,
    zero_time: DvdTime,
    frame_rate: FrameRate,
) -> IfoResult<(
    Option<Vec<u8>>,
    Option<PgciUt>,
    Option<CellAddrTable>,
    Option<VobuAddrMap>,
    VideoAttributes,
    Option<AudioAttributes>,
)> {
    if menus.is_empty() {
        return Ok((None, None, None, None, default_video_attr, None));
    }

    let mut combined_vob = Vec::new();
    let mut c_adt_cells = Vec::new();
    let mut vobu_sectors = Vec::new();
    let mut entries = Vec::new();
    let mut menu_existence = 0u8;
    let mut video_attr = default_video_attr;
    let mut audio_attr = None;
    let mut vob_id = 0u16;

    for (menu_index, m) in menus.iter().enumerate() {
        let mut pgc = m
            .layout
            .as_ref()
            .map_or_else(|| Pgc::dummy(zero_time), |l| l.pgc.clone());
        pgc.still_time = m.still_time;
        if m.layout.is_none() {
            pgc.prohibited_ops = m.uop_ctl;
            if !m.spu_events.is_empty() {
                // Menu logical stream zero uses the primary SPU in every display mode.
                pgc.subp_control[0] = 0x8000_0000;
            }
        }
        if let Some(clut) = m.clut {
            for (dst, &word) in pgc.palette.iter_mut().zip(&clut) {
                *dst = quark_spec::types::YCbCrColor {
                    y: ((word >> 16) & 0xFF) as u8,
                    cr: ((word >> 8) & 0xFF) as u8,
                    cb: (word & 0xFF) as u8,
                };
            }
        }
        pgc.commands = PgcCommandTable {
            pre_commands: compile_script(&m.pre_script, domain)?,
            post_commands: compile_script(&m.post_script, domain)?,
            cell_commands: std::mem::take(&mut pgc.commands.cell_commands),
        };

        if let Some(vid_bytes) = &m.video_es {
            vob_id += 1;
            let video_info = analyze_mpeg2_video(vid_bytes)?;
            video_attr = video_info.to_video_attributes();
            let parsed_audio = if let Some(aud) = &m.audio_es {
                let ainfo = analyze_audio_auto(aud)?;
                audio_attr = Some(ainfo.to_audio_attributes(language_code));
                Some((aud.as_slice(), ainfo))
            } else {
                None
            };
            let audio_tracks: Vec<MuxAudioTrack<'_>> = parsed_audio
                .iter()
                .map(|(data, info)| MuxAudioTrack {
                    data,
                    info: info.clone(),
                })
                .collect();

            let base_sector = (combined_vob.len() / SECTOR_SIZE) as u32;
            let starts =
                if let Some(layout) = m.layout.as_ref().filter(|l| !l.cell_start_gops.is_empty()) {
                    layout.validate_cells(video_info.gops.len())?;
                    layout.cell_start_gops.clone()
                } else {
                    vec![0]
                };
            let highlights = m
                .layout
                .as_ref()
                .map_or(&[][..], |l| l.highlights.as_slice());
            let mux_out = quark_mux::mux_vob_with_layout(
                &MuxJob {
                    video_data: vid_bytes,
                    video_info: video_info.clone(),
                    audio_tracks,
                    spu_events: m.spu_events.clone(),
                    vob_id,
                    cell_start_gops: starts,
                    hli: m.hli.clone(),
                    uop_ctl: m.uop_ctl,
                    initial_ptm: DEFAULT_INITIAL_PTM,
                },
                highlights,
                m.layout.as_ref().map_or(&[][..], |l| l.timing.as_slice()),
                &[],
            )
            .map_err(|e| IfoError::MuxAt(format!("{domain:?} menu PGC {}", menu_index + 1), e))?;

            let mut vob_bytes = mux_out.vob_bytes;
            if base_sector > 0 {
                patch_vob_lbn_offset(&mut vob_bytes, &mux_out.vobu_sectors, base_sector);
            }
            combined_vob.extend_from_slice(&vob_bytes);
            for &s in &mux_out.vobu_sectors {
                vobu_sectors.push(base_sector + s);
            }

            let dur = ticks_to_dvd_time(mux_out.duration_ticks, frame_rate);
            pgc.playback_time = dur;
            let original_cells = std::mem::take(&mut pgc.cell_playback);
            pgc.cell_position.clear();
            if original_cells.is_empty() {
                pgc.program_map = vec![1];
            }
            for (idx, cell) in mux_out.cell_entries.iter().enumerate() {
                let abs_start = base_sector + cell.start_sector;
                let abs_last = base_sector + cell.last_sector;
                c_adt_cells.push(CellAddrEntry {
                    vob_id,
                    cell_id: cell.cell_id,
                    start_sector: abs_start,
                    last_sector: abs_last,
                });
                let mut playback = original_cells
                    .get(idx)
                    .copied()
                    .unwrap_or_else(|| CellPlayback::simple(abs_start, abs_last, dur));
                playback.first_sector = abs_start;
                playback.first_ilvu_end_sector = 0;
                playback.last_sector = abs_last;
                let last = mux_out
                    .vobu_sectors
                    .partition_point(|&s| s <= cell.last_sector)
                    - 1;
                playback.last_vobu_start_sector = base_sector + mux_out.vobu_sectors[last];
                pgc.cell_playback.push(playback);
                pgc.cell_position.push(CellPosition {
                    vob_id,
                    cell_id: cell.cell_id,
                });
            }
        }

        let cat0 = if m.menu_id > 0 {
            menu_existence |= match (domain, m.menu_id) {
                (VmDomain::Vmgm, 2) | (VmDomain::Vtsm, 3) => 0x80,
                (VmDomain::Vtsm, 4) => 0x40,
                (VmDomain::Vtsm, 5) => 0x20,
                (VmDomain::Vtsm, 6) => 0x10,
                (VmDomain::Vtsm, 7) => 0x08,
                _ => 0,
            };
            0x80 | (m.menu_id & 0x0F)
        } else {
            0
        };

        entries.push(PgcEntry {
            category_byte0: cat0,
            block_mode: 0,
            parental_mask: 0,
            pgc,
        });
    }

    let ut = PgciUt {
        units: vec![MenuLanguageUnit {
            language_code,
            menu_existence,
            pgcit: Pgcit { entries },
        }],
    };
    let (vob_opt, cadt_opt, admap_opt) = if combined_vob.is_empty() {
        (None, None, None)
    } else {
        (
            Some(combined_vob),
            Some(CellAddrTable {
                nr_of_vobs: vob_id,
                cells: c_adt_cells,
            }),
            Some(VobuAddrMap {
                vobu_start_sectors: vobu_sectors,
            }),
        )
    };
    Ok((
        vob_opt,
        Some(ut),
        cadt_opt,
        admap_opt,
        video_attr,
        audio_attr,
    ))
}

fn append_vob_segments(files: &mut Vec<Vec<u8>>, mut title: Vec<u8>, limit: usize) {
    if let Some(last) = files.last_mut()
        && last.len() < limit
    {
        let take = (limit - last.len()).min(title.len());
        last.extend_from_slice(&title[..take]);
        if take == title.len() {
            return;
        }
        files.extend(title[take..].chunks(limit).map(<[u8]>::to_vec));
    } else if title.len() <= limit {
        files.push(title);
    } else {
        let tail = title.split_off(limit);
        files.push(title);
        if tail.len() <= limit {
            files.push(tail);
        } else {
            files.extend(tail.chunks(limit).map(<[u8]>::to_vec));
        }
    }
}

fn patch_vob_lbn_offset(vob_bytes: &mut [u8], vobu_sectors: &[u32], base_sector: u32) {
    for &rel_lbn in vobu_sectors {
        let start = (rel_lbn as usize) * SECTOR_SIZE;
        let abs_lbn = base_sector + rel_lbn;
        let be = abs_lbn.to_be_bytes();
        // PCI_GI.nv_pck_lbn is at sector offset 0x02D; DSI_GI.nv_pck_lbn is at sector offset 0x40B
        vob_bytes[start + 0x02D..start + 0x031].copy_from_slice(&be);
        vob_bytes[start + 0x40B..start + 0x40F].copy_from_slice(&be);
    }
}

fn ticks_to_dvd_time(ticks: u64, frame_rate: FrameRate) -> DvdTime {
    let total_secs = ticks / 90_000;
    let rem_ticks = ticks % 90_000;
    let hours = ((total_secs / 3600) % 100) as u8;
    let minutes = ((total_secs / 60) % 60) as u8;
    let seconds = (total_secs % 60) as u8;
    let frames = match frame_rate {
        FrameRate::Pal25 => (rem_ticks / 3600).min(24) as u8,
        FrameRate::Ntsc2997 | FrameRate::Unknown(_) => (rem_ticks / 3003).min(29) as u8,
    };
    DvdTime {
        hours,
        minutes,
        seconds,
        frames,
        frame_rate,
    }
}
