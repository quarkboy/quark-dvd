//! Disc verification, inspection, project building, and DVD-9 layer-break planning.

use std::fmt::Write as _;
use std::path::Path;

use quark_fs::DiscSource;
use quark_json::{Fixed, JsonWriter};
use quark_spec::ifo::{VmgIfo, VtsIfo};
use quark_spec::types::AudioCodingMode;
use quark_verify::{RULES, Severity, verify_video_ts};

use crate::util::DVD5_MAX_SECTORS;

/// Runs `quark-verify` on a `VIDEO_TS` directory or `.iso`/`.img` and returns a JSON diagnostic payload.
pub fn verify_disc_json(path: &Path) -> String {
    verify_disc_json_mode(path, false)
}

pub(crate) fn verify_disc_json_mode(path: &Path, deep: bool) -> String {
    let iso = path.is_file()
        && path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("iso") || s.eq_ignore_ascii_case("img"));
    let report = if iso {
        quark_verify::verify_iso_image_mode(path, deep)
    } else {
        verify_video_ts(path)
    };
    let coverage = if iso && !deep {
        "ISO structure and cell starts"
    } else if iso {
        "ISO structure and full VOB scan"
    } else {
        "VIDEO_TS structure and full VOB scan"
    };
    let mut w = JsonWriter::new();
    w.object(|o| {
        o.field("coverage", coverage);
        o.field("ok", report.is_ok());
        o.field("errors", report.error_count());
        o.field("warnings", report.warning_count());
        o.field_array("diagnostics", |a| {
            for d in &report.diagnostics {
                let sev = match d.severity {
                    Severity::Info => "info",
                    Severity::Warning => "warning",
                    Severity::Error => "error",
                };
                a.elem_object(|do_| {
                    do_.field("severity", sev);
                    do_.field("code", d.code);
                    do_.field("location", d.location.as_str());
                    do_.field("message", d.message.as_str());
                });
            }
        });
        let pa = &report.pstd_analysis;
        o.field_object("pstdAnalysis", |po| {
            po.field("totalPacks", pa.total_packs);
            po.field("peakMuxMbps", Fixed(pa.peak_mux_mbps, 3));
            po.field("peakVideoMbps", Fixed(pa.peak_video_mbps, 3));
            po.field("peakVideoBufBytes", pa.peak_video_buf_bytes);
            po.field("peakAudioBufBytes", pa.peak_audio_buf_bytes);
            po.field("peakSpuBufBytes", pa.peak_spu_buf_bytes);
            po.field("underflowCount", pa.underflow_count);
            po.field("overflowCount", pa.overflow_count);
            let samples = |sa: &mut quark_json::ArrayWriter<'_>,
                           points: &[quark_verify::PstdTelemetryPoint]| {
                for s in points {
                    sa.elem_object(|so| {
                        so.field("timeSec", Fixed(s.time_sec, 3));
                        so.field("muxMbps", Fixed(s.mux_mbps, 3));
                        so.field("videoMbps", Fixed(s.video_mbps, 3));
                        so.field("videoBufPct", Fixed(s.video_buf_pct, 2));
                        so.field("audioBufPct", Fixed(s.audio_buf_pct, 2));
                        so.field("spuBufPct", Fixed(s.spu_buf_pct, 2));
                    });
                }
            };
            po.field_array("samples", |sa| samples(sa, &pa.samples));
            po.field_array("timelines", |a| {
                for t in &pa.timelines {
                    a.elem_object(|o| {
                        o.field("label", t.label.as_str());
                        o.field("packs", t.packs);
                        o.field_array("samples", |sa| samples(sa, &t.samples));
                    });
                }
            });
        });
    });
    w.finish()
}

/// Returns the static verification rule catalog for Studio filtering & documentation.
pub fn list_verify_rules_json() -> String {
    let mut w = JsonWriter::new();
    w.object(|o| {
        o.field_array("rules", |a| {
            for r in RULES {
                let sev = match r.severity {
                    Severity::Info => "info",
                    Severity::Warning => "warning",
                    Severity::Error => "error",
                };
                a.elem_object(|ro| {
                    ro.field("code", r.code);
                    ro.field("severity", sev);
                    ro.field("category", r.category.as_str());
                    ro.field("title", r.title);
                    ro.field("specRef", r.spec_ref);
                });
            }
        });
    });
    w.finish()
}

