//! Zero-dependency JSON IPC bridge for `quark-studio` (Tauri v2 desktop frontend).
//!
//! Exposes high-level studio operations (`verify_disc_json`, `inspect_disc_json`,
//! `compile_script_json`, `probe_asset_json`, and stateful `StudioVmSession`) so the
//! Tauri v2 `src-tauri` shell stays a thin wrapper around tested Rust core logic.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::Path;

pub use quark_mpeg2::filters::FilterConfig as StudioFilterConfig;
pub use quark_project::DEFAULT_PGC_CLUT;

use quark_es::audio::{analyze_audio_auto, build_synthetic_ac3_stream};
use quark_es::mpeg2::{analyze_mpeg2_video, build_synthetic_mpeg2_stream};
use quark_es::spu::parse_sup_stream;
use quark_fs::build_dvd_iso;
use quark_fs::reader::IsoReader;
use quark_ifo::{DiscSpec, MenuSpec, TitleSpec, VtsSpec, compile_disc};
use quark_mux::MuxSpuEvent;
use quark_spec::ifo::{VmgIfo, VtsIfo};
use quark_spec::types::{PuoMask, VideoStandard};
use quark_spec::vm::VmCommand;
use quark_spec::vob::{ButtonInfo, Hli, HliGi};
use quark_verify::{Severity, verify_video_ts};
use quark_vm::VmDomain;
use quark_vm::script::compile_script;
use quark_vm::sim::{DiscImage, PlayerStatus, RemoteDir, VmSimulator};

/// Runs `quark-verify` on a `VIDEO_TS` directory and returns a JSON diagnostic payload.
pub fn verify_disc_json(path: &Path) -> String {
    let report = verify_video_ts(path);
    let mut out = String::new();
    let _ = write!(
        out,
        "{{\"ok\":{},\"errors\":{},\"warnings\":{},\"diagnostics\":[",
        report.is_ok(),
        report.error_count(),
        report.warning_count()
    );
    for (i, d) in report.diagnostics.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let sev = match d.severity {
            Severity::Info => "info",
            Severity::Warning => "warning",
            Severity::Error => "error",
        };
        let _ = write!(
            out,
            "{{\"severity\":\"{sev}\",\"code\":\"{}\",\"location\":\"{}\",\"message\":\"{}\"}}",
            json_escape(d.code),
            json_escape(&d.location),
            json_escape(&d.message)
        );
    }
    out.push_str("],\"pstdAnalysis\":{");
    let pa = &report.pstd_analysis;
    let _ = write!(
        out,
        "\"totalPacks\":{},\"peakMuxMbps\":{:.3},\"peakVideoMbps\":{:.3},\"peakVideoBufBytes\":{},\"peakAudioBufBytes\":{},\"peakSpuBufBytes\":{},\"underflowCount\":{},\"overflowCount\":{},\"samples\":[",
        pa.total_packs,
        pa.peak_mux_mbps,
        pa.peak_video_mbps,
        pa.peak_video_buf_bytes,
        pa.peak_audio_buf_bytes,
        pa.peak_spu_buf_bytes,
        pa.underflow_count,
        pa.overflow_count
    );
    for (i, s) in pa.samples.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let _ = write!(
            out,
            "{{\"timeSec\":{:.3},\"muxMbps\":{:.3},\"videoMbps\":{:.3},\"videoBufPct\":{:.2},\"audioBufPct\":{:.2},\"spuBufPct\":{:.2}}}",
            s.time_sec, s.mux_mbps, s.video_mbps, s.video_buf_pct, s.audio_buf_pct, s.spu_buf_pct
        );
    }
    out.push_str("]}}");
    out
}

/// Inspects a `VIDEO_TS` directory or `.iso`/`.img` disc image and returns structured JSON.
pub fn inspect_disc_json(path: &Path) -> Result<String, String> {
    if path.is_file()
        && path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("iso") || e.eq_ignore_ascii_case("img"))
    {
        let mut iso = IsoReader::open(path).map_err(|e| e.to_string())?;
        let vmg_bytes = iso.read_file("VIDEO_TS.IFO").map_err(|e| e.to_string())?;
        let vmg = VmgIfo::parse(&vmg_bytes).map_err(|e| e.to_string())?;
        let mut vts_list = Vec::with_capacity(usize::from(vmg.nr_of_title_sets));
        for vts_nr in 1..=vmg.nr_of_title_sets {
            let name = format!("VTS_{vts_nr:02}_0.IFO");
            let parsed = iso
                .read_file(&name)
                .ok()
                .and_then(|b| VtsIfo::parse(&b).ok());
            vts_list.push(parsed);
        }
        return Ok(format_disc_inspect_json(&vmg, &vts_list));
    }

    let dir = if path.join("VIDEO_TS.IFO").exists() {
        path.to_path_buf()
    } else {
        path.join("VIDEO_TS")
    };
    let vmg_bytes = fs::read(dir.join("VIDEO_TS.IFO")).map_err(|e| e.to_string())?;
    let vmg = VmgIfo::parse(&vmg_bytes).map_err(|e| e.to_string())?;
    let mut vts_list = Vec::with_capacity(usize::from(vmg.nr_of_title_sets));
    for vts_nr in 1..=vmg.nr_of_title_sets {
        let p = dir.join(format!("VTS_{vts_nr:02}_0.IFO"));
        let parsed = fs::read(&p).ok().and_then(|b| VtsIfo::parse(&b).ok());
        vts_list.push(parsed);
    }
    Ok(format_disc_inspect_json(&vmg, &vts_list))
}

fn format_disc_inspect_json(vmg: &VmgIfo, vts_list: &[Option<VtsIfo>]) -> String {
    let provider = String::from_utf8_lossy(&vmg.provider_id).trim().to_string();
    let mut out = String::new();
    let _ = write!(
        out,
        "{{\"specVersion\":\"0x{:04X}\",\"provider\":\"{}\",\"vtsCount\":{},\"titles\":[",
        vmg.spec_version,
        json_escape(&provider),
        vmg.nr_of_title_sets
    );
    for (i, t) in vmg.titles.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let _ = write!(
            out,
            "{{\"index\":{},\"vts\":{},\"vtsTitle\":{},\"chapters\":{},\"angles\":{},\"startSector\":{}}}",
            i + 1,
            t.vts_nr,
            t.vts_title_nr,
            t.nr_of_ptts,
            t.nr_of_angles,
            t.vts_start_sector
        );
    }
    out.push_str("],\"vts\":[");
    for (idx, vts_opt) in vts_list.iter().enumerate() {
        let vts_nr = idx + 1;
        if idx > 0 {
            out.push(',');
        }
        if let Some(vts) = vts_opt {
            let _ = write!(
                out,
                "{{\"vts\":{},\"standard\":\"{:?}\",\"aspect\":\"{:?}\",\"audioStreams\":{},\"subpStreams\":{},\"pgcCount\":{},\"vobuCount\":{}}}",
                vts_nr,
                vts.vts_video_attr.standard,
                vts.vts_video_attr.aspect_ratio,
                vts.vts_audio_attrs.len(),
                vts.vts_subp_attrs.len(),
                vts.pgcit.entries.len(),
                vts.vts_vobu_admap.vobu_start_sectors.len()
            );
        } else {
            let _ = write!(out, "{{\"vts\":{vts_nr},\"error\":\"unreadable\"}}");
        }
    }
    out.push_str("]}");
    out
}

/// Probes an elementary stream (`.m2v`/`.m1v`/`.ac3`/`.mp2`/`.wav`/`.sup`) or image
/// (`.png`/`.jpg`/`.webp`/`.bmp`/`.svg`) and returns JSON metadata & DVD compliance data.
pub fn probe_asset_json(path: &Path) -> Result<String, String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map_or_default(str::to_ascii_lowercase);
    let bytes = fs::read(path).map_err(|e| e.to_string())?;

    if matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "bmp" | "svg"
    ) {
        let (w, h) = parse_image_dimensions(&ext, &bytes);
        let dvd_match = matches!((w, h), (720 | 704 | 352, 480 | 576));
        return Ok(format!(
            "{{\"kind\":\"image\",\"codec\":\"{}\",\"width\":{w},\"height\":{h},\"bytes\":{},\"dvdResolutionMatch\":{dvd_match},\"compliant\":true}}",
            ext.to_ascii_uppercase(),
            bytes.len()
        ));
    }

    if ext == "sup"
        && let Ok(events) = parse_sup_stream(&bytes)
    {
        return Ok(format!(
            "{{\"kind\":\"subp\",\"codec\":\"SPU-RLE (.sup)\",\"events\":{},\"bytes\":{},\"compliant\":{}}}",
            events.len(),
            bytes.len(),
            !events.is_empty()
        ));
    }

    if let Ok(vid) = analyze_mpeg2_video(&bytes) {
        return Ok(format!(
            "{{\"kind\":\"video\",\"codec\":\"{}\",\"standard\":\"{:?}\",\"width\":{},\"height\":{},\"bitrateKbps\":{},\"gops\":{},\"frames\":{},\"line21CcField1\":{},\"line21CcField2\":{},\"compliant\":{}}}",
            if vid.is_mpeg2 { "MPEG-2" } else { "MPEG-1" },
            vid.standard,
            vid.width,
            vid.height,
            vid.bitrate_bps / 1000,
            vid.gops.len(),
            vid.total_frames,
            vid.line21_cc_field1,
            vid.line21_cc_field2,
            vid.is_dvd_compliant()
        ));
    }
    if let Ok(aud) = analyze_audio_auto(&bytes) {
        return Ok(format!(
            "{{\"kind\":\"audio\",\"codec\":\"{:?}\",\"sampleRateHz\":{},\"channels\":{},\"bitrateKbps\":{},\"frames\":{},\"compliant\":{}}}",
            aud.coding_mode,
            aud.sample_rate_hz,
            aud.channels,
            aud.bitrate_kbps,
            aud.frames.len(),
            aud.is_dvd_compliant()
        ));
    }
    if let Ok(events) = parse_sup_stream(&bytes)
        && !events.is_empty()
    {
        return Ok(format!(
            "{{\"kind\":\"subp\",\"codec\":\"SPU-RLE (.sup)\",\"events\":{},\"bytes\":{},\"compliant\":true}}",
            events.len(),
            bytes.len()
        ));
    }
    Err("unrecognized asset format".to_string())
}

