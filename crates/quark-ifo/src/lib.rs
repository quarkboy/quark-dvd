//! Multi-VTS DVD-Video IFO/BUP compiler, 1 GiB VOB splitter, and 32 KiB ECC layout engine.

pub mod celltimes;
pub mod fix_sectors;

use std::fmt;
use std::fs;
use std::io;
use std::path::Path;

use quark_es::audio::analyze_audio_auto;
use quark_es::mpeg2::analyze_mpeg2_video;
use quark_mux::{DEFAULT_INITIAL_PTM, MuxAudioTrack, MuxJob, MuxSpuEvent, mux_vob};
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

/// Errors returned while compiling a DVD-Video disc structure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IfoError {
    InvalidSpec(String),
    Es(quark_es::EsError),
    Mux(quark_mux::MuxError),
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

/// Specification for a single Title inside a VTS.
#[derive(Debug, Clone)]
pub struct TitleSpec {
    /// Elementary MPEG-1/2 video stream bytes.
    pub video_es: Vec<u8>,
    /// Elementary audio tracks (`(language_code, bytes)`).
    pub audio_tracks: Vec<([u8; 2], Vec<u8>)>,
    /// Pre-encoded SPU events.
    pub spu_events: Vec<MuxSpuEvent>,
    /// 0-based GOP indices where chapters/cells begin (defaults to `[0]`).
    pub chapter_gops: Vec<usize>,
    /// Optional 16-entry YCbCr PGC Color Look-Up Table (`0x00YYCbCr`) for subtitle streams.
    pub clut: Option<[u32; 16]>,
    pub pre_script: String,
    pub post_script: String,
    pub uop_ctl: PuoMask,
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
        let video_ts = root.join("VIDEO_TS");
        let audio_ts = root.join("AUDIO_TS");
        fs::create_dir_all(&video_ts)?;
        fs::create_dir_all(&audio_ts)?;
        for file in &self.files {
            fs::write(video_ts.join(&file.name), &file.data)?;
        }
        Ok(())
    }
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