/// Inspects a `VIDEO_TS` directory or `.iso`/`.img` disc image and returns structured JSON.
pub fn inspect_disc_json(path: &Path) -> Result<String, String> {
    let mut src = DiscSource::open(path).map_err(|e| e.to_string())?;
    let vmg = src.read_vmg_ifo()?;
    let mut vts_list = Vec::with_capacity(usize::from(vmg.nr_of_title_sets));
    for vts_nr in 1..=vmg.nr_of_title_sets {
        vts_list.push(src.read_vts_ifo(vts_nr).ok());
    }
    Ok(format_disc_inspect_json(&vmg, &vts_list))
}

fn format_disc_inspect_json(vmg: &VmgIfo, vts_list: &[Option<VtsIfo>]) -> String {
    let provider = String::from_utf8_lossy(&vmg.provider_id).trim().to_string();
    let spec_ver = format!("0x{:04X}", vmg.spec_version);
    let mut w = JsonWriter::new();
    w.object(|o| {
        o.field("specVersion", spec_ver.as_str());
        o.field("provider", provider.as_str());
        o.field("vtsCount", vmg.nr_of_title_sets);
        o.field_array("titles", |a| {
            for (i, t) in vmg.titles.iter().enumerate() {
                a.elem_object(|to| {
                    to.field("index", i + 1);
                    to.field("vts", t.vts_nr);
                    to.field("vtsTitle", t.vts_title_nr);
                    to.field("chapters", t.nr_of_ptts);
                    to.field("angles", t.nr_of_angles);
                    to.field("startSector", t.vts_start_sector);
                });
            }
        });
        o.field_array("vts", |a| {
            for (idx, vts_opt) in vts_list.iter().enumerate() {
                let vts_nr = idx + 1;
                a.elem_object(|vo| {
                    vo.field("vts", vts_nr);
                    if let Some(vts) = vts_opt {
                        let std_s = format!("{:?}", vts.vts_video_attr.standard);
                        let asp_s = format!("{:?}", vts.vts_video_attr.aspect_ratio);
                        vo.field("standard", std_s.as_str());
                        vo.field("aspect", asp_s.as_str());
                        vo.field("audioStreams", vts.vts_audio_attrs.len());
                        vo.field("subpStreams", vts.vts_subp_attrs.len());
                        vo.field("pgcCount", vts.pgcit.entries.len());
                        vo.field("vobuCount", vts.vts_vobu_admap.vobu_start_sectors.len());
                    } else {
                        vo.field("error", "unreadable");
                    }
                });
            }
        });
    });
    w.finish()
}

pub(crate) fn preflight_project_json(
    project: &quark_project::QuarkProject,
    cache: &mut crate::track_preflight::MediaCache,
    reference: Option<&Path>,
    document: Option<&Path>,
) -> String {
    let (revision, stream_bytes) = crate::build_record::revision(project);
    let mut findings = quark_project::preflight::check_project(project, reference, document);
    let tracks = crate::track_preflight::check(project, cache, &mut findings);
    let mut w = JsonWriter::new();
    w.object(|o| {
        o.field("revision", revision.as_str());
        o.field("streamBytes", stream_bytes);
        o.field_array("durations", |a| {
            for t in tracks.durations {
                a.elem_object(|o| {
                    o.field("title", t.title);
                    o.field("track", t.label);
                    #[allow(clippy::cast_precision_loss)]
                    o.field("picture", Fixed(t.picture as f64 / 90000.0, 3));
                    #[allow(clippy::cast_precision_loss)]
                    o.field("sound", Fixed(t.sound as f64 / 90000.0, 3));
                });
            }
        });
        o.field_array("audioConflicts", |a| {
            for ((vts, slot), assigned) in tracks.conflicts {
                a.elem_object(|o| {
                    o.field("vts", vts);
                    o.field("slot", slot);
                    o.field_array("tracks", |a| {
                        for t in assigned {
                            a.elem_object(|o| {
                                o.field("id", t.title.id.as_str());
                                o.field("index", t.index);
                                o.field(
                                    "language",
                                    t.title.audio_tracks[t.index].language.as_str(),
                                );
                                let codec = match t.attr.coding_mode {
                                    AudioCodingMode::Ac3 => "AC-3",
                                    AudioCodingMode::Mpeg1 => "MPEG audio",
                                    AudioCodingMode::Mpeg2Ext => "MPEG-2 audio",
                                    AudioCodingMode::Lpcm => "LPCM",
                                    AudioCodingMode::Dts => "DTS",
                                    AudioCodingMode::Unknown(_) => "Unknown audio",
                                };
                                let mut format =
                                    format!("{codec} · {} kHz", t.attr.sample_rate_khz);
                                if t.attr.coding_mode == AudioCodingMode::Lpcm
                                    && let Some(bits) =
                                        [16, 20, 24].get(t.attr.quantization as usize)
                                {
                                    let _ = write!(format, " · {bits}-bit");
                                }
                                o.field("format", format.as_str());
                            });
                        }
                    });
                });
            }
        });
        o.field_array("findings", |a| {
            for f in &findings {
                a.elem_object(|row| {
                    row.field("severity", f.severity);
                    row.field("object", f.object);
                    row.field("id", f.id.as_str());
                    row.field("field", f.field);
                    row.field("button", f.button.map(u64::from));
                    row.field("path", f.path.as_deref());
                    row.field("message", f.message.as_str());
                });
            }
        });
    });
    w.finish()
}