fn parse_image_dimensions(ext: &str, bytes: &[u8]) -> (u32, u32) {
    // PNG IHDR: bytes 16..20 width, 20..24 height (big-endian)
    if ext == "png" && bytes.len() >= 24 && bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        return (w, h);
    }
    // BMP DIB header: bytes 18..22 width, 22..26 height (little-endian)
    if ext == "bmp" && bytes.len() >= 26 && bytes.starts_with(b"BM") {
        let w = u32::from_le_bytes([bytes[18], bytes[19], bytes[20], bytes[21]]);
        let h = i32::from_le_bytes([bytes[22], bytes[23], bytes[24], bytes[25]]).unsigned_abs();
        return (w, h);
    }
    // JPEG SOF0/SOF2 marker scan
    if (ext == "jpg" || ext == "jpeg") && bytes.len() >= 4 && bytes[0] == 0xFF && bytes[1] == 0xD8 {
        let mut i = 2usize;
        while i + 9 < bytes.len() {
            if bytes[i] != 0xFF {
                break;
            }
            let marker = bytes[i + 1];
            let seg_len = usize::from(u16::from_be_bytes([bytes[i + 2], bytes[i + 3]]));
            if matches!(marker, 0xC0..=0xC3) && i + 8 < bytes.len() {
                let h = u32::from(u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]));
                let w = u32::from(u16::from_be_bytes([bytes[i + 7], bytes[i + 8]]));
                return (w, h);
            }
            if seg_len < 2 {
                break;
            }
            i += 2 + seg_len;
        }
    }
    (0, 0)
}

/// Reads a local image file and returns a `data:<mime>;base64,...` URI for WebView preview.
pub fn read_file_data_url(path: &Path) -> Result<String, String> {
    const MAX_PREVIEW_BYTES: usize = 20 * 1024 * 1024;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map_or_default(str::to_ascii_lowercase);
    let mime = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        _ => return Err(format!("unsupported preview image extension `.{ext}`")),
    };
    let bytes = fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    if bytes.len() > MAX_PREVIEW_BYTES {
        return Err("image exceeds 20 MiB preview limit".to_string());
    }
    Ok(format!("data:{mime};base64,{}", encode_base64(&bytes)))
}

fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = if chunk.len() > 1 {
            u32::from(chunk[1])
        } else {
            0
        };
        let b2 = if chunk.len() > 2 {
            u32::from(chunk[2])
        } else {
            0
        };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// Scans a folder for prepared DVD authoring assets (video, audio, subtitles, images).
pub fn scan_asset_folder_json(path: &Path) -> Result<String, String> {
    let dir = if path.is_file() {
        path.parent()
            .map_or_else(|| path.to_path_buf(), Path::to_path_buf)
    } else {
        path.to_path_buf()
    };
    let read_dir = fs::read_dir(&dir).map_err(|e| format!("read_dir {}: {e}", dir.display()))?;
    let mut items: Vec<(String, String, &'static str, u64)> = Vec::new();
    for entry in read_dir.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let ext = p
            .extension()
            .and_then(|e| e.to_str())
            .map_or_default(str::to_ascii_lowercase);
        let category = match ext.as_str() {
            "m2v" | "m1v" | "mpv" => "video",
            "ac3" | "mp2" | "mpa" | "wav" | "lpcm" => "audio",
            "sup" => "subp",
            "png" | "jpg" | "jpeg" | "webp" | "bmp" | "svg" => "image",
            _ => continue,
        };
        let name = entry.file_name().to_string_lossy().to_string();
        let size = entry.metadata().map_or(0, |m| m.len());
        items.push((name, p.to_string_lossy().to_string(), category, size));
    }
    items.sort_by(|a, b| {
        a.2.cmp(b.2)
            .then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase()))
    });

    let mut out = String::from("{\"assets\":[");
    for (i, (name, full_path, category, size)) in items.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let _ = write!(
            out,
            "{{\"name\":\"{}\",\"path\":\"{}\",\"category\":\"{category}\",\"size\":{size}}}",
            json_escape(name),
            json_escape(full_path)
        );
    }
    out.push_str("]}");
    Ok(out)
}

/// Compiles DVD-Script source for `domain` (`"fp"`, `"vmgm"`, `"vtsm"`, `"vtst"`) into JSON bytecode.
pub fn compile_script_json(source: &str, domain: &str) -> Result<String, String> {
    let dom = match domain.to_ascii_lowercase().as_str() {
        "fp" | "firstplay" => VmDomain::FirstPlay,
        "vmgm" => VmDomain::Vmgm,
        "vtsm" => VmDomain::Vtsm,
        "vtst" | "title" => VmDomain::VtsTitle,
        other => return Err(format!("unknown VM domain `{other}`")),
    };
    let cmds = compile_script(source, dom).map_err(|e| e.to_string())?;
    let mut out = String::from("{\"commands\":[");
    for (i, cmd) in cmds.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let hex = format!(
            "{:02X} {:02X} {:02X} {:02X} {:02X} {:02X} {:02X} {:02X}",
            cmd.0[0], cmd.0[1], cmd.0[2], cmd.0[3], cmd.0[4], cmd.0[5], cmd.0[6], cmd.0[7]
        );
        let disasm =
            quark_vm::isa::decode(*cmd).map_or_else(|_| cmd.disassemble(), |inst| inst.to_string());
        let _ = write!(
            out,
            "{{\"line\":{},\"hex\":\"{hex}\",\"disasm\":\"{}\"}}",
            i + 1,
            json_escape(&disasm)
        );
    }
    out.push_str("]}");
    Ok(out)
}

/// Stateful interactive VM debugger session held by the Tauri backend.
#[derive(Debug)]
pub struct StudioVmSession {
    sim: VmSimulator,
}

impl StudioVmSession {
    pub fn load_and_boot(path: &Path) -> Result<Self, String> {
        let disc = if path.is_file()
            && path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("iso") || e.eq_ignore_ascii_case("img"))
        {
            let mut iso = IsoReader::open(path).map_err(|e| e.to_string())?;
            let vmg_bytes = iso.read_file("VIDEO_TS.IFO").map_err(|e| e.to_string())?;
            let vmg = VmgIfo::parse(&vmg_bytes).map_err(|e| e.to_string())?;
            let vmgm_hli = vmg.vmgm_c_adt.as_ref().and_then(|c| {
                let mvob = vec!["VIDEO_TS.VOB".to_string()];
                c.cells.iter().find_map(|cell| {
                    let sec = iso.read_vob_sector(&mvob, cell.start_sector).ok()?;
                    let nav = quark_spec::vob::NavPack::parse(&sec).ok()?;
                    (nav.pci.hli.gi.hli_ss == 1 && !nav.pci.hli.buttons.is_empty())
                        .then_some(nav.pci.hli)
                })
            });
            let mut vts_list = Vec::with_capacity(usize::from(vmg.nr_of_title_sets));
            let mut vtsm_hlis = Vec::with_capacity(usize::from(vmg.nr_of_title_sets));
            for vts_nr in 1..=vmg.nr_of_title_sets {
                let bytes = iso
                    .read_file(&format!("VTS_{vts_nr:02}_0.IFO"))
                    .map_err(|e| e.to_string())?;
                let vts = VtsIfo::parse(&bytes).map_err(|e| e.to_string())?;
                let hli = vts.vtsm_c_adt.as_ref().and_then(|c| {
                    let mvob = vec![format!("VTS_{vts_nr:02}_0.VOB")];
                    c.cells.iter().find_map(|cell| {
                        let sec = iso.read_vob_sector(&mvob, cell.start_sector).ok()?;
                        let nav = quark_spec::vob::NavPack::parse(&sec).ok()?;
                        (nav.pci.hli.gi.hli_ss == 1 && !nav.pci.hli.buttons.is_empty())
                            .then_some(nav.pci.hli)
                    })
                });
                vts_list.push(vts);
                vtsm_hlis.push(hli);
            }
            DiscImage {
                vmg,
                vts_list,
                vmgm_hli,
                vtsm_hlis,
            }
        } else {
            DiscImage::load(path).map_err(|e| e.to_string())?
        };
        let mut sim = VmSimulator::new(disc);
        sim.boot().map_err(|e| e.to_string())?;
        Ok(Self { sim })
    }

    pub fn press_dir(&mut self, dir: &str) -> Result<String, String> {
        let d = match dir.to_ascii_lowercase().as_str() {
            "up" => RemoteDir::Up,
            "down" => RemoteDir::Down,
            "left" => RemoteDir::Left,
            "right" => RemoteDir::Right,
            other => return Err(format!("unknown direction `{other}`")),
        };
        self.sim.press_direction(d).map_err(|e| e.to_string())?;
        Ok(self.snapshot_json())
    }

    pub fn activate(&mut self) -> Result<String, String> {
        self.sim.activate_button().map_err(|e| e.to_string())?;
        Ok(self.snapshot_json())
    }

    pub fn finish_title(&mut self) -> Result<String, String> {
        self.sim
            .finish_title_playback()
            .map_err(|e| e.to_string())?;
        Ok(self.snapshot_json())
    }

    pub fn snapshot_json(&self) -> String {
        let status_json = match self.sim.status {
            PlayerStatus::Stopped => "{\"kind\":\"stopped\"}".to_string(),
            PlayerStatus::MenuWaiting {
                vts_nr,
                pgcn,
                button,
            } => format!(
                "{{\"kind\":\"menu\",\"vts\":{vts_nr},\"pgcn\":{pgcn},\"button\":{button}}}"
            ),
            PlayerStatus::PlayingTitle {
                vts_nr,
                title_nr,
                pgcn,
                cell,
            } => format!(
                "{{\"kind\":\"title\",\"vts\":{vts_nr},\"title\":{title_nr},\"pgcn\":{pgcn},\"cell\":{cell}}}"
            ),
        };

        let mut out = String::new();
        let _ = write!(
            out,
            "{{\"domain\":\"{:?}\",\"status\":{status_json},\"highlightedButton\":{},\"gprm\":[",
            self.sim.domain,
            self.sim.highlighted_button()
        );
        for (i, v) in self.sim.gprm.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let _ = write!(out, "{v}");
        }
        out.push_str("],\"sprm\":[");
        for (i, v) in self.sim.sprm.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let _ = write!(out, "{v}");
        }
        out.push_str("],\"trace\":[");
        for (i, line) in self.sim.trace.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let _ = write!(out, "\"{}\"", json_escape(line));
        }
        out.push_str("]}");
        out
    }
}

/// Saves a UTF-8 project file (e.g. `.quark.json`) to disk, creating parent folders as needed.
pub fn save_text_file(path: &Path, content: &str) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| format!("create dir: {e}"))?;
    }
    fs::write(path, content).map_err(|e| format!("write {}: {e}", path.display()))
}

/// Loads a UTF-8 project file (e.g. `.quark.json`) from disk.
pub fn load_text_file(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|e| format!("read {}: {e}", path.display()))
}

/// Lists files and subdirectories at `path` for the built-in Studio file/folder picker.
pub fn list_dir_entries_json(path: &Path) -> Result<String, String> {
    let target = if path.as_os_str().is_empty() {
        std::env::current_dir().map_err(|e| e.to_string())?
    } else if path.is_file() {
        path.parent()
            .map_or_else(|| path.to_path_buf(), Path::to_path_buf)
    } else {
        path.to_path_buf()
    };
    let canonical = fs::canonicalize(&target).unwrap_or(target);
    let read_dir =
        fs::read_dir(&canonical).map_err(|e| format!("read_dir {}: {e}", canonical.display()))?;

    let mut entries: Vec<(bool, String, String, u64)> = Vec::new();
    for item in read_dir.flatten() {
        let p = item.path();
        let name = item.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let meta = item.metadata().ok();
        let is_dir = meta.as_ref().is_some_and(fs::Metadata::is_dir);
        let size = meta.as_ref().map_or(0, fs::Metadata::len);
        entries.push((is_dir, name, p.to_string_lossy().to_string(), size));
    }
    entries.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase()))
    });

    let parent = canonical
        .parent()
        .map_or_default(|p| p.to_string_lossy().to_string());
    let mut out = String::new();
    let _ = write!(
        out,
        "{{\"path\":\"{}\",\"parent\":\"{}\",\"entries\":[",
        json_escape(&canonical.to_string_lossy()),
        json_escape(&parent)
    );
    for (i, (is_dir, name, full_path, size)) in entries.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let _ = write!(
            out,
            "{{\"name\":\"{}\",\"path\":\"{}\",\"isDir\":{is_dir},\"size\":{size}}}",
            json_escape(name),
            json_escape(full_path)
        );
    }
    out.push_str("]}");
    Ok(out)
}