/// Compiles a complete multi-VTS `DiscSpec` into sector-accurate `.IFO`, `.BUP`, and `.VOB` files.
pub fn compile_disc(spec: &DiscSpec) -> IfoResult<CompiledDisc> {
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
        let mut combined_title_vob: Vec<u8> = Vec::new();
        let mut vts_c_adt_cells: Vec<CellAddrEntry> = Vec::new();
        let mut vts_vobu_sectors: Vec<u32> = Vec::new();
        let mut pgcit_entries: Vec<PgcEntry> = Vec::new();
        let mut ptt_titles: Vec<Vec<PttEntry>> = Vec::new();
        let mut tmaps: Vec<TimeMap> = Vec::new();
        let mut title_chapter_counts: Vec<u16> = Vec::new();

        let mut vts_video_attr = default_video_attr;
        let mut vts_audio_attrs: Vec<AudioAttributes> = Vec::new();
        let mut has_subp = false;

        for (t_idx, title) in vts_spec.titles.iter().enumerate() {
            let vob_id = (t_idx + 1) as u16;
            let video_info = analyze_mpeg2_video(&title.video_es)?;
            if t_idx == 0 {
                vts_video_attr = video_info.to_video_attributes();
            }

            let mut parsed_audio = Vec::with_capacity(title.audio_tracks.len());
            for (lang, bytes) in &title.audio_tracks {
                let info = analyze_audio_auto(bytes)?;
                if t_idx == 0 {
                    vts_audio_attrs.push(info.to_audio_attributes(*lang));
                }
                parsed_audio.push((bytes.as_slice(), info));
            }
            if !title.spu_events.is_empty() {
                has_subp = true;
            }

            let audio_tracks: Vec<MuxAudioTrack<'_>> = parsed_audio
                .iter()
                .map(|(data, info)| MuxAudioTrack {
                    data,
                    info: info.clone(),
                })
                .collect();

            let base_sector = (combined_title_vob.len() / SECTOR_SIZE) as u32;
            let mux_out = mux_vob(&MuxJob {
                video_data: &title.video_es,
                video_info: video_info.clone(),
                audio_tracks,
                spu_events: title.spu_events.clone(),
                vob_id,
                cell_start_gops: title.chapter_gops.clone(),
                hli: None,
                uop_ctl: title.uop_ctl,
                initial_ptm: DEFAULT_INITIAL_PTM,
            })?;

            // Patch absolute VTS-relative LBNs if base_sector > 0
            let mut vob_bytes = mux_out.vob_bytes;
            if base_sector > 0 {
                patch_vob_lbn_offset(&mut vob_bytes, &mux_out.vobu_sectors, base_sector);
            }
            combined_title_vob.extend_from_slice(&vob_bytes);

            for &sec in &mux_out.vobu_sectors {
                vts_vobu_sectors.push(base_sector + sec);
            }

            let total_dur = ticks_to_dvd_time(video_info.total_duration_ticks, frame_rate);
            let mut pgc = Pgc::dummy(total_dur);
            pgc.prohibited_ops = title.uop_ctl;
            for (i, slot) in pgc
                .audio_control
                .iter_mut()
                .enumerate()
                .take(title.audio_tracks.len().min(8))
            {
                *slot = 0x8000 | ((i as u16) << 8);
            }
            if !title.spu_events.is_empty() {
                pgc.subp_control[0] = 0x8000_0000;
            }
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
                cell_commands: Vec::new(),
            };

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
                pgc.program_map.push(cell_num);
                pgc.cell_playback
                    .push(CellPlayback::simple(abs_start, abs_last, total_dur));
                pgc.cell_position.push(CellPosition {
                    vob_id: cell.vob_id,
                    cell_id: cell.cell_id,
                });
                ptts.push(PttEntry {
                    pgcn: (t_idx + 1) as u16,
                    pgn: u16::from(cell_num),
                });
            }

            title_chapter_counts.push(ptts.len() as u16);
            ptt_titles.push(ptts);
            pgcit_entries.push(PgcEntry {
                category_byte0: 0x80 | ((t_idx + 1) as u8 & 0x7F),
                block_mode: 0,
                parental_mask: 0,
                pgc,
            });
            tmaps.push(TimeMap {
                time_unit: 1,
                entries: mux_out
                    .vobu_sectors
                    .iter()
                    .map(|&s| base_sector + s)
                    .collect(),
            });
        }

        // Split combined_title_vob at MAX_VOB_FILE_SIZE (1 GiB - 2048 bytes)
        let title_vob_chunks = split_vob_1gib(&combined_title_vob);
        if title_vob_chunks.len() > 9 {
            return Err(IfoError::InvalidSpec(format!(
                "VTS {vts_nr} exceeds 9 VOB segments (9 GiB max per VTS)"
            )));
        }

        let vts_subp_attrs = if has_subp {
            vec![SubpictureAttributes::rle(vts_spec.language_code)]
        } else {
            Vec::new()
        };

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
        let title_sectors = (combined_title_vob.len() / SECTOR_SIZE) as u32;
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
    for vts in &compiled_vts_list {
        for (tt_idx, &nr_of_ptts) in vts.title_chapter_counts.iter().enumerate() {
            titles.push(TitleInfo {
                playback_type: 0x3C,
                nr_of_angles: 1,
                nr_of_ptts,
                parental_id: 0,
                vts_nr: vts.vts_nr,
                vts_title_nr: (tt_idx + 1) as u8,
                vts_start_sector: 0, // patched below
            });
        }
    }

    let mut vmg_ifo = VmgIfo {
        vmg_last_sector: 0,
        vmgi_last_sector: 0,
        spec_version: DVD_SPEC_VERSION_1_1,
        vmg_category: 0,
        nbr_of_volumes: 1,
        volume_number: 1,
        disc_side: 1,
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
    let vmg_bytes = vmg_ifo.serialize()?;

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

    for m in menus {
        let mut pgc = Pgc::dummy(zero_time);
        pgc.still_time = m.still_time;
        pgc.prohibited_ops = m.uop_ctl;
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
            cell_commands: Vec::new(),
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
            let mux_out = mux_vob(&MuxJob {
                video_data: vid_bytes,
                video_info: video_info.clone(),
                audio_tracks,
                spu_events: m.spu_events.clone(),
                vob_id,
                cell_start_gops: vec![0],
                hli: m.hli.clone(),
                uop_ctl: m.uop_ctl,
                initial_ptm: DEFAULT_INITIAL_PTM,
            })?;

            let mut vob_bytes = mux_out.vob_bytes;
            if base_sector > 0 {
                patch_vob_lbn_offset(&mut vob_bytes, &mux_out.vobu_sectors, base_sector);
            }
            combined_vob.extend_from_slice(&vob_bytes);
            for &s in &mux_out.vobu_sectors {
                vobu_sectors.push(base_sector + s);
            }

            let dur = ticks_to_dvd_time(video_info.total_duration_ticks, frame_rate);
            pgc.playback_time = dur;
            if let Some(cell) = mux_out.cell_entries.first() {
                let abs_start = base_sector + cell.start_sector;
                let abs_last = base_sector + cell.last_sector;
                c_adt_cells.push(CellAddrEntry {
                    vob_id,
                    cell_id: 1,
                    start_sector: abs_start,
                    last_sector: abs_last,
                });
                pgc.program_map.push(1);
                pgc.cell_playback
                    .push(CellPlayback::simple(abs_start, abs_last, dur));
                pgc.cell_position.push(CellPosition { vob_id, cell_id: 1 });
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

fn split_vob_1gib(bytes: &[u8]) -> Vec<Vec<u8>> {
    let max_len = MAX_VOB_FILE_SIZE as usize;
    if bytes.len() <= max_len {
        return vec![bytes.to_vec()];
    }
    bytes.chunks(max_len).map(<[u8]>::to_vec).collect()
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