/// Builds a complete DVD-Video disc from a `.quark.json` v2 project payload.
pub fn build_project_json(project_json: &str) -> Result<String, String> {
    let project = quark_project::QuarkProject::from_json_str(project_json)?;
    build_parsed_project_json(&project, |_| true)
}

pub(crate) fn build_parsed_project_json(
    project: &quark_project::QuarkProject,
    progress: impl FnMut(quark_project::BuildStep<'_>) -> bool,
) -> Result<String, String> {
    let (revision, _) = crate::build_record::revision(project);
    let res = quark_project::build_project_with_progress(project, None, None, progress)?;
    let iso = res.iso_path.as_deref().map(Path::new);
    let (folder_stamp, iso_stamp) =
        crate::build_record::output_stamps(Path::new(&res.video_ts_dir), iso);
    let iso_bytes = iso.and_then(|p| p.metadata().ok()).map(|m| m.len());
    let mut w = JsonWriter::new();
    w.object(|o| {
        o.field("revision", revision.as_str());
        o.field("folderStamp", folder_stamp.as_deref());
        o.field("isoStamp", iso_stamp.as_deref());
        o.field("isoBytes", iso_bytes);
        o.field("ok", res.verification.is_ok());
        o.field("volumeId", res.volume_id.as_str());
        o.field("videoTsDir", res.video_ts_dir.as_str());
        o.field("isoPath", res.iso_path.as_deref());
        o.field("totalSectors", res.total_sectors);
        o.field("verifyErrors", res.verification.error_count());
        o.field("verifyWarnings", res.verification.warning_count());
        o.field("files", &res.files);
    });
    Ok(w.finish())
}

/// Computes DVD-9 Dual-Layer 16-sector ECC-aligned Layer Break candidates for a disc (`VIDEO_TS` or `.iso`).
pub fn plan_layer_break_json(disc_path: &Path) -> Result<String, String> {
    let mut src = DiscSource::open(disc_path).map_err(|e| e.to_string())?;
    let vmg = src.read_vmg_ifo()?;
    let mut vts_list = Vec::with_capacity(usize::from(vmg.nr_of_title_sets));
    for vts_nr in 1..=vmg.nr_of_title_sets {
        vts_list.push(src.read_vts_ifo(vts_nr)?);
    }

    let iso_reader = src.iso_reader();
    let mut cell_lbas: Vec<u32> = Vec::new();
    let mut label_by_lba: Vec<(u32, String)> = Vec::new();
    let mut total_sectors = iso_reader.map_or(0, |r| r.total_sectors);

    for (idx, vts) in vts_list.iter().enumerate() {
        let vts_nr = idx + 1;
        if let Some(ifo_lba) = iso_reader.and_then(|r| {
            r.find_file(&format!("VTS_{vts_nr:02}_0.IFO"))
                .map(|f| f.lba)
        }) {
            cell_lbas.push(ifo_lba);
            label_by_lba.push((ifo_lba, format!("VTS_{vts_nr:02} Start (IFO boundary)")));
        }
        let vobs_base = iso_reader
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
    let mut w = JsonWriter::new();
    w.object(|o| {
        o.field("totalSectors", total_sectors);
        o.field("isDvd9", total_sectors > DVD5_MAX_SECTORS);
        o.field_array("plans", |a| {
            for p in &plans {
                let label = label_by_lba
                    .iter()
                    .find(|(lba, _)| *lba == p.original_cell_lba)
                    .map_or("Cell", |(_, l)| l.as_str());
                a.elem_object(|po| {
                    po.field("label", label);
                    po.field("l0Sectors", p.layer0_sectors);
                    po.field("l1Sectors", p.layer1_sectors);
                    po.field("preGapPadSectors", p.alignment_pad_sectors);
                    po.field("eccAligned", p.layer0_sectors.is_multiple_of(16));
                });
            }
        });
    });
    Ok(w.finish())
}

/// Export a DDP 2.00 replication master (and optional `.mds` layer-break descriptor) from an `.iso`.
pub fn export_ddp_json(
    iso_path: &Path,
    output_dir: &Path,
    volume_id: &str,
    track_path: &str,
    layer0_sectors: u32,
    mds_path: Option<&Path>,
) -> Result<String, String> {
    let iso_bytes =
        std::fs::read(iso_path).map_err(|e| format!("read ISO {}: {e}", iso_path.display()))?;
    if iso_bytes.is_empty() || !iso_bytes.len().is_multiple_of(2048) {
        return Err("ISO image size must be a non-zero multiple of 2048 bytes".into());
    }
    let total_sectors = (iso_bytes.len() / 2048) as u32;
    let l0 = if layer0_sectors == 0 {
        total_sectors
    } else {
        layer0_sectors
    };
    if l0 > total_sectors {
        return Err(format!(
            "layer0_sectors ({l0}) exceeds ISO total sectors ({total_sectors})"
        ));
    }
    let l1 = total_sectors - l0;
    let tp = if track_path.eq_ignore_ascii_case("ptp") {
        quark_fs::layer_break::TrackPath::Ptp
    } else {
        quark_fs::layer_break::TrackPath::Otp
    };
    let cfg = quark_fs::ddp::DdpMasterConfig {
        volume_id: if volume_id.trim().is_empty() {
            "QUARK_DVD".to_string()
        } else {
            volume_id.trim().to_string()
        },
        track_path: tp,
        layer0_sectors: l0,
        layer1_sectors: l1,
    };
    quark_fs::ddp::export_ddp_2_00(&iso_bytes, &cfg, output_dir)
        .map_err(|e| format!("DDP 2.00 export failed: {e}"))?;

    let mut mds_written = String::new();
    if let Some(mp) = mds_path
        && !mp.as_os_str().is_empty()
    {
        let mds = quark_fs::ddp::MdsLayerBreakDescriptor {
            layer_break_lba: l0,
            total_sectors,
            track_path: tp,
        };
        quark_fs::ddp::export_mds_descriptor(mds, mp)
            .map_err(|e| format!("write MDS {}: {e}", mp.display()))?;
        mds_written = mp.to_string_lossy().to_string();
    }

    let mut w = JsonWriter::new();
    w.object(|o| {
        o.field("outputDir", output_dir.to_string_lossy().as_ref());
        o.field("totalSectors", total_sectors);
        o.field("layer0Sectors", l0);
        o.field("layer1Sectors", l1);
        o.field(
            "trackPath",
            if tp == quark_fs::layer_break::TrackPath::Ptp {
                "ptp"
            } else {
                "otp"
            },
        );
        o.field("mdsPath", mds_written.as_str());
    });
    Ok(w.finish())
}

/// Mux 2..=9 elementary `.m2v` angle streams into a DVD-compliant interleaved (ILVU) VOB.
pub fn mux_angles_json(
    angle_paths: &[std::path::PathBuf],
    out_path: &Path,
) -> Result<String, String> {
    if !(2..=9).contains(&angle_paths.len()) {
        return Err("Multi-angle ILVU requires between 2 and 9 .m2v angle streams".into());
    }
    let mut loaded: Vec<(Vec<u8>, quark_es::mpeg2::Mpeg2VideoInfo)> = Vec::new();
    for p in angle_paths {
        let bytes = std::fs::read(p).map_err(|e| format!("read {}: {e}", p.display()))?;
        let info = quark_es::mpeg2::analyze_mpeg2_video(&bytes)
            .map_err(|e| format!("analyze {}: {e}", p.display()))?;
        loaded.push((bytes, info));
    }
    let specs: Vec<quark_mux::ilvu::AngleStreamSpec<'_>> = loaded
        .iter()
        .enumerate()
        .map(|(idx, (bytes, info))| quark_mux::ilvu::AngleStreamSpec {
            angle_nr: (idx + 1) as u8,
            video_data: bytes,
            video_info: info.clone(),
        })
        .collect();
    let out = quark_mux::ilvu::mux_multi_angle_vob(&specs)
        .map_err(|e| format!("mux multi-angle ILVU: {e}"))?;
    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| format!("create output dir: {e}"))?;
    }
    std::fs::write(out_path, &out.vob_bytes)
        .map_err(|e| format!("write {}: {e}", out_path.display()))?;

    let mut w = JsonWriter::new();
    w.object(|o| {
        o.field("outputPath", out_path.to_string_lossy().as_ref());
        o.field("angles", specs.len() as u64);
        o.field("sectors", (out.vob_bytes.len() / 2048) as u64);
        o.field("nvPacks", out.vobu_sectors.len() as u64);
        o.field("bytes", out.vob_bytes.len() as u64);
    });
    Ok(w.finish())
}