/// Menu button definition sent from Quark DVD Studio's Menu Designer.
#[derive(Debug, Clone)]
pub struct AuthoringButton {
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
}

/// One-click authoring build request from Quark DVD Studio.
#[derive(Debug, Clone)]
pub struct AuthoringBuildSpec {
    pub volume_id: String,
    pub standard: String,
    pub output_dir: String,
    pub iso_path: Option<String>,
    pub video_path: Option<String>,
    pub audio_path: Option<String>,
    pub subp_path: Option<String>,
    pub menu_video_path: Option<String>,
    pub buttons: Vec<AuthoringButton>,
}

fn compile_button_command(raw: &str) -> Result<VmCommand, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(VmCommand::NOP);
    }
    // Accept both DVD-Script syntax (`jump_vts_tt(1);`) and classic assembly shorthand (`JumpVTS_TT 1`).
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
            [op] if op.eq_ignore_ascii_case("RSM") => "rsm();".to_string(),
            [op] if op.eq_ignore_ascii_case("Exit") => "exit();".to_string(),
            [op] if op.eq_ignore_ascii_case("NOP") => "nop();".to_string(),
            _ => format!("{trimmed};"),
        }
    };
    let cmds = compile_script(&normalized, VmDomain::Vtsm)
        .map_err(|e| format!("button command `{trimmed}`: {e}"))?;
    Ok(cmds.into_iter().next().unwrap_or(VmCommand::NOP))
}

/// Compiles a Studio authoring project into `VIDEO_TS/`, runs `quark-verify`, and optionally masters an `.iso`.
pub fn build_authoring_disc_json(spec: &AuthoringBuildSpec) -> Result<String, String> {
    let standard = if spec.standard.eq_ignore_ascii_case("pal") {
        VideoStandard::Pal
    } else {
        VideoStandard::Ntsc
    };
    let volume_id = if spec.volume_id.trim().is_empty() {
        "QUARK_DVD".to_string()
    } else {
        spec.volume_id.trim().to_ascii_uppercase()
    };

    let menu_video = match spec.menu_video_path.as_deref().map(str::trim) {
        Some(p) if !p.is_empty() => {
            fs::read(p).map_err(|e| format!("read menu video `{p}`: {e}"))?
        }
        _ => build_synthetic_mpeg2_stream(standard, 1, 6),
    };
    let title_video = match spec.video_path.as_deref().map(str::trim) {
        Some(p) if !p.is_empty() => {
            fs::read(p).map_err(|e| format!("read title video `{p}`: {e}"))?
        }
        _ => build_synthetic_mpeg2_stream(standard, 6, 12),
    };
    let title_audio = match spec.audio_path.as_deref().map(str::trim) {
        Some(p) if !p.is_empty() => fs::read(p).map_err(|e| format!("read audio `{p}`: {e}"))?,
        _ => build_synthetic_ac3_stream(80),
    };
    let spu_events: Vec<MuxSpuEvent> = match spec.subp_path.as_deref().map(str::trim) {
        Some(p) if !p.is_empty() => {
            let bytes = fs::read(p).map_err(|e| format!("read subp `{p}`: {e}"))?;
            let parsed = parse_sup_stream(&bytes).map_err(|e| format!("parse .sup `{p}`: {e}"))?;
            parsed
                .into_iter()
                .map(|ev| MuxSpuEvent {
                    stream_idx: 0,
                    pts_offset_ticks: ev.pts_90khz,
                    packet: ev.packet,
                })
                .collect()
        }
        _ => Vec::new(),
    };

    let mut buttons = Vec::with_capacity(spec.buttons.len().max(1));
    if spec.buttons.is_empty() {
        buttons.push(ButtonInfo {
            color_scheme: 1,
            x_start: 120,
            x_end: 360,
            auto_action: false,
            y_start: 160,
            y_end: 214,
            up: 1,
            down: 1,
            left: 1,
            right: 1,
            command: VmCommand::jump_vts_tt(1),
        });
    } else {
        for b in &spec.buttons {
            let cmd = compile_button_command(&b.command)?;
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
    }

    let btn_count = buttons.len().min(36) as u8;
    let menu_hli = Hli {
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
            (0x1230_FF00, 0x2310_FF00),
            (0x2130_FF00, 0x3120_FF00),
            (0x3210_FF00, 0x1320_FF00),
        ],
        buttons,
    };

    let disc_spec = DiscSpec {
        volume_id: volume_id.clone(),
        provider_id: "QUARK-DVD STUDIO".to_string(),
        standard,
        first_play_script: "jump_ss_vtsm(1, 1, 3);".to_string(),
        vmgm_language: *b"en",
        vmgm_menus: vec![MenuSpec {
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
        }],
        title_sets: vec![VtsSpec {
            language_code: *b"en",
            menus: vec![MenuSpec {
                menu_id: 3,
                still_time: 255,
                pre_script: "set_hl_btn(1);".to_string(),
                post_script: "link_pgcn(1);".to_string(),
                video_es: Some(menu_video),
                audio_es: None,
                hli: Some(menu_hli),
                spu_events: Vec::new(),
                clut: None,
                uop_ctl: PuoMask(0),
            }],
            titles: vec![TitleSpec {
                video_es: title_video,
                audio_tracks: vec![(*b"en", title_audio)],
                spu_events,
                chapter_gops: vec![0],
                clut: None,
                pre_script: String::new(),
                post_script: "call_ss_vtsm(3, 1);".to_string(),
                uop_ctl: PuoMask(0),
            }],
        }],
    };

    let compiled = compile_disc(&disc_spec).map_err(|e| format!("compile disc: {e}"))?;
    let out_root = Path::new(spec.output_dir.trim());
    compiled
        .write_video_ts(out_root)
        .map_err(|e| format!("write VIDEO_TS to {}: {e}", out_root.display()))?;
    let video_ts_dir = out_root.join("VIDEO_TS");
    let report = verify_video_ts(&video_ts_dir);

    let iso_written = match spec.iso_path.as_deref().map(str::trim) {
        Some(p) if !p.is_empty() => {
            let iso_path = Path::new(p);
            if let Some(parent) = iso_path.parent()
                && !parent.as_os_str().is_empty()
            {
                fs::create_dir_all(parent).map_err(|e| format!("create iso dir: {e}"))?;
            }
            let iso = build_dvd_iso(&compiled, 0);
            iso.write_to_file(iso_path)
                .map_err(|e| format!("write ISO {}: {e}", iso_path.display()))?;
            Some(iso_path.to_string_lossy().to_string())
        }
        _ => None,
    };

    let mut out = String::new();
    let _ = write!(
        out,
        "{{\"ok\":{},\"volumeId\":\"{}\",\"videoTsDir\":\"{}\",\"isoPath\":{},\"totalSectors\":{},\"verifyErrors\":{},\"verifyWarnings\":{},\"files\":[",
        report.is_ok(),
        json_escape(&volume_id),
        json_escape(&video_ts_dir.to_string_lossy()),
        iso_written.map_or_else(
            || "null".to_string(),
            |p| format!("\"{}\"", json_escape(&p))
        ),
        compiled.total_sectors,
        report.error_count(),
        report.warning_count()
    );
    for (i, f) in compiled.files.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let _ = write!(out, "\"{}\"", json_escape(&f.name));
    }
    out.push_str("]}");
    Ok(out)
}

/// Builds a full `schemaVersion: 2` (or v1) `.quark.json` project string using `quark-project`,
/// supporting multiple VTSs, multiple menus with custom CLUT/color schemes & baked SPU highlights,
/// multiple titles, multiple audio/subtitle tracks, and named chapters.
pub fn build_project_json(project_json: &str) -> Result<String, String> {
    let project = quark_project::QuarkProject::from_json_str(project_json)?;
    let res = quark_project::build_project(&project, None, None)?;
    let mut out = String::new();
    let _ = write!(
        out,
        "{{\"ok\":{},\"volumeId\":\"{}\",\"videoTsDir\":\"{}\",\"isoPath\":{},\"totalSectors\":{},\"verifyErrors\":{},\"verifyWarnings\":{},\"files\":[",
        res.verification.is_ok(),
        json_escape(&res.volume_id),
        json_escape(&res.video_ts_dir),
        res.iso_path
            .as_deref()
            .map_or_else(|| "null".to_string(), |p| format!("\"{}\"", json_escape(p))),
        res.total_sectors,
        res.verification.error_count(),
        res.verification.warning_count()
    );
    for (i, f) in res.files.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let _ = write!(out, "\"{}\"", json_escape(f));
    }
    out.push_str("]}");
    Ok(out)
}

/// Decodes the `iframe_index`-th I-frame from an `.m2v`/`.m1v`/`.VOB` file into a BMP data URI
/// for live WYSIWYG preview in Quark DVD Studio.
///
/// For `iframe_index == 0`, reads up to 4 MiB; for higher GOP/chapter indices, streams up to
/// 64 MiB (or the full elementary stream) so chapter scrubbing works on real-world titles.
pub fn decode_mpeg2_preview_data_url(path: &Path, iframe_index: usize) -> Result<String, String> {
    let mut f = File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
    let max_bytes: u64 = if iframe_index == 0 {
        4 * 1024 * 1024
    } else {
        64 * 1024 * 1024
    };
    let mut buf = Vec::new();
    f.by_ref()
        .take(max_bytes)
        .read_to_end(&mut buf)
        .map_err(|e| format!("read {}: {e}", path.display()))?;
    let frame = quark_es::mpeg2_decode::decode_mpeg2_iframe(&buf, iframe_index)
        .map_err(|e| format!("decode MPEG-2 I-frame #{iframe_index}: {e}"))?;
    let bmp = frame.to_bmp_bytes();
    Ok(format!("data:image/bmp;base64,{}", encode_base64(&bmp)))
}

/// Decodes a subtitle event from a `.sup`, `.sst`, `.son`, or `.png`/`.bmp` asset and renders
/// it with the supplied 16-entry `PGC_CLUT` (`0x00YYCbCr`) into a transparent RGBA PNG data URI
/// for live Title subtitle preview in Quark DVD Studio.
pub fn decode_subtitle_preview_json(
    sub_path: &Path,
    event_index: usize,
    clut: &[u32; 16],
) -> Result<String, String> {
    let ext = sub_path
        .extension()
        .and_then(|e| e.to_str())
        .map_or_default(str::to_ascii_lowercase);

    let (event_count, pts_ms, decoded) = if ext == "sup" {
        let bytes = fs::read(sub_path).map_err(|e| format!("read {}: {e}", sub_path.display()))?;
        let events =
            quark_es::spu::parse_sup_stream(&bytes).map_err(|e| format!("parse .sup: {e}"))?;
        if events.is_empty() {
            return Err("subtitle .sup file contains 0 events".to_string());
        }
        let idx = event_index.min(events.len() - 1);
        let ev = &events[idx];
        let spu = quark_es::spu::decode_spu_packet(&ev.packet)
            .map_err(|e| format!("decode SPU event #{idx}: {e}"))?;
        (events.len(), ev.pts_90khz / 90, spu)
    } else if ext == "sst" || ext == "son" {
        let text = fs::read_to_string(sub_path)
            .map_err(|e| format!("read {}: {e}", sub_path.display()))?;
        let script = quark_es::sub_scripts::parse_subtitle_script(&text, VideoStandard::Ntsc)
            .map_err(|e| format!("parse subtitle script: {e}"))?;
        if script.entries.is_empty() {
            return Err("subtitle script contains 0 entries".to_string());
        }
        let idx = event_index.min(script.entries.len() - 1);
        let entry = &script.entries[idx];
        let base_dir = sub_path.parent().unwrap_or_else(|| Path::new("."));
        let img_path = script.directory.as_deref().map_or_else(
            || base_dir.join(&entry.filename),
            |d| base_dir.join(d).join(&entry.filename),
        );
        let img_bytes =
            fs::read(&img_path).map_err(|e| format!("read {}: {e}", img_path.display()))?;
        let (x1, y1, x2, y2) = script.display_area;
        let cfg = quark_es::spu::SpuEncodeConfig {
            x_start: x1,
            y_start: y1,
            width: x2.saturating_sub(x1).saturating_add(1).min(720),
            height: y2.saturating_sub(y1).saturating_add(1).min(576),
            colors: script.colors,
            contrast: script.contrast,
            forced: entry.forced,
            duration_ticks: Some(entry.duration_ticks),
        };
        let pkt = quark_es::spu::encode_image_to_spu(&img_bytes, &cfg)
            .map_err(|e| format!("encode subtitle image: {e}"))?;
        let spu = quark_es::spu::decode_spu_packet(&pkt).map_err(|e| format!("decode SPU: {e}"))?;
        (script.entries.len(), entry.start_pts_90khz / 90, spu)
    } else if ext == "png" || ext == "bmp" {
        let img_bytes =
            fs::read(sub_path).map_err(|e| format!("read {}: {e}", sub_path.display()))?;
        let cfg = quark_es::spu::SpuEncodeConfig {
            x_start: 0,
            y_start: 0,
            width: 720,
            height: 480,
            colors: [3, 2, 1, 0],
            contrast: [15, 15, 15, 0],
            forced: false,
            duration_ticks: None,
        };
        let pkt = quark_es::spu::encode_image_to_spu(&img_bytes, &cfg)
            .map_err(|e| format!("encode image to SPU: {e}"))?;
        let spu = quark_es::spu::decode_spu_packet(&pkt).map_err(|e| format!("decode SPU: {e}"))?;
        (1, 0, spu)
    } else {
        return Err(format!(
            "unsupported subtitle preview format `.{ext}` (expected .sup, .sst, .son, .png, or .bmp)"
        ));
    };

    let png_bytes = decoded.to_rgba_png_bytes(clut);
    let data_url = format!("data:image/png;base64,{}", encode_base64(&png_bytes));
    Ok(format!(
        "{{\"eventCount\":{event_count},\"eventIndex\":{},\"ptsMs\":{pts_ms},\"x\":{},\"y\":{},\"width\":{},\"height\":{},\"colors\":[{},{},{},{}],\"contrast\":[{},{},{},{}],\"forced\":{},\"pngDataUrl\":\"{}\"}}",
        event_index.min(event_count.saturating_sub(1)),
        decoded.x_start,
        decoded.y_start,
        decoded.width,
        decoded.height,
        decoded.colors[0],
        decoded.colors[1],
        decoded.colors[2],
        decoded.colors[3],
        decoded.contrast[0],
        decoded.contrast[1],
        decoded.contrast[2],
        decoded.contrast[3],
        decoded.forced,
        json_escape(&data_url)
    ))
}

/// Decodes the opening I-frame of a specific menu cell (`VMGM` or `VTSM`) directly from a
/// `VIDEO_TS` directory or `.iso`/`.img` image into a BMP data URI!
pub fn decode_disc_menu_preview_data_url(
    disc_path: &Path,
    vts_nr: u16,
    vob_id: u16,
    cell_id: u8,
) -> Result<String, String> {
    let is_iso = disc_path.is_file()
        && disc_path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("iso") || e.eq_ignore_ascii_case("img"));

    let mut cell_vob_bytes = Vec::new();
    if is_iso {
        let mut iso = IsoReader::open(disc_path).map_err(|e| e.to_string())?;
        let (vob_name, c_adt) = if vts_nr == 0 {
            let vmg = VmgIfo::parse(&iso.read_file("VIDEO_TS.IFO").map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
            ("VIDEO_TS.VOB".to_string(), vmg.vmgm_c_adt)
        } else {
            let vts = VtsIfo::parse(
                &iso.read_file(&format!("VTS_{vts_nr:02}_0.IFO"))
                    .map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?;
            (format!("VTS_{vts_nr:02}_0.VOB"), vts.vtsm_c_adt)
        };
        let table = c_adt.ok_or_else(|| "menu C_ADT not present".to_string())?;
        let cell = table
            .cells
            .iter()
            .find(|c| c.vob_id == vob_id && c.cell_id == cell_id)
            .ok_or_else(|| format!("menu cell ({vob_id}/{cell_id}) not found"))?;
        let end_sec = cell.last_sector.min(cell.start_sector.saturating_add(512));
        let vobs = vec![vob_name];
        for s in cell.start_sector..=end_sec {
            if let Ok(sec) = iso.read_vob_sector(&vobs, s) {
                cell_vob_bytes.extend_from_slice(&sec);
            }
        }
    } else {
        let dir = if disc_path.join("VIDEO_TS.IFO").exists() {
            disc_path.to_path_buf()
        } else {
            disc_path.join("VIDEO_TS")
        };
        let (vob_path, c_adt) = if vts_nr == 0 {
            let vmg =
                VmgIfo::parse(&fs::read(dir.join("VIDEO_TS.IFO")).map_err(|e| e.to_string())?)
                    .map_err(|e| e.to_string())?;
            (dir.join("VIDEO_TS.VOB"), vmg.vmgm_c_adt)
        } else {
            let vts = VtsIfo::parse(
                &fs::read(dir.join(format!("VTS_{vts_nr:02}_0.IFO"))).map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?;
            (dir.join(format!("VTS_{vts_nr:02}_0.VOB")), vts.vtsm_c_adt)
        };
        let table = c_adt.ok_or_else(|| "menu C_ADT not present".to_string())?;
        let cell = table
            .cells
            .iter()
            .find(|c| c.vob_id == vob_id && c.cell_id == cell_id)
            .ok_or_else(|| format!("menu cell ({vob_id}/{cell_id}) not found"))?;
        let end_sec = cell.last_sector.min(cell.start_sector.saturating_add(512));
        for s in cell.start_sector..=end_sec {
            if let Some(sec) = read_file_sector(&vob_path, s) {
                cell_vob_bytes.extend_from_slice(&sec);
            }
        }
    }

    let frame = quark_es::mpeg2_decode::decode_mpeg2_iframe(&cell_vob_bytes, 0)
        .map_err(|e| format!("decode menu I-frame: {e}"))?;
    let bmp = frame.to_bmp_bytes();
    Ok(format!("data:image/bmp;base64,{}", encode_base64(&bmp)))
}

/// Snaps `CellTimes.txt` frame numbers (or `HH:MM:SS:FF` timecodes) to exact MPEG-2 GOP I-frames,
/// returning each chapter's exact snapped GOP index, I-frame index, timecode, delta frames,
/// and `closedGop` flag.
pub fn snap_chapters_json(
    video_path: &Path,
    celltimes_text: &str,
    standard: &str,
) -> Result<String, String> {
    let std_enum = if standard.eq_ignore_ascii_case("pal") {
        VideoStandard::Pal
    } else {
        VideoStandard::Ntsc
    };
    let fps: u64 = if std_enum == VideoStandard::Pal {
        25
    } else {
        30
    };

    let vid_bytes = if video_path.as_os_str().is_empty() {
        build_synthetic_mpeg2_stream(std_enum, 10, 12)
    } else {
        fs::read(video_path).map_err(|e| format!("read video {}: {e}", video_path.display()))?
    };
    let info = analyze_mpeg2_video(&vid_bytes).map_err(|e| format!("analyze MPEG-2: {e}"))?;

    // Parse either raw frame numbers (`CellTimes.txt`) or `HH:MM:SS:FF` timecodes
    let mut requested_frames: Vec<u64> = Vec::new();
    for raw in celltimes_text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        if line.contains(':') {
            let parts: Vec<&str> = line.split([':', ';']).collect();
            if parts.len() == 4
                && let (Ok(h), Ok(m), Ok(s), Ok(f)) = (
                    parts[0].parse::<u64>(),
                    parts[1].parse::<u64>(),
                    parts[2].parse::<u64>(),
                    parts[3].parse::<u64>(),
                )
            {
                requested_frames.push((h * 3600 + m * 60 + s) * fps + f);
            }
        } else if let Ok(frame_nr) = line.parse::<u64>() {
            requested_frames.push(frame_nr);
        }
    }
    if requested_frames.is_empty() {
        requested_frames.push(0);
    }

    // Build exact GOP start frame table (each GOP begins on an I-frame!)
    let mut gop_start_frames = Vec::with_capacity(info.gops.len());
    let mut acc = 0u64;
    for g in &info.gops {
        gop_start_frames.push((acc, g.closed_gop));
        acc += g.pictures.len() as u64;
    }

    let fmt_tc = |frame: u64| -> String {
        let total_s = frame / fps;
        let ff = frame % fps;
        let hh = total_s / 3600;
        let mm = (total_s % 3600) / 60;
        let ss = total_s % 60;
        format!("{hh:02}:{mm:02}:{ss:02}:{ff:02}")
    };

    let mut out = format!(
        "{{\"standard\":\"{:?}\",\"totalGops\":{},\"totalFrames\":{},\"chapters\":[",
        info.standard,
        info.gops.len(),
        info.total_frames
    );
    for (idx, &req) in requested_frames.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        let mut best_gop = 0usize;
        let mut best_dist = u64::MAX;
        for (gi, &(g_frame, _)) in gop_start_frames.iter().enumerate() {
            let dist = g_frame.abs_diff(req);
            if dist < best_dist {
                best_dist = dist;
                best_gop = gi;
            }
        }
        let (snapped_frame, closed_gop) =
            gop_start_frames.get(best_gop).copied().unwrap_or((0, true));
        let delta = snapped_frame.cast_signed() - req.cast_signed();
        let _ = write!(
            out,
            "{{\"index\":{},\"requestedFrame\":{req},\"requestedTc\":\"{}\",\"gopIndex\":{best_gop},\"iframeNumber\":{snapped_frame},\"snappedTc\":\"{}\",\"deltaFrames\":{delta},\"closedGop\":{closed_gop}}}",
            idx + 1,
            fmt_tc(req),
            fmt_tc(snapped_frame)
        );
    }
    out.push_str("]}");
    Ok(out)
}