/// Inject a timed Button-Over-Video (BOV) highlight interval into an existing VOB.
#[allow(clippy::too_many_arguments)]
pub fn inject_bov_json(
    in_vob: &Path,
    out_vob: &Path,
    start_ptm: u32,
    select_end_ptm: Option<u32>,
    end_ptm: u32,
    rect: (u16, u16, u16, u16),
    cmd_src: &str,
) -> Result<String, String> {
    let compiled_cmds = quark_vm::script::compile_script(cmd_src, quark_vm::VmDomain::VtsTitle)
        .map_err(|e| format!("compile BOV command `{cmd_src}`: {e}"))?;
    let cmd = compiled_cmds.into_iter().next().unwrap_or_default();
    let sel_end = select_end_ptm.unwrap_or(end_ptm);
    let hli = quark_spec::vob::Hli {
        gi: quark_spec::vob::HliGi {
            hli_ss: 1,
            hli_s_ptm: start_ptm,
            hli_e_ptm: end_ptm,
            btn_se_e_ptm: sel_end,
            btn_md_groups: 1,
            btn_group_types: [1, 0, 0],
            btn_offset: 0,
            nr_of_buttons: 1,
            nr_of_numeric_buttons: 1,
            forced_selected_btn: 1,
            forced_activated_btn: 0,
        },
        color_schemes: [(0x2130_FF00, 0x5120_FF00), (0, 0), (0, 0)],
        buttons: vec![quark_spec::vob::ButtonInfo {
            color_scheme: 1,
            x_start: rect.0,
            y_start: rect.1,
            x_end: rect.2,
            y_end: rect.3,
            auto_action: false,
            up: 1,
            down: 1,
            left: 1,
            right: 1,
            command: cmd,
        }],
    };
    let track = quark_mux::bov::BovTrack {
        intervals: vec![quark_mux::bov::BovInterval {
            start_ptm,
            select_end_ptm: sel_end,
            end_ptm,
            hli,
            spu_stream_idx: 0,
            spu_packet: Vec::new(),
        }],
    };
    let mut vob_bytes =
        std::fs::read(in_vob).map_err(|e| format!("read {}: {e}", in_vob.display()))?;
    let patched = quark_mux::bov::inject_bov_into_vob(&mut vob_bytes, &track)
        .map_err(|e| format!("inject BOV: {e}"))?;
    if let Some(parent) = out_vob.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| format!("create output dir: {e}"))?;
    }
    std::fs::write(out_vob, &vob_bytes).map_err(|e| format!("write {}: {e}", out_vob.display()))?;

    let mut w = JsonWriter::new();
    w.object(|o| {
        o.field("outputPath", out_vob.to_string_lossy().as_ref());
        o.field("patchedNvPacks", patched as u64);
        o.field("startPtm", start_ptm);
        o.field("endPtm", end_ptm);
    });
    Ok(w.finish())
}

/// Validate a 48/96 kHz 16/20/24-bit PCM WAVE file for DVD-Video LPCM compliance and copy/export it.
pub fn prepare_lpcm_wav_json(input_path: &Path, output_path: &Path) -> Result<String, String> {
    let bytes =
        std::fs::read(input_path).map_err(|e| format!("read {}: {e}", input_path.display()))?;
    let info = quark_es::audio::analyze_wav_lpcm(&bytes)
        .map_err(|e| format!("WAV is not DVD-Video LPCM compliant: {e}"))?;
    if input_path != output_path {
        if let Some(parent) = output_path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|e| format!("create output dir: {e}"))?;
        }
        std::fs::write(output_path, &bytes)
            .map_err(|e| format!("write {}: {e}", output_path.display()))?;
    }
    let mut w = JsonWriter::new();
    w.object(|o| {
        o.field("outputPath", output_path.to_string_lossy().as_ref());
        o.field("channels", u64::from(info.channels));
        o.field("sampleRateHz", u64::from(info.sample_rate_hz));
        o.field("bitrateKbps", u64::from(info.bitrate_kbps));
        o.field("bytes", bytes.len() as u64);
    });
    Ok(w.finish())
}