/// Computes DVD-9 Dual-Layer 16-sector ECC-aligned Layer Break candidates for a disc (`VIDEO_TS` or `.iso`).
pub fn plan_layer_break_json(disc_path: &Path) -> Result<String, String> {
    let (vmg, vts_list) = load_vmg_and_vts_list(disc_path)?;
    let iso_reader = if disc_path.is_file()
        && disc_path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("iso") || e.eq_ignore_ascii_case("img"))
    {
        IsoReader::open(disc_path).ok()
    } else {
        None
    };

    let mut cell_lbas: Vec<u32> = Vec::new();
    let mut label_by_lba: Vec<(u32, String)> = Vec::new();
    let mut total_sectors = iso_reader.as_ref().map_or(0, |r| r.total_sectors);

    for (idx, vts) in vts_list.iter().enumerate() {
        let vts_nr = idx + 1;
        if let Some(ifo_lba) = iso_reader.as_ref().and_then(|r| {
            r.find_file(&format!("VTS_{vts_nr:02}_0.IFO"))
                .map(|f| f.lba)
        }) {
            cell_lbas.push(ifo_lba);
            label_by_lba.push((ifo_lba, format!("VTS_{vts_nr:02} Start (IFO boundary)")));
        }
        let vobs_base = iso_reader
            .as_ref()
            .and_then(|r| {
                r.find_file(&format!("VTS_{vts_nr:02}_1.VOB"))
                    .map(|f| f.lba)
            })
            .unwrap_or_else(|| {
                let vts_start = vmg
                    .titles
                    .iter()
                    .find(|t| usize::from(t.vts_nr) == vts_nr)
                    .map_or(total_sectors, |t| t.vts_start_sector);
                vts_start.saturating_add(vts.vtstt_vobs_sector)
            });
        for cell in &vts.vts_c_adt.cells {
            let abs_lba = vobs_base.saturating_add(cell.start_sector);
            let end_lba = vobs_base.saturating_add(cell.last_sector);
            total_sectors = total_sectors.max(end_lba.saturating_add(1));
            cell_lbas.push(abs_lba);
            label_by_lba.push((
                abs_lba,
                format!(
                    "VTS_{vts_nr:02} VOB {} / Cell {}",
                    cell.vob_id, cell.cell_id
                ),
            ));
        }
    }

    let plans = quark_fs::layer_break::plan_dvd9_layer_break(
        &cell_lbas,
        total_sectors,
        quark_fs::layer_break::DVD9_MAX_L0_SECTORS,
    );
    let mut out = format!(
        "{{\"totalSectors\":{total_sectors},\"isDvd9\":{},\"plans\":[",
        total_sectors > 2_295_104
    );
    for (i, p) in plans.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let label = label_by_lba
            .iter()
            .find(|(lba, _)| *lba == p.original_cell_lba)
            .map_or("Cell", |(_, l)| l.as_str());
        let _ = write!(
            out,
            "{{\"label\":\"{}\",\"l0Sectors\":{},\"l1Sectors\":{},\"preGapPadSectors\":{},\"eccAligned\":{}}}",
            json_escape(label),
            p.layer0_sectors,
            p.layer1_sectors,
            p.alignment_pad_sectors,
            p.layer0_sectors.is_multiple_of(16)
        );
    }
    out.push_str("]}");
    Ok(out)
}

fn load_vmg_and_vts_list(path: &Path) -> Result<(VmgIfo, Vec<VtsIfo>), String> {
    if path.is_file()
        && path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("iso") || e.eq_ignore_ascii_case("img"))
    {
        let mut iso = IsoReader::open(path).map_err(|e| e.to_string())?;
        let vmg_bytes = iso.read_file("VIDEO_TS.IFO").map_err(|e| e.to_string())?;
        let vmg = VmgIfo::parse(&vmg_bytes).map_err(|e| e.to_string())?;
        let mut vts_list = Vec::with_capacity(usize::from(vmg.nr_of_title_sets));
        for vts_nr in 1..=vmg.nr_of_title_sets {
            let bytes = iso
                .read_file(&format!("VTS_{vts_nr:02}_0.IFO"))
                .map_err(|e| e.to_string())?;
            vts_list.push(VtsIfo::parse(&bytes).map_err(|e| e.to_string())?);
        }
        return Ok((vmg, vts_list));
    }
    let dir = if path.join("VIDEO_TS.IFO").exists() {
        path.to_path_buf()
    } else {
        path.join("VIDEO_TS")
    };
    let vmg_bytes = fs::read(dir.join("VIDEO_TS.IFO")).map_err(|e| e.to_string())?;
    let vmg = VmgIfo::parse(&vmg_bytes).map_err(|e| e.to_string())?;
    let mut vts_list = Vec::with_capacity(usize::from(vmg.nr_of_title_sets));
    for vts_nr in 1..=vmg.nr_of_title_sets {
        let p = dir.join(format!("VTS_{vts_nr:02}_0.IFO"));
        let bytes = fs::read(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        vts_list.push(VtsIfo::parse(&bytes).map_err(|e| e.to_string())?);
    }
    Ok((vmg, vts_list))
}

fn disasm_cmd(cmd: VmCommand) -> String {
    quark_vm::isa::decode(cmd).map_or_else(|_| cmd.disassemble(), |inst| inst.to_string())
}

fn menu_id_name(id: u8) -> &'static str {
    match id {
        2 => "Title Menu",
        3 => "Root Menu",
        4 => "Subp Menu",
        5 => "Audio Menu",
        6 => "Angle Menu",
        7 => "PTT Menu",
        _ => "Menu",
    }
}

fn find_menu_pgcn_in_ut(ut: Option<&quark_spec::ifo::PgciUt>, menu_id: u8) -> Option<u16> {
    let lu = ut?.units.first()?;
    for (idx, e) in lu.pgcit.entries.iter().enumerate() {
        if e.is_entry_pgc() && e.menu_id() == menu_id {
            return Some((idx + 1) as u16);
        }
    }
    None
}

fn resolve_vts_title_pgcn(vts: &VtsIfo, vts_ttn: u8) -> u16 {
    vts.ptt_srpt
        .titles
        .get(usize::from(vts_ttn.saturating_sub(1)))
        .and_then(|ptts| ptts.first())
        .map_or(1, |ptt| ptt.pgcn)
}

fn collect_edges_from_cmds(
    from_id: &str,
    cur_domain: &str,
    cur_vts: u8,
    cmds: &[VmCommand],
    vmg: &VmgIfo,
    vts_list: &[VtsIfo],
    edges: &mut BTreeSet<(String, String, String)>,
) {
    use quark_vm::isa::{Instruction, JumpCallOp, LinkOp};

    for &raw in cmds {
        let Ok(inst) = quark_vm::isa::decode(raw) else {
            continue;
        };
        let label = inst.to_string();
        let target: Option<String> = match inst {
            Instruction::JumpCall { op, .. } => match op {
                JumpCallOp::JumpTt(ttn) => {
                    vmg.titles.get(usize::from(ttn.saturating_sub(1))).map(|t| {
                        let pgcn = vts_list
                            .get(usize::from(t.vts_nr.saturating_sub(1)))
                            .map_or(1, |v| resolve_vts_title_pgcn(v, t.vts_title_nr));
                        format!("VTST:{}:{pgcn}", t.vts_nr)
                    })
                }
                JumpCallOp::JumpVtsTt(vts_ttn) | JumpCallOp::JumpVtsPtt { ttn: vts_ttn, .. } => {
                    let pgcn = vts_list
                        .get(usize::from(cur_vts.saturating_sub(1)))
                        .map_or(1, |v| resolve_vts_title_pgcn(v, vts_ttn));
                    Some(format!("VTST:{cur_vts}:{pgcn}"))
                }
                JumpCallOp::JumpSsFp | JumpCallOp::CallSsFp { .. } => Some("FP".to_string()),
                JumpCallOp::JumpSsVmgmMenu(m) | JumpCallOp::CallSsVmgmMenu { menu_id: m, .. } => {
                    find_menu_pgcn_in_ut(vmg.vmgm_pgci_ut.as_ref(), m).map(|p| format!("VMGM:{p}"))
                }
                JumpCallOp::JumpSsVmgmPgc(p) | JumpCallOp::CallSsVmgmPgc { pgcn: p, .. } => {
                    Some(format!("VMGM:{p}"))
                }
                JumpCallOp::JumpSsVtsm { vts, menu_id, .. } => vts_list
                    .get(usize::from(vts.saturating_sub(1)))
                    .and_then(|v| find_menu_pgcn_in_ut(v.vtsm_pgci_ut.as_ref(), menu_id))
                    .map(|p| format!("VTSM:{vts}:{p}")),
                JumpCallOp::CallSsVtsmMenu { menu_id, .. } => vts_list
                    .get(usize::from(cur_vts.saturating_sub(1)))
                    .and_then(|v| find_menu_pgcn_in_ut(v.vtsm_pgci_ut.as_ref(), menu_id))
                    .map(|p| format!("VTSM:{cur_vts}:{p}")),
                JumpCallOp::Exit => None,
            },
            Instruction::Link {
                link: LinkOp::Pgcn(p),
                ..
            }
            | Instruction::Set {
                link: Some(LinkOp::Pgcn(p)),
                ..
            }
            | Instruction::SetSystem {
                link: Some(LinkOp::Pgcn(p)),
                ..
            } => match cur_domain {
                "VMGM" => Some(format!("VMGM:{p}")),
                "VTSM" => Some(format!("VTSM:{cur_vts}:{p}")),
                "VTST" => Some(format!("VTST:{cur_vts}:{p}")),
                _ => None,
            },
            _ => None,
        };
        if let Some(to_id) = target {
            edges.insert((from_id.to_string(), to_id, label));
        }
    }
}

fn write_cmd_array(out: &mut String, cmds: &[VmCommand]) {
    out.push('[');
    for (i, &c) in cmds.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let _ = write!(out, "\"{}\"", json_escape(&disasm_cmd(c)));
    }
    out.push(']');
}

/// Extracts the complete real PGC navigation graph (all domains, PGCs, VM commands, and edges)
/// from either a `VIDEO_TS` directory or an `.iso`/`.img` disc image.
pub fn extract_nav_graph_json(path: &Path) -> Result<String, String> {
    let (vmg, vts_list) = load_vmg_and_vts_list(path)?;
    let mut nodes_json = Vec::new();
    let mut edges: BTreeSet<(String, String, String)> = BTreeSet::new();

    // 1. First-Play PGC
    {
        let fp = &vmg.first_play_pgc;
        collect_edges_from_cmds(
            "FP",
            "FP",
            0,
            &fp.commands.pre_commands,
            &vmg,
            &vts_list,
            &mut edges,
        );
        let mut n = String::from(
            "{\"id\":\"FP\",\"domain\":\"FP\",\"vts\":0,\"pgcn\":0,\"label\":\"FP_PGC\",\"subtitle\":\"First-Play\",\"cells\":0,\"duration\":\"\",\"pre\":",
        );
        write_cmd_array(&mut n, &fp.commands.pre_commands);
        n.push_str(",\"post\":");
        write_cmd_array(&mut n, &fp.commands.post_commands);
        let pre_qvm =
            quark_vm::decompile::decompile_to_qvm(&fp.commands.pre_commands, Some("FP_PGC Pre"));
        let post_qvm =
            quark_vm::decompile::decompile_to_qvm(&fp.commands.post_commands, Some("FP_PGC Post"));
        let _ = write!(
            n,
            ",\"cell\":[],\"preQvm\":\"{}\",\"postQvm\":\"{}\"}}",
            json_escape(&pre_qvm),
            json_escape(&post_qvm)
        );
        nodes_json.push(n);
    }

    // 2. VMGM PGCs
    if let Some(ut) = &vmg.vmgm_pgci_ut
        && let Some(lu) = ut.units.first()
    {
        for (idx, entry) in lu.pgcit.entries.iter().enumerate() {
            let pgcn = (idx + 1) as u16;
            let id = format!("VMGM:{pgcn}");
            collect_edges_from_cmds(
                &id,
                "VMGM",
                0,
                &entry.pgc.commands.pre_commands,
                &vmg,
                &vts_list,
                &mut edges,
            );
            collect_edges_from_cmds(
                &id,
                "VMGM",
                0,
                &entry.pgc.commands.post_commands,
                &vmg,
                &vts_list,
                &mut edges,
            );
            collect_edges_from_cmds(
                &id,
                "VMGM",
                0,
                &entry.pgc.commands.cell_commands,
                &vmg,
                &vts_list,
                &mut edges,
            );
            let label = if entry.is_entry_pgc() {
                format!("VMGM {} (PGC {pgcn})", menu_id_name(entry.menu_id()))
            } else {
                format!("VMGM PGC {pgcn}")
            };
            let subtitle = format!(
                "{} cell(s) · {}",
                entry.pgc.cell_playback.len(),
                entry.pgc.playback_time
            );
            let mut n = String::new();
            let _ = write!(
                n,
                "{{\"id\":\"{id}\",\"domain\":\"VMGM\",\"vts\":0,\"pgcn\":{pgcn},\"label\":\"{}\",\"subtitle\":\"{}\",\"cells\":{},\"duration\":\"{}\",\"pre\":",
                json_escape(&label),
                json_escape(&subtitle),
                entry.pgc.cell_playback.len(),
                entry.pgc.playback_time
            );
            write_cmd_array(&mut n, &entry.pgc.commands.pre_commands);
            n.push_str(",\"post\":");
            write_cmd_array(&mut n, &entry.pgc.commands.post_commands);
            n.push_str(",\"cell\":");
            write_cmd_array(&mut n, &entry.pgc.commands.cell_commands);
            let pre_qvm = quark_vm::decompile::decompile_to_qvm(
                &entry.pgc.commands.pre_commands,
                Some(&format!("{label} Pre")),
            );
            let post_qvm = quark_vm::decompile::decompile_to_qvm(
                &entry.pgc.commands.post_commands,
                Some(&format!("{label} Post")),
            );
            let _ = write!(
                n,
                ",\"preQvm\":\"{}\",\"postQvm\":\"{}\"}}",
                json_escape(&pre_qvm),
                json_escape(&post_qvm)
            );
            nodes_json.push(n);
        }
    }

    // 3. Each VTS: VTSM PGCs + Title PGCs
    for (v_idx, vts) in vts_list.iter().enumerate() {
        let vts_nr = (v_idx + 1) as u8;
        if let Some(ut) = &vts.vtsm_pgci_ut
            && let Some(lu) = ut.units.first()
        {
            for (idx, entry) in lu.pgcit.entries.iter().enumerate() {
                let pgcn = (idx + 1) as u16;
                let id = format!("VTSM:{vts_nr}:{pgcn}");
                collect_edges_from_cmds(
                    &id,
                    "VTSM",
                    vts_nr,
                    &entry.pgc.commands.pre_commands,
                    &vmg,
                    &vts_list,
                    &mut edges,
                );
                collect_edges_from_cmds(
                    &id,
                    "VTSM",
                    vts_nr,
                    &entry.pgc.commands.post_commands,
                    &vmg,
                    &vts_list,
                    &mut edges,
                );
                collect_edges_from_cmds(
                    &id,
                    "VTSM",
                    vts_nr,
                    &entry.pgc.commands.cell_commands,
                    &vmg,
                    &vts_list,
                    &mut edges,
                );
                let label = if entry.is_entry_pgc() {
                    format!(
                        "VTS_{vts_nr:02} {} (PGC {pgcn})",
                        menu_id_name(entry.menu_id())
                    )
                } else {
                    format!("VTS_{vts_nr:02} VTSM PGC {pgcn}")
                };
                let subtitle = format!(
                    "{} cell(s) · {}",
                    entry.pgc.cell_playback.len(),
                    entry.pgc.playback_time
                );
                let mut n = String::new();
                let _ = write!(
                    n,
                    "{{\"id\":\"{id}\",\"domain\":\"VTSM\",\"vts\":{vts_nr},\"pgcn\":{pgcn},\"label\":\"{}\",\"subtitle\":\"{}\",\"cells\":{},\"duration\":\"{}\",\"pre\":",
                    json_escape(&label),
                    json_escape(&subtitle),
                    entry.pgc.cell_playback.len(),
                    entry.pgc.playback_time
                );
                write_cmd_array(&mut n, &entry.pgc.commands.pre_commands);
                n.push_str(",\"post\":");
                write_cmd_array(&mut n, &entry.pgc.commands.post_commands);
                n.push_str(",\"cell\":");
                write_cmd_array(&mut n, &entry.pgc.commands.cell_commands);
                n.push('}');
                nodes_json.push(n);
            }
        }

        for (idx, entry) in vts.pgcit.entries.iter().enumerate() {
            let pgcn = (idx + 1) as u16;
            let id = format!("VTST:{vts_nr}:{pgcn}");
            collect_edges_from_cmds(
                &id,
                "VTST",
                vts_nr,
                &entry.pgc.commands.pre_commands,
                &vmg,
                &vts_list,
                &mut edges,
            );
            collect_edges_from_cmds(
                &id,
                "VTST",
                vts_nr,
                &entry.pgc.commands.post_commands,
                &vmg,
                &vts_list,
                &mut edges,
            );
            collect_edges_from_cmds(
                &id,
                "VTST",
                vts_nr,
                &entry.pgc.commands.cell_commands,
                &vmg,
                &vts_list,
                &mut edges,
            );
            let label = format!("VTS_{vts_nr:02} Title PGC {pgcn}");
            let subtitle = format!(
                "{} cell(s) · {}",
                entry.pgc.cell_playback.len(),
                entry.pgc.playback_time
            );
            let mut n = String::new();
            let _ = write!(
                n,
                "{{\"id\":\"{id}\",\"domain\":\"VTST\",\"vts\":{vts_nr},\"pgcn\":{pgcn},\"label\":\"{}\",\"subtitle\":\"{}\",\"cells\":{},\"duration\":\"{}\",\"pre\":",
                json_escape(&label),
                json_escape(&subtitle),
                entry.pgc.cell_playback.len(),
                entry.pgc.playback_time
            );
            write_cmd_array(&mut n, &entry.pgc.commands.pre_commands);
            n.push_str(",\"post\":");
            write_cmd_array(&mut n, &entry.pgc.commands.post_commands);
            n.push_str(",\"cell\":");
            write_cmd_array(&mut n, &entry.pgc.commands.cell_commands);
            let pre_qvm = quark_vm::decompile::decompile_to_qvm(
                &entry.pgc.commands.pre_commands,
                Some(&format!("{label} Pre")),
            );
            let post_qvm = quark_vm::decompile::decompile_to_qvm(
                &entry.pgc.commands.post_commands,
                Some(&format!("{label} Post")),
            );
            let _ = write!(
                n,
                ",\"preQvm\":\"{}\",\"postQvm\":\"{}\"}}",
                json_escape(&pre_qvm),
                json_escape(&post_qvm)
            );
            nodes_json.push(n);
        }
    }

    let mut out = String::new();
    let _ = write!(
        out,
        "{{\"vtsCount\":{},\"nodes\":[{}],\"edges\":[",
        vmg.nr_of_title_sets,
        nodes_json.join(",")
    );
    for (i, (from, to, label)) in edges.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let _ = write!(
            out,
            "{{\"from\":\"{}\",\"to\":\"{}\",\"label\":\"{}\"}}",
            json_escape(from),
            json_escape(to),
            json_escape(label)
        );
    }
    out.push_str("]}");
    Ok(out)
}

fn read_file_sector(path: &Path, sector: u32) -> Option<[u8; 2048]> {
    let mut f = File::open(path).ok()?;
    f.seek(SeekFrom::Start(u64::from(sector) * 2048)).ok()?;
    let mut buf = [0u8; 2048];
    f.read_exact(&mut buf).ok()?;
    Some(buf)
}

fn format_menu_page_json(
    domain: &str,
    vts_nr: u16,
    vob_id: u16,
    cell_id: u8,
    standard: VideoStandard,
    hli: &Hli,
) -> String {
    let std_str = match standard {
        VideoStandard::Pal => "PAL",
        VideoStandard::Ntsc => "NTSC",
    };
    let id = format!("{domain}:{vts_nr}:{vob_id}:{cell_id}");
    let label = if vts_nr == 0 {
        format!(
            "VMGM Menu (VOB {vob_id} / Cell {cell_id} · {} btn)",
            hli.buttons.len()
        )
    } else {
        format!(
            "VTS_{vts_nr:02} Menu (VOB {vob_id} / Cell {cell_id} · {} btn)",
            hli.buttons.len()
        )
    };
    let mut out = String::new();
    let _ = write!(
        out,
        "{{\"id\":\"{id}\",\"label\":\"{}\",\"domain\":\"{domain}\",\"vts\":{vts_nr},\"vobId\":{vob_id},\"cellId\":{cell_id},\"standard\":\"{std_str}\",\"buttons\":[",
        json_escape(&label)
    );
    for (idx, b) in hli.buttons.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        let btn_id = idx + 1;
        let cmd_str = disasm_cmd(b.command);
        let _ = write!(
            out,
            "{{\"id\":{btn_id},\"label\":\"Button {btn_id}\",\"x1\":{},\"y1\":{},\"x2\":{},\"y2\":{},\"scheme\":{},\"up\":{},\"down\":{},\"left\":{},\"right\":{},\"command\":\"{}\"}}",
            b.x_start,
            b.y_start,
            b.x_end,
            b.y_end,
            b.color_scheme.clamp(1, 3),
            b.up.max(1),
            b.down.max(1),
            b.left.max(1),
            b.right.max(1),
            json_escape(&cmd_str)
        );
    }
    out.push_str("]}");
    out
}

/// Extracts all active `VMGM` and `VTSM` menu `HLI` button pages from a `VIDEO_TS` directory or `.iso`/`.img` image.
pub fn extract_menus_json(path: &Path) -> Result<String, String> {
    let mut pages: Vec<String> = Vec::new();
    let is_iso = path.is_file()
        && path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("iso") || e.eq_ignore_ascii_case("img"));

    if is_iso {
        let mut iso = IsoReader::open(path).map_err(|e| e.to_string())?;
        let vmg_bytes = iso.read_file("VIDEO_TS.IFO").map_err(|e| e.to_string())?;
        let vmg = VmgIfo::parse(&vmg_bytes).map_err(|e| e.to_string())?;

        if let Some(c_adt) = &vmg.vmgm_c_adt {
            let mvob = vec!["VIDEO_TS.VOB".to_string()];
            for cell in &c_adt.cells {
                if let Ok(sec) = iso.read_vob_sector(&mvob, cell.start_sector)
                    && let Ok(nav) = quark_spec::vob::NavPack::parse(&sec)
                    && nav.pci.hli.gi.hli_ss == 1
                    && !nav.pci.hli.buttons.is_empty()
                {
                    pages.push(format_menu_page_json(
                        "VMGM",
                        0,
                        cell.vob_id,
                        cell.cell_id,
                        vmg.vmgm_video_attr.standard,
                        &nav.pci.hli,
                    ));
                }
            }
        }

        for vts_nr in 1..=vmg.nr_of_title_sets {
            let Ok(vts_bytes) = iso.read_file(&format!("VTS_{vts_nr:02}_0.IFO")) else {
                continue;
            };
            let Ok(vts) = VtsIfo::parse(&vts_bytes) else {
                continue;
            };
            if let Some(c_adt) = &vts.vtsm_c_adt {
                let mvob = vec![format!("VTS_{vts_nr:02}_0.VOB")];
                for cell in &c_adt.cells {
                    if let Ok(sec) = iso.read_vob_sector(&mvob, cell.start_sector)
                        && let Ok(nav) = quark_spec::vob::NavPack::parse(&sec)
                        && nav.pci.hli.gi.hli_ss == 1
                        && !nav.pci.hli.buttons.is_empty()
                    {
                        pages.push(format_menu_page_json(
                            "VTSM",
                            vts_nr,
                            cell.vob_id,
                            cell.cell_id,
                            vts.vtsm_video_attr.standard,
                            &nav.pci.hli,
                        ));
                    }
                }
            }
        }
    } else {
        let dir = if path.join("VIDEO_TS.IFO").exists() {
            path.to_path_buf()
        } else {
            path.join("VIDEO_TS")
        };
        let vmg_bytes = fs::read(dir.join("VIDEO_TS.IFO")).map_err(|e| e.to_string())?;
        let vmg = VmgIfo::parse(&vmg_bytes).map_err(|e| e.to_string())?;

        if let Some(c_adt) = &vmg.vmgm_c_adt {
            let mvob = dir.join("VIDEO_TS.VOB");
            for cell in &c_adt.cells {
                if let Some(sec) = read_file_sector(&mvob, cell.start_sector)
                    && let Ok(nav) = quark_spec::vob::NavPack::parse(&sec)
                    && nav.pci.hli.gi.hli_ss == 1
                    && !nav.pci.hli.buttons.is_empty()
                {
                    pages.push(format_menu_page_json(
                        "VMGM",
                        0,
                        cell.vob_id,
                        cell.cell_id,
                        vmg.vmgm_video_attr.standard,
                        &nav.pci.hli,
                    ));
                }
            }
        }

        for vts_nr in 1..=vmg.nr_of_title_sets {
            let Ok(vts_bytes) = fs::read(dir.join(format!("VTS_{vts_nr:02}_0.IFO"))) else {
                continue;
            };
            let Ok(vts) = VtsIfo::parse(&vts_bytes) else {
                continue;
            };
            if let Some(c_adt) = &vts.vtsm_c_adt {
                let mvob = dir.join(format!("VTS_{vts_nr:02}_0.VOB"));
                for cell in &c_adt.cells {
                    if let Some(sec) = read_file_sector(&mvob, cell.start_sector)
                        && let Ok(nav) = quark_spec::vob::NavPack::parse(&sec)
                        && nav.pci.hli.gi.hli_ss == 1
                        && !nav.pci.hli.buttons.is_empty()
                    {
                        pages.push(format_menu_page_json(
                            "VTSM",
                            vts_nr,
                            cell.vob_id,
                            cell.cell_id,
                            vts.vtsm_video_attr.standard,
                            &nav.pci.hli,
                        ));
                    }
                }
            }
        }
    }

    Ok(format!("{{\"menus\":[{}]}}", pages.join(",")))
}

/// Returns all built-in MPEG-2 quantization matrix presets (raster order, 64 entries each) as JSON.
pub fn get_quant_matrix_presets_json() -> String {
    use quark_mpeg2::tables::QuantMatrixPreset;

    let presets: &[(&str, &str, &str, QuantMatrixPreset)] = &[
        (
            "hcmpeg",
            "HC-MPEG (Default)",
            "Standard MPEG intra + gentle 16..33 non-intra roll-off; best all-around 2–8 Mbps",
            QuantMatrixPreset::HcMpeg,
        ),
        (
            "default",
            "MPEG-2 Standard",
            "ISO/IEC 13818-2 standard intra & flat-16 non-intra matrices",
            QuantMatrixPreset::MpegDefault,
        ),
        (
            "hc",
            "HC General",
            "General-purpose custom DVD quantization matrix",
            QuantMatrixPreset::Hc,
        ),
        (
            "fox1",
            "Fox1 (High Bitrate)",
            "Sharp cinema detail preservation for high-bitrate encodes (6–9.8 Mbps)",
            QuantMatrixPreset::Fox1,
        ),
        (
            "avamat6",
            "Avamat6 (Mid Bitrate)",
            "Balanced mid-bitrate DVD matrix (3.5–6 Mbps)",
            QuantMatrixPreset::Avamat6,
        ),
        (
            "qlb",
            "QLB (Low Bitrate)",
            "Smooth low-bitrate matrix (1.5–3.5 Mbps) minimizing mosquito noise",
            QuantMatrixPreset::Qlb,
        ),
        (
            "anime",
            "Anime / Cel",
            "Flat high-frequency intra (8..32) to prevent lineart ringing + clean 16..20 inter",
            QuantMatrixPreset::Anime,
        ),
    ];

    let mut out = String::from("{\"presets\":[");
    for (idx, (id, label, desc, preset)) in presets.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        let (intra, non_intra) = preset.matrices();
        let _ = write!(
            out,
            "{{\"id\":\"{id}\",\"label\":\"{}\",\"description\":\"{}\",\"intra\":[",
            json_escape(label),
            json_escape(desc)
        );
        for (i, v) in intra.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let _ = write!(out, "{v}");
        }
        out.push_str("],\"nonIntra\":[");
        for (i, v) in non_intra.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let _ = write!(out, "{v}");
        }
        out.push_str("]}");
    }
    out.push_str("]}");
    out
}

/// Probes for optional external decoder tools (`ffmpeg` and VapourSynth `vspipe`) and returns
/// runtime setup status JSON including the current OS for install guidance.
pub fn detect_encoder_tools_json(
    custom_ffmpeg: Option<&str>,
    custom_vspipe: Option<&str>,
) -> String {
    let ff = quark_mpeg2::y4m::probe_ffmpeg(custom_ffmpeg);
    let vs = quark_mpeg2::y4m::probe_vspipe(custom_vspipe);
    format!(
        "{{\"os\":\"{}\",\"ffmpeg\":{{\"available\":{},\"path\":\"{}\",\"version\":\"{}\"}},\"vspipe\":{{\"available\":{},\"path\":\"{}\",\"version\":\"{}\"}}}}",
        std::env::consts::OS,
        ff.available,
        json_escape(&ff.path),
        json_escape(&ff.version),
        vs.available,
        json_escape(&vs.path),
        json_escape(&vs.version)
    )
}

/// Request payload for encoding a `.y4m`, `.vpy`, or any `ffmpeg`-readable video into `.m2v`.
#[derive(Debug, Clone)]
pub struct StudioEncodeRequest {
    pub input_path: String,
    pub output_path: String,
    pub standard: String,
    pub aspect: String,
    pub target_bitrate_kbps: u32,
    pub max_bitrate_kbps: u32,
    pub gop_size: usize,
    pub b_frames: usize,
    pub closed_gop: bool,
    pub tune: String,
    pub interlace: String,
    pub matrix: String,
    pub custom_intra_matrix: Option<Vec<u8>>,
    pub custom_non_intra_matrix: Option<Vec<u8>>,
    pub aq_strength: f32,
    pub two_pass: bool,
    pub trellis: bool,
    pub intra_vlc: String,
    pub adaptive_b_frames: bool,
    pub adaptive_matrix: bool,
    pub intra_dc_precision: u8,
    pub scene_change_threshold: f32,
    pub search_range: i32,
    pub chapter_frames: Vec<usize>,
    pub zones: Vec<(usize, usize, f32)>,
    pub profile: bool,
    pub scale_mode: String,
    pub bt709_to_bt601: bool,
    pub ffmpeg_path: Option<String>,
    pub vspipe_path: Option<String>,
    pub scc_path: Option<String>,
    pub filters: quark_mpeg2::filters::FilterConfig,
}

/// Encodes a `.y4m` file to a DVD-Video MPEG-2 `.m2v` elementary stream with streaming constant RAM.
pub fn encode_mpeg2_video_json(req: &StudioEncodeRequest) -> Result<String, String> {
    use std::io::BufWriter;
    use std::time::Instant;

    use quark_mpeg2::encoder::{
        AspectRatio, EncodeConfig, EncodeTune, InterlaceMode, IntraVlcMode, Mpeg2Encoder, RateZone,
        VideoStandard as EncStandard,
    };
    use quark_mpeg2::tables::QuantMatrixPreset;
    use quark_mpeg2::y4m::{AutoFrameSource, ScaleMode};

    let input_path = Path::new(&req.input_path);
    let output_path = Path::new(&req.output_path);
    if !input_path.exists() {
        return Err(format!("input file not found: {}", input_path.display()));
    }
    if let Some(parent) = output_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| format!("create output dir: {e}"))?;
    }

    let standard = match req.standard.to_ascii_lowercase().as_str() {
        "ntsc" => EncStandard::Ntsc2997,
        "pal" => EncStandard::Pal25,
        "film" | "pulldown" | "ntsc-film" => EncStandard::NtscFilm23976Pulldown,
        other => {
            return Err(format!(
                "unsupported standard `{other}` (use ntsc, pal, or film)"
            ));
        }
    };
    let aspect = match req.aspect.trim() {
        "4:3" => AspectRatio::Dar4x3,
        "16:9" => AspectRatio::Dar16x9,
        other => return Err(format!("unsupported aspect `{other}` (use 16:9 or 4:3)")),
    };
    let tune = match req.tune.to_ascii_lowercase().as_str() {
        "anime" => EncodeTune::Anime,
        "standard" => EncodeTune::Standard,
        other => {
            return Err(format!(
                "unsupported tune `{other}` (use standard or anime)"
            ));
        }
    };
    let interlace = match req.interlace.to_ascii_lowercase().as_str() {
        "progressive" | "prog" | "" => InterlaceMode::Progressive,
        "tff" | "interlaced-tff" => InterlaceMode::InterlacedTff,
        "bff" | "interlaced-bff" => InterlaceMode::InterlacedBff,
        other => {
            return Err(format!(
                "unsupported interlace mode `{other}` (use progressive, tff, or bff)"
            ));
        }
    };
    let matrix = match req.matrix.to_ascii_lowercase().as_str() {
        "hcmpeg" => QuantMatrixPreset::HcMpeg,
        "default" | "mpeg" => QuantMatrixPreset::MpegDefault,
        "hc" => QuantMatrixPreset::Hc,
        "fox1" => QuantMatrixPreset::Fox1,
        "avamat6" => QuantMatrixPreset::Avamat6,
        "qlb" => QuantMatrixPreset::Qlb,
        "anime" => QuantMatrixPreset::Anime,
        other => return Err(format!("unsupported quant matrix preset `{other}`")),
    };
    let intra_vlc = match req.intra_vlc.to_ascii_lowercase().as_str() {
        "auto" => IntraVlcMode::Auto,
        "b14" => IntraVlcMode::TableB14,
        "b15" => IntraVlcMode::TableB15,
        other => {
            return Err(format!(
                "unsupported intra_vlc `{other}` (use auto, b14, or b15)"
            ));
        }
    };

    let custom_intra_matrix = match &req.custom_intra_matrix {
        Some(v) => {
            if v.len() != 64 {
                return Err(format!(
                    "custom intra matrix must have 64 entries, got {}",
                    v.len()
                ));
            }
            let mut arr = [0u8; 64];
            arr.copy_from_slice(v);
            arr[0] = 8;
            for x in &mut arr {
                *x = (*x).max(1);
            }
            Some(arr)
        }
        None => None,
    };
    let custom_non_intra_matrix = match &req.custom_non_intra_matrix {
        Some(v) => {
            if v.len() != 64 {
                return Err(format!(
                    "custom non-intra matrix must have 64 entries, got {}",
                    v.len()
                ));
            }
            let mut arr = [0u8; 64];
            arr.copy_from_slice(v);
            for x in &mut arr {
                *x = (*x).max(1);
            }
            Some(arr)
        }
        None => None,
    };

    let cfg = EncodeConfig {
        standard,
        aspect,
        target_bitrate_bps: req.target_bitrate_kbps.saturating_mul(1000).max(200_000),
        max_bitrate_bps: req
            .max_bitrate_kbps
            .saturating_mul(1000)
            .clamp(500_000, 9_800_000),
        gop_size: req.gop_size,
        b_frames: req.b_frames.min(2),
        closed_gop: req.closed_gop,
        matrix,
        custom_intra_matrix,
        custom_non_intra_matrix,
        tune,
        interlace,
        aq_strength: req.aq_strength.clamp(0.0, 2.0),
        two_pass: req.two_pass,
        trellis: req.trellis,
        intra_vlc,
        adaptive_b_frames: req.adaptive_b_frames,
        adaptive_matrix: req.adaptive_matrix,
        intra_dc_precision: req.intra_dc_precision.min(2),
        scene_change_threshold: req.scene_change_threshold.clamp(0.05, 0.95),
        search_range: req.search_range.clamp(4, 32),
        chapter_frames: req.chapter_frames.clone(),
        zones: req
            .zones
            .iter()
            .map(|&(start_frame, end_frame, bitrate_factor)| RateZone {
                start_frame,
                end_frame,
                bitrate_factor,
            })
            .collect(),
        profile: req.profile,
    };

    let scale_mode = match req.scale_mode.to_ascii_lowercase().as_str() {
        "letterbox" | "pad" => ScaleMode::Letterbox,
        "crop" | "fill" => ScaleMode::Crop,
        _ => ScaleMode::Stretch,
    };
    let target_h = match standard {
        EncStandard::Pal25 => 576,
        EncStandard::Ntsc2997 | EncStandard::NtscFilm23976Pulldown => 480,
    };

    let t0 = Instant::now();
    let mut reader = AutoFrameSource::open_auto(
        input_path,
        720,
        target_h,
        scale_mode,
        req.bt709_to_bt601,
        req.ffmpeg_path.as_deref(),
        req.vspipe_path.as_deref(),
    )
    .map_err(|e| format!("open video input: {e}"))?;
    let out_file = File::create(output_path).map_err(|e| format!("create output: {e}"))?;
    let mut writer = BufWriter::with_capacity(256 * 1024, out_file);

    let encoder = Mpeg2Encoder::new(cfg);
    let stats = if req.filters.is_active() {
        let mut filtered = quark_mpeg2::filters::FilteredFrameSource::new(reader, req.filters);
        encoder.encode_stream(&mut filtered, &mut writer)
    } else {
        encoder.encode_stream(&mut reader, &mut writer)
    }
    .map_err(|e| format!("MPEG-2 encode failed: {e}"))?;
    std::io::Write::flush(&mut writer).map_err(|e| format!("flush output: {e}"))?;
    drop(writer);

    let mut line21_cc_pairs = 0usize;
    let mut final_bytes = stats.total_bytes;
    if let Some(scc_str) = req
        .scc_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let scc_text =
            fs::read_to_string(scc_str).map_err(|e| format!("read .scc `{scc_str}`: {e}"))?;
        let track = quark_es::cc::parse_scc(&scc_text)
            .map_err(|e| format!("parse .scc `{scc_str}`: {e}"))?;
        let raw_m2v = fs::read(output_path).map_err(|e| format!("read encoded .m2v: {e}"))?;
        let injected = quark_es::cc::inject_cc_into_mpeg2(&raw_m2v, &track)
            .map_err(|e| format!("inject Line-21 CC: {e}"))?;
        fs::write(output_path, &injected).map_err(|e| format!("write CC .m2v: {e}"))?;
        line21_cc_pairs = track.field1.len();
        final_bytes = injected.len();
    }

    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let fps = if elapsed_ms > 0.0 {
        f64::from(u32::try_from(stats.frames_encoded).unwrap_or(u32::MAX)) / (elapsed_ms / 1000.0)
    } else {
        0.0
    };

    let mut out = String::new();
    let _ = write!(
        out,
        "{{\"ok\":true,\"outputPath\":\"{}\",\"framesEncoded\":{},\"iFrames\":{},\"pFrames\":{},\"bFrames\":{},\"sceneCuts\":{},\"totalBytes\":{},\"avgBitrateMbps\":{:.3},\"peak1sBitrateMbps\":{:.3},\"minVbvBits\":{},\"maxVbvBits\":{},\"vbvUnderflows\":{},\"vbvReencodes\":{},\"avgQScale\":{:.3},\"avgPsnrY\":{:.3},\"elapsedMs\":{:.1},\"fps\":{:.2},\"line21CcPairs\":{}",
        json_escape(&req.output_path),
        stats.frames_encoded,
        stats.i_frames,
        stats.p_frames,
        stats.b_frames,
        stats.scene_cuts,
        final_bytes,
        f64::from(stats.avg_bitrate_bps) / 1_000_000.0,
        f64::from(stats.peak_1s_bitrate_bps) / 1_000_000.0,
        stats.min_vbv_bits,
        stats.max_vbv_bits,
        stats.vbv_underflows,
        stats.vbv_reencodes,
        stats.avg_q_scale,
        stats.avg_psnr_y,
        elapsed_ms,
        fps,
        line21_cc_pairs
    );
    if let Some(p) = &stats.profile {
        let _ = write!(
            out,
            ",\"profile\":{{\"pass1WallMs\":{:.1},\"pass2WallMs\":{:.1},\"ioReadWallMs\":{:.1},\"vbvReencodeWallMs\":{:.1},\"autovlcWallMs\":{:.1},\"meCpuMs\":{:.1},\"mcFetchCpuMs\":{:.1},\"quantDctCpuMs\":{:.1},\"trellisCpuMs\":{:.1},\"rdoCpuMs\":{:.1},\"vlcWriteCpuMs\":{:.1}}}",
            p.pass1_wall_ms,
            p.pass2_wall_ms,
            p.io_read_wall_ms,
            p.vbv_reencode_wall_ms,
            p.autovlc_wall_ms,
            p.me_cpu_ms,
            p.mc_fetch_cpu_ms,
            p.quant_dct_cpu_ms,
            p.trellis_cpu_ms,
            p.rdo_cpu_ms,
            p.vlc_write_cpu_ms
        );
    }
    out.push('}');
    Ok(out)
}

/// Losslessly injects a `.scc` EIA-608 Closed Caption file into an existing `.m2v` file.
pub fn inject_line21_cc_json(
    m2v_path: &Path,
    scc_path: &Path,
    out_path: &Path,
) -> Result<String, String> {
    let m2v = fs::read(m2v_path).map_err(|e| format!("read {}: {e}", m2v_path.display()))?;
    let scc =
        fs::read_to_string(scc_path).map_err(|e| format!("read {}: {e}", scc_path.display()))?;
    let track = quark_es::cc::parse_scc(&scc).map_err(|e| format!("parse .scc: {e}"))?;
    let injected = quark_es::cc::inject_cc_into_mpeg2(&m2v, &track)
        .map_err(|e| format!("inject Line-21 CC: {e}"))?;
    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| format!("create output dir: {e}"))?;
    }
    fs::write(out_path, &injected).map_err(|e| format!("write {}: {e}", out_path.display()))?;
    Ok(format!(
        "{{\"ok\":true,\"outputPath\":\"{}\",\"captionPairs\":{},\"totalBytes\":{}}}",
        json_escape(&out_path.to_string_lossy()),
        track.field1.len(),
        injected.len()
    ))
}

/// Extracts DVD-Video Line-21 Closed Captions from an `.m2v` file into a `.scc` file.
pub fn extract_line21_cc_json(m2v_path: &Path, out_scc_path: &Path) -> Result<String, String> {
    let m2v = fs::read(m2v_path).map_err(|e| format!("read {}: {e}", m2v_path.display()))?;
    let (f1, f2) = quark_es::cc::detect_mpeg2_line21_cc(&m2v);
    let scc = quark_es::cc::extract_scc_from_mpeg2(&m2v);
    if let Some(parent) = out_scc_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| format!("create output dir: {e}"))?;
    }
    fs::write(out_scc_path, &scc).map_err(|e| format!("write {}: {e}", out_scc_path.display()))?;
    Ok(format!(
        "{{\"ok\":true,\"outputPath\":\"{}\",\"field1\":{f1},\"field2\":{f2},\"totalBytes\":{}}}",
        json_escape(&out_scc_path.to_string_lossy()),
        scc.len()
    ))
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}
