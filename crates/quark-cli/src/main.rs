//! `quark` CLI — encode MPEG-2 video and AC-3/MP2 audio, mux/demux VOBs, inject Line-21 CC,
//! build DVD-Video projects, master UDF 1.02/ISO 9660 images & DDP, inspect, verify, and simulate.

mod args;

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use quark_es::audio::analyze_audio_auto;
use quark_es::mpeg2::analyze_mpeg2_video;
use quark_es::spu::{parse_sup_stream, write_sup_stream};
use quark_fixtures::write_synthetic_disc;
use quark_fs::reader::IsoReader;
use quark_fs::write_directory_iso;
use quark_ifo::celltimes::{map_frames_to_chapter_gops, parse_cell_times};
use quark_ifo::fix_sectors::fix_vts_sectors;
use quark_mux::demux::demux_vob;
use quark_mux::{DEFAULT_INITIAL_PTM, MuxAudioTrack, MuxJob, MuxSpuEvent, mux_vob};
use quark_project::{QuarkProject, build_project};
use quark_spec::ifo::{PgciUt, Pgcit, VmgIfo, VtsIfo};
use quark_spec::pgc::Pgc;
use quark_spec::types::{PuoMask, VideoStandard};
use quark_spec::vob::NavPack;
use quark_spec::{DVD_VMG_ID, DVD_VTS_ID, SECTOR_SIZE};
use quark_verify::verify_video_ts;
use quark_vm::decompile::decompile_to_qvm;
use quark_vm::sim::{DiscImage, VmSimulator};

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        print_usage();
        return ExitCode::SUCCESS;
    }

    match args[0].as_str() {
        "inspect" => {
            let Some(target) = args.get(1) else {
                eprintln!("error: missing path for `inspect`");
                print_usage();
                return ExitCode::FAILURE;
            };
            cmd_inspect(Path::new(target))
        }
        "verify" => cmd_verify(&args[1..]),
        "probe" => {
            let Some(target) = args.get(1) else {
                eprintln!("error: missing elementary stream path for `probe`");
                print_usage();
                return ExitCode::FAILURE;
            };
            cmd_probe(Path::new(target))
        }
        "mux" => cmd_mux(&args[1..]),
        "demux" => cmd_demux(&args[1..]),
        "fix-sectors" => {
            let Some(target) = args.get(1) else {
                eprintln!("error: missing VIDEO_TS path for `fix-sectors`");
                print_usage();
                return ExitCode::FAILURE;
            };
            cmd_fix_sectors(Path::new(target))
        }
        "vm-sim" => {
            let Some(target) = args.get(1) else {
                eprintln!("error: missing VIDEO_TS path for `vm-sim`");
                print_usage();
                return ExitCode::FAILURE;
            };
            cmd_vm_sim(Path::new(target))
        }
        "build" => cmd_build(&args[1..]),
        "decompile" => {
            let Some(target) = args.get(1) else {
                eprintln!("error: missing VIDEO_TS or .iso path for `decompile`");
                print_usage();
                return ExitCode::FAILURE;
            };
            cmd_decompile(Path::new(target))
        }
        "build-iso" => cmd_build_iso(&args[1..]),
        "chapters" => cmd_chapters(&args[1..]),
        "encode-spu" => cmd_encode_spu(&args[1..]),
        "inject-bov" => cmd_inject_bov(&args[1..]),
        "mux-angles" => cmd_mux_angles(&args[1..]),
        "export-ddp" => cmd_export_ddp(&args[1..]),
        "encode-audio" => cmd_encode_audio(&args[1..]),
        "encode-video" => cmd_encode_video(&args[1..]),
        "decode-video" => cmd_decode_video(&args[1..]),
        "inject-cc" => cmd_inject_cc(&args[1..]),
        "extract-cc" => cmd_extract_cc(&args[1..]),
        "gen-fixture" => {
            let Some(target) = args.get(1) else {
                eprintln!("error: missing output directory for `gen-fixture`");
                print_usage();
                return ExitCode::FAILURE;
            };
            let mut standard = VideoStandard::Ntsc;
            let mut i = 2;
            while i < args.len() {
                if args[i] == "--standard"
                    && let Some(val) = args.get(i + 1)
                {
                    standard = match val.to_ascii_lowercase().as_str() {
                        "ntsc" => VideoStandard::Ntsc,
                        "pal" => VideoStandard::Pal,
                        other => {
                            eprintln!(
                                "error: unknown standard `{other}` (expected `ntsc` or `pal`)"
                            );
                            return ExitCode::FAILURE;
                        }
                    };
                    i += 2;
                    continue;
                }
                i += 1;
            }
            match write_synthetic_disc(Path::new(target), standard) {
                Ok(()) => {
                    println!(
                        "Generated synthetic {standard:?} DVD-Video fixture in {}",
                        Path::new(target).join("VIDEO_TS").display()
                    );
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("error: failed to write fixture: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        other => {
            eprintln!("error: unknown subcommand `{other}`");
            print_usage();
            ExitCode::FAILURE
        }
    }
}

fn print_usage() {
    println!(
        "quark-dvd v{}\n\
         \n\
         USAGE:\n\
         \tquark build <PROJECT.quark.json> [-o <OUT_DIR>] [--iso <DISC.ISO>]\n\
         \tquark decompile <VIDEO_TS_DIR | DISC.ISO>\n\
         \tquark inspect <VIDEO_TS_DIR | DISC.ISO | IFO_FILE | VOB_FILE>\n\
         \tquark verify <VIDEO_TS_DIR | DISC.ISO> [--deep] [--json]\n\
         \tquark probe <ES_FILE (.m2v/.m1v/.ac3/.dts/.mp2/.wav)>\n\
         \tquark mux --video <VIDEO.m2v> [--audio <A.ac3>] [--subp <S.sup>] [--chapters <CellTimes.txt>] -o <OUT.VOB>\n\
         \tquark demux <IN.VOB> -o <OUT_DIR>\n\
         \tquark fix-sectors <VIDEO_TS_DIR | DISC_DIR>\n\
         \tquark vm-sim <VIDEO_TS_DIR | DISC.ISO>\n\
         \tquark build-iso <VIDEO_TS_DIR> -o <DISC.ISO> [--volume <NAME>]\n\
         \tquark chapters <VIDEO.m2v> [--celltimes <CellTimes.txt>]\n\
         \tquark encode-spu <INPUT.sst|.son|.png|.bmp> -o <OUT.sup> [--standard ntsc|pal] [--x N] [--y N] [--forced]\n\
         \tquark inject-cc <IN.m2v> --scc <CAPTIONS.scc> -o <OUT.m2v>\n\
         \tquark extract-cc <IN.m2v> -o <OUT.scc>\n\
         \tquark inject-bov <IN.VOB> -o <OUT.VOB> --start <PTM> --end <PTM> [--select-end <PTM>] [--rect x1,y1,x2,y2] [--cmd <QVM>]\n\
         \tquark mux-angles -o <OUT.VOB> <ANGLE1.m2v> <ANGLE2.m2v> [...]\n\
         \tquark export-ddp <DISC.ISO> -o <DDP_DIR> --layer0 <SECTORS> [--otp|--ptp] [--volume <ID>] [--mds <OUT.mds>]\n\
         \tquark encode-audio <INPUT.wav> -o <OUTPUT.ac3|OUTPUT.mp2> [--bitrate <KBPS>]\n\
         \tquark encode-video <IN.y4m> -o <OUT.m2v> [--standard ntsc|pal|film] [--aspect 16:9|4:3] [--bitrate <KBPS>] [--maxrate <KBPS>] [--strict-buffer <RESERVED_KBPS>] [--tune standard|anime|film] [--interlaced tff|bff] [--matrix hcmpeg|default|hc|fox1|avamat6|qlb|anime] [--aq <0..2>] [--gop N] [--gop-mode auto|closed] [--bframes 0..2] [--intravlc auto|b14|b15] [--no-adaptive-b] [--no-trellis] [--psy-trellis <0..2>] [--no-mbtree] [--no-joint-bi-me] [--spectral-cqm] [--chapters <CellTimes.txt>] [--zone <S>-<E>:<F>] [--1pass]\n\
         \tquark decode-video <IN.m2v|.VOB> -o <OUT.y4m> [--frames N]\n\
         \tquark gen-fixture <OUT_DIR> [--standard ntsc|pal]",
        env!("CARGO_PKG_VERSION")
    );
}

fn cmd_build(args: &[String]) -> ExitCode {
    let Some(project_path) = args.first() else {
        eprintln!("error: `build` requires <PROJECT.quark.json>");
        return ExitCode::FAILURE;
    };
    let mut out_dir: Option<PathBuf> = None;
    let mut iso_path: Option<PathBuf> = None;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "-o" | "--output" => {
                out_dir = args.get(i + 1).map(PathBuf::from);
                i += 2;
            }
            "--iso" => {
                iso_path = args.get(i + 1).map(PathBuf::from);
                i += 2;
            }
            other => {
                eprintln!("error: unknown option `{other}`");
                return ExitCode::FAILURE;
            }
        }
    }

    let mut project = match QuarkProject::load(Path::new(project_path)) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("error: failed to load project {project_path}: {e}");
            return ExitCode::FAILURE;
        }
    };
    project.resolve_paths(
        Path::new(project_path)
            .parent()
            .unwrap_or_else(|| Path::new(".")),
    );
    match build_project(&project, out_dir.as_deref(), iso_path.as_deref()) {
        Ok(res) => {
            println!(
                "Built `{}` -> {} ({} sectors, {} file(s))",
                res.volume_id,
                res.video_ts_dir,
                res.total_sectors,
                res.files.len()
            );
            if let Some(iso) = &res.iso_path {
                println!("Mastered UDF 1.02 / ISO 9660 image -> {iso}");
            }
            for diag in &res.verification.diagnostics {
                println!("  {diag}");
            }
            println!(
                "Verification: {} error(s), {} warning(s).",
                res.verification.error_count(),
                res.verification.warning_count()
            );
            if res.verification.is_ok() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(e) => {
            eprintln!("error: build failed: {e}");
            ExitCode::FAILURE
        }
    }
}

fn cmd_decompile(path: &Path) -> ExitCode {
    let disc = if path.is_file()
        && path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("iso") || e.eq_ignore_ascii_case("img"))
    {
        match load_disc_image_from_iso(path) {
            Ok(d) => d,
            Err(e) => {
                eprintln!("error: failed to load ISO {}: {e}", path.display());
                return ExitCode::FAILURE;
            }
        }
    } else {
        match DiscImage::load(path) {
            Ok(d) => d,
            Err(e) => {
                eprintln!("error: failed to load disc {}: {e}", path.display());
                return ExitCode::FAILURE;
            }
        }
    };

    println!(
        "{}",
        decompile_to_qvm(
            &disc.vmg.first_play_pgc.commands.pre_commands,
            Some("FP_PGC (First-Play)")
        )
    );
    if let Some(ut) = &disc.vmg.vmgm_pgci_ut
        && let Some(lu) = ut.units.first()
    {
        for (i, e) in lu.pgcit.entries.iter().enumerate() {
            let n = i + 1;
            if !e.pgc.commands.pre_commands.is_empty() {
                println!(
                    "{}",
                    decompile_to_qvm(
                        &e.pgc.commands.pre_commands,
                        Some(&format!("VMGM PGC {n} Pre"))
                    )
                );
            }
            if !e.pgc.commands.post_commands.is_empty() {
                println!(
                    "{}",
                    decompile_to_qvm(
                        &e.pgc.commands.post_commands,
                        Some(&format!("VMGM PGC {n} Post"))
                    )
                );
            }
        }
    }
    for (v_i, vts) in disc.vts_list.iter().enumerate() {
        let vts_nr = v_i + 1;
        if let Some(ut) = &vts.vtsm_pgci_ut
            && let Some(lu) = ut.units.first()
        {
            for (i, e) in lu.pgcit.entries.iter().enumerate() {
                let n = i + 1;
                if !e.pgc.commands.pre_commands.is_empty() {
                    println!(
                        "{}",
                        decompile_to_qvm(
                            &e.pgc.commands.pre_commands,
                            Some(&format!("VTS_{vts_nr:02} VTSM PGC {n} Pre"))
                        )
                    );
                }
                if !e.pgc.commands.post_commands.is_empty() {
                    println!(
                        "{}",
                        decompile_to_qvm(
                            &e.pgc.commands.post_commands,
                            Some(&format!("VTS_{vts_nr:02} VTSM PGC {n} Post"))
                        )
                    );
                }
            }
        }
        for (i, e) in vts.pgcit.entries.iter().enumerate() {
            let n = i + 1;
            if !e.pgc.commands.pre_commands.is_empty() {
                println!(
                    "{}",
                    decompile_to_qvm(
                        &e.pgc.commands.pre_commands,
                        Some(&format!("VTS_{vts_nr:02} Title PGC {n} Pre"))
                    )
                );
            }
            if !e.pgc.commands.post_commands.is_empty() {
                println!(
                    "{}",
                    decompile_to_qvm(
                        &e.pgc.commands.post_commands,
                        Some(&format!("VTS_{vts_nr:02} Title PGC {n} Post"))
                    )
                );
            }
        }
    }
    ExitCode::SUCCESS
}

fn cmd_probe(path: &Path) -> ExitCode {
    let Ok(bytes) = fs::read(path) else {
        eprintln!("error: failed to read {}", path.display());
        return ExitCode::FAILURE;
    };
    if let Ok(vid) = analyze_mpeg2_video(&bytes) {
        println!("Elementary Video: {}", path.display());
        println!(
            "  Format     : {} {:?} {}x{} {:?}",
            if vid.is_mpeg2 { "MPEG-2" } else { "MPEG-1" },
            vid.standard,
            vid.width,
            vid.height,
            vid.aspect_ratio
        );
        println!(
            "  Bitrate    : {} kbps (VBV {} units)",
            vid.bitrate_bps / 1000,
            vid.vbv_buffer_units
        );
        println!(
            "  Structure  : {} GOP(s), {} frame(s), {}.{:02}s",
            vid.gops.len(),
            vid.total_frames,
            vid.total_duration_ticks / 90_000,
            (vid.total_duration_ticks % 90_000) / 900
        );
        if vid.line21_cc_field1 || vid.line21_cc_field2 {
            println!(
                "  Line-21 CC : Field1={} Field2={}",
                vid.line21_cc_field1, vid.line21_cc_field2
            );
        }
        for issue in &vid.issues {
            println!("  {issue}");
        }
        println!(
            "  DVD-Video  : {}",
            if vid.is_dvd_compliant() {
                "COMPLIANT"
            } else {
                "NON-COMPLIANT"
            }
        );
        return if vid.is_dvd_compliant() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }

    if let Ok(aud) = analyze_audio_auto(&bytes) {
        println!("Elementary Audio: {}", path.display());
        println!(
            "  Format     : {:?} {} Hz, {} ch, {} kbps ({}-bit)",
            aud.coding_mode,
            aud.sample_rate_hz,
            aud.channels,
            aud.bitrate_kbps,
            aud.bits_per_sample
        );
        println!(
            "  Frames     : {} frame(s), {}.{:02}s",
            aud.frames.len(),
            aud.total_duration_ticks / 90_000,
            (aud.total_duration_ticks % 90_000) / 900
        );
        for issue in &aud.issues {
            println!("  {issue}");
        }
        println!(
            "  DVD-Video  : {}",
            if aud.is_dvd_compliant() {
                "COMPLIANT"
            } else {
                "NON-COMPLIANT"
            }
        );
        return if aud.is_dvd_compliant() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }

    eprintln!(
        "error: could not parse {} as MPEG-1/2 video or AC-3/MP2/WAV audio",
        path.display()
    );
    ExitCode::FAILURE
}

fn cmd_mux(args: &[String]) -> ExitCode {
    let mut video_path: Option<PathBuf> = None;
    let mut audio_paths: Vec<PathBuf> = Vec::new();
    let mut subp_paths: Vec<PathBuf> = Vec::new();
    let mut chapters_path: Option<PathBuf> = None;
    let mut out_path: Option<PathBuf> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--video" | "-v" => {
                video_path = args.get(i + 1).map(PathBuf::from);
                i += 2;
            }
            "--audio" | "-a" => {
                if let Some(p) = args.get(i + 1) {
                    audio_paths.push(PathBuf::from(p));
                }
                i += 2;
            }
            "--subp" | "-s" => {
                if let Some(p) = args.get(i + 1) {
                    subp_paths.push(PathBuf::from(p));
                }
                i += 2;
            }
            "--chapters" | "-c" => {
                chapters_path = args.get(i + 1).map(PathBuf::from);
                i += 2;
            }
            "--output" | "-o" => {
                out_path = args.get(i + 1).map(PathBuf::from);
                i += 2;
            }
            other => {
                eprintln!("error: unknown option `{other}`");
                return ExitCode::FAILURE;
            }
        }
    }

    let (Some(video_path), Some(out_path)) = (video_path, out_path) else {
        eprintln!("error: `mux` requires --video <file> and -o <out.vob>");
        return ExitCode::FAILURE;
    };

    let Ok(video_data) = fs::read(&video_path) else {
        eprintln!("error: failed to read video {}", video_path.display());
        return ExitCode::FAILURE;
    };
    let video_info = match analyze_mpeg2_video(&video_data) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("error: invalid MPEG-2 video: {e}");
            return ExitCode::FAILURE;
        }
    };

    let cell_start_gops = if let Some(cp) = chapters_path {
        let Ok(txt) = fs::read_to_string(&cp) else {
            eprintln!("error: failed to read chapters {}", cp.display());
            return ExitCode::FAILURE;
        };
        match parse_cell_times(&txt) {
            Ok(frames) => map_frames_to_chapter_gops(&frames, &video_info),
            Err(e) => {
                eprintln!("error: invalid CellTimes.txt: {e}");
                return ExitCode::FAILURE;
            }
        }
    } else {
        vec![0]
    };

    let mut spu_events = Vec::new();
    for (idx, sp) in subp_paths.iter().enumerate() {
        let Ok(buf) = fs::read(sp) else {
            eprintln!("error: failed to read subpicture {}", sp.display());
            return ExitCode::FAILURE;
        };
        match parse_sup_stream(&buf) {
            Ok(events) => {
                for ev in events {
                    spu_events.push(MuxSpuEvent {
                        stream_idx: idx as u8,
                        pts_offset_ticks: ev.pts_90khz,
                        packet: ev.packet,
                    });
                }
            }
            Err(e) => {
                eprintln!("error: invalid .sup {}: {e}", sp.display());
                return ExitCode::FAILURE;
            }
        }
    }

    let mut audio_buffers = Vec::with_capacity(audio_paths.len());
    for ap in &audio_paths {
        let Ok(buf) = fs::read(ap) else {
            eprintln!("error: failed to read audio {}", ap.display());
            return ExitCode::FAILURE;
        };
        let info = match analyze_audio_auto(&buf) {
            Ok(a) => a,
            Err(e) => {
                eprintln!("error: invalid audio {}: {e}", ap.display());
                return ExitCode::FAILURE;
            }
        };
        audio_buffers.push((buf, info));
    }

    let audio_tracks: Vec<MuxAudioTrack<'_>> = audio_buffers
        .iter()
        .map(|(buf, info)| MuxAudioTrack {
            data: buf.as_slice(),
            info: info.clone(),
        })
        .collect();

    let job = MuxJob {
        video_data: &video_data,
        video_info,
        audio_tracks,
        spu_events,
        vob_id: 1,
        cell_start_gops,
        hli: None,
        uop_ctl: PuoMask(0),
        initial_ptm: DEFAULT_INITIAL_PTM,
    };

    match mux_vob(&job) {
        Ok(res) => {
            if let Err(e) = fs::write(&out_path, &res.vob_bytes) {
                eprintln!("error: failed to write {}: {e}", out_path.display());
                return ExitCode::FAILURE;
            }
            println!(
                "Muxed {} ({} sectors, {} VOBU(s), {} cell(s), peak video P-STD {} B, underflows={}, overflows={})",
                out_path.display(),
                res.vob_bytes.len() / SECTOR_SIZE,
                res.vobu_sectors.len(),
                res.cell_entries.len(),
                res.pstd_stats.peak_video_bytes,
                res.pstd_stats.underflow_count,
                res.pstd_stats.overflow_count,
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("error: mux failed: {e}");
            ExitCode::FAILURE
        }
    }
}

fn cmd_demux(args: &[String]) -> ExitCode {
    let Some(in_vob) = args.first() else {
        eprintln!("error: `demux` requires <IN.VOB> -o <OUT_DIR>");
        return ExitCode::FAILURE;
    };
    let mut out_dir: Option<PathBuf> = None;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "-o" | "--output" => {
                out_dir = args.get(i + 1).map(PathBuf::from);
                i += 2;
            }
            other => {
                eprintln!("error: unknown option `{other}`");
                return ExitCode::FAILURE;
            }
        }
    }
    let Some(out_dir) = out_dir else {
        eprintln!("error: missing -o <OUT_DIR>");
        return ExitCode::FAILURE;
    };

    let Ok(bytes) = fs::read(in_vob) else {
        eprintln!("error: failed to read {in_vob}");
        return ExitCode::FAILURE;
    };
    let streams = match demux_vob(&bytes) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("error: demux failed: {e}");
            return ExitCode::FAILURE;
        }
    };
    if let Err(e) = fs::create_dir_all(&out_dir) {
        eprintln!("error: cannot create {}: {e}", out_dir.display());
        return ExitCode::FAILURE;
    }

    if !streams.video_m2v.is_empty() {
        let p = out_dir.join("video.m2v");
        let _ = fs::write(&p, &streams.video_m2v);
        println!(
            "  Wrote {} ({} bytes)",
            p.display(),
            streams.video_m2v.len()
        );
    }
    for (id, data) in &streams.ac3_tracks {
        let p = out_dir.join(format!("audio_{id:02X}.ac3"));
        let _ = fs::write(&p, data);
        println!("  Wrote {} ({} bytes)", p.display(), data.len());
    }
    for (id, data) in &streams.dts_tracks {
        let p = out_dir.join(format!("audio_{id:02X}.dts"));
        let _ = fs::write(&p, data);
        println!("  Wrote {} ({} bytes)", p.display(), data.len());
    }
    for (id, data) in &streams.lpcm_tracks {
        let p = out_dir.join(format!("audio_{id:02X}.lpcm"));
        let _ = fs::write(&p, data);
        println!("  Wrote {} ({} bytes)", p.display(), data.len());
    }
    for (id, data) in &streams.mp2_tracks {
        let p = out_dir.join(format!("audio_{id:02X}.mp2"));
        let _ = fs::write(&p, data);
        println!("  Wrote {} ({} bytes)", p.display(), data.len());
    }
    for (id, events) in &streams.spu_tracks {
        let sup_bytes = write_sup_stream(events);
        let p = out_dir.join(format!("subp_{id:02X}.sup"));
        let _ = fs::write(&p, &sup_bytes);
        println!(
            "  Wrote {} ({} event(s), {} bytes)",
            p.display(),
            events.len(),
            sup_bytes.len()
        );
    }
    println!(
        "Demuxed {} NV_PCK(s) from {in_vob}.",
        streams.nav_pack_count
    );
    ExitCode::SUCCESS
}

fn cmd_fix_sectors(path: &Path) -> ExitCode {
    match fix_vts_sectors(path) {
        Ok(report) => {
            if report.changes.is_empty() && report.files_updated == 0 {
                println!("All VTS/VMG sector pointers and BUPs are already consistent.");
            } else {
                for c in &report.changes {
                    println!("  Fixed: {c}");
                }
                println!(
                    "Updated {} file(s) with {} pointer correction(s).",
                    report.files_updated,
                    report.changes.len()
                );
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("error: fix-sectors failed: {e}");
            ExitCode::FAILURE
        }
    }
}

fn cmd_build_iso(args: &[String]) -> ExitCode {
    let Some(input) = args.first() else {
        eprintln!("error: `build-iso` requires <VIDEO_TS_DIR> -o <DISC.ISO>");
        return ExitCode::FAILURE;
    };
    let mut out_path: Option<PathBuf> = None;
    let mut volume_id = "QUARK_DVD".to_string();
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "-o" | "--output" => {
                out_path = args.get(i + 1).map(PathBuf::from);
                i += 2;
            }
            "--volume" => {
                if let Some(v) = args.get(i + 1) {
                    volume_id.clone_from(v);
                }
                i += 2;
            }
            other => {
                eprintln!("error: unknown option `{other}`");
                return ExitCode::FAILURE;
            }
        }
    }
    let Some(out_path) = out_path else {
        eprintln!("error: missing -o <DISC.ISO>");
        return ExitCode::FAILURE;
    };

    let layout = match write_directory_iso(Path::new(input), &volume_id, 0, &out_path) {
        Ok(layout) => layout,
        Err(e) => {
            eprintln!("error: failed to master {}: {e}", out_path.display());
            return ExitCode::FAILURE;
        }
    };
    println!(
        "Mastered UDF 1.02 / ISO 9660 Bridge image {} ({} sectors, {} bytes, {} VIDEO_TS file(s))",
        out_path.display(),
        layout.total_sectors,
        u64::from(layout.total_sectors) * SECTOR_SIZE as u64,
        layout.file_extents.len()
    );
    ExitCode::SUCCESS
}

fn load_disc_image_from_iso(path: &Path) -> Result<DiscImage, String> {
    let mut iso = IsoReader::open(path).map_err(|e| e.to_string())?;
    let vmg_bytes = iso.read_file("VIDEO_TS.IFO").map_err(|e| e.to_string())?;
    let vmg = VmgIfo::parse(&vmg_bytes).map_err(|e| e.to_string())?;
    let vmgm_hli = vmg.vmgm_c_adt.as_ref().and_then(|c| {
        let mvob = vec!["VIDEO_TS.VOB".to_string()];
        c.cells.iter().find_map(|cell| {
            let sec = iso.read_vob_sector(&mvob, cell.start_sector).ok()?;
            let nav = NavPack::parse(&sec).ok()?;
            (nav.pci.hli.gi.hli_ss == 1 && !nav.pci.hli.button_group(0).is_empty())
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
                let nav = NavPack::parse(&sec).ok()?;
                (nav.pci.hli.gi.hli_ss == 1 && !nav.pci.hli.button_group(0).is_empty())
                    .then_some(nav.pci.hli)
            })
        });
        vts_list.push(vts);
        vtsm_hlis.push(hli);
    }
    Ok(DiscImage {
        vmg,
        vts_list,
        vmgm_hli,
        vtsm_hlis,
    })
}

fn cmd_vm_sim(path: &Path) -> ExitCode {
    let disc = if path.is_file()
        && path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("iso") || e.eq_ignore_ascii_case("img"))
    {
        match load_disc_image_from_iso(path) {
            Ok(d) => d,
            Err(e) => {
                eprintln!("error: failed to load ISO for VM simulation: {e}");
                return ExitCode::FAILURE;
            }
        }
    } else {
        match DiscImage::load(path) {
            Ok(d) => d,
            Err(e) => {
                eprintln!("error: failed to load disc for VM simulation: {e}");
                return ExitCode::FAILURE;
            }
        }
    };
    let mut sim = VmSimulator::new(disc);
    match sim.boot() {
        Ok(status) => {
            for line in &sim.trace {
                println!("{line}");
            }
            println!("VM Status: {status:?}");
            println!(
                "SPRM: ASTN={}, SPSTN={}, AGLN={}, TTN={}, VTS_TTN={}, PGCN={}, HL_BTN={}",
                sim.sprm[1],
                sim.sprm[2],
                sim.sprm[3],
                sim.sprm[4],
                sim.sprm[5],
                sim.sprm[6],
                sim.highlighted_button()
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("error: VM boot failed: {e}");
            ExitCode::FAILURE
        }
    }
}

fn cmd_verify(raw_args: &[String]) -> ExitCode {
    let mut cursor = args::ArgCursor::new(raw_args);
    let mut target: Option<&str> = None;
    let mut json_out = false;
    let mut deep = false;
    while let Some(arg) = cursor.next() {
        match arg {
            "--json" => json_out = true,
            "--deep" => deep = true,
            other if other.starts_with('-') => {
                eprintln!("error: unknown option `{other}` for `verify`");
                return ExitCode::FAILURE;
            }
            path => target = Some(path),
        }
    }
    let Some(target) = target else {
        eprintln!("error: missing path for `verify`");
        print_usage();
        return ExitCode::FAILURE;
    };
    let path = Path::new(target);
    let image = path.is_file()
        && path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("iso") || ext.eq_ignore_ascii_case("img"));
    let report = if image {
        quark_verify::verify_iso_image_mode(path, deep)
    } else {
        verify_video_ts(path)
    };
    if json_out {
        let mut w = quark_json::JsonWriter::new_pretty(2);
        w.object(|o| {
            o.field("mode", if image && !deep { "quick" } else { "deep" });
            o.field("ok", report.is_ok());
            o.field("errors", report.error_count());
            o.field("warnings", report.warning_count());
            o.field_array("diagnostics", |a| {
                for d in &report.diagnostics {
                    let sev = match d.severity {
                        quark_verify::Severity::Info => "info",
                        quark_verify::Severity::Warning => "warning",
                        quark_verify::Severity::Error => "error",
                    };
                    a.elem_object(|do_| {
                        do_.field("severity", sev);
                        do_.field("code", d.code);
                        do_.field("location", d.location.as_str());
                        do_.field("message", d.message.as_str());
                    });
                }
            });
        });
        println!("{}", w.finish());
    } else {
        if image && !deep {
            println!("Quick image verification (use --deep for all MPEG packs).");
        }
        for diag in &report.diagnostics {
            println!("{diag}");
        }
        println!(
            "Verification finished: {} error(s), {} warning(s).",
            report.error_count(),
            report.warning_count()
        );
    }
    if report.is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn cmd_inspect(path: &Path) -> ExitCode {
    if path.is_dir() {
        let dir = if path.join("VIDEO_TS.IFO").exists() {
            path.to_path_buf()
        } else if path.join("VIDEO_TS/VIDEO_TS.IFO").exists() {
            path.join("VIDEO_TS")
        } else {
            eprintln!("error: no VIDEO_TS.IFO found in {}", path.display());
            return ExitCode::FAILURE;
        };
        return inspect_video_ts(&dir);
    }

    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("iso") || e.eq_ignore_ascii_case("img"))
    {
        return inspect_iso(path);
    }

    let Ok(bytes) = fs::read(path) else {
        eprintln!("error: failed to read {}", path.display());
        return ExitCode::FAILURE;
    };
    if bytes.starts_with(DVD_VMG_ID) {
        match VmgIfo::parse(&bytes) {
            Ok(vmg) => {
                print_vmg(&vmg);
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("error: failed to parse VMG IFO: {e}");
                ExitCode::FAILURE
            }
        }
    } else if bytes.starts_with(DVD_VTS_ID) {
        match VtsIfo::parse(&bytes) {
            Ok(vts) => {
                print_vts(0, &vts);
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("error: failed to parse VTS IFO: {e}");
                ExitCode::FAILURE
            }
        }
    } else if bytes.len() >= SECTOR_SIZE && NavPack::is_nav_pack(&bytes[..SECTOR_SIZE]) {
        inspect_vob_bytes(path, &bytes);
        ExitCode::SUCCESS
    } else {
        eprintln!("error: unrecognized DVD-Video file format");
        ExitCode::FAILURE
    }
}

fn inspect_iso(path: &Path) -> ExitCode {
    let mut iso = match IsoReader::open(path) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("error: failed to open ISO {}: {e}", path.display());
            return ExitCode::FAILURE;
        }
    };
    println!("=== ISO IMAGE: {} ===", path.display());
    println!("  Volume ID    : {}", iso.volume_id);
    println!(
        "  Total Sectors: {} ({:.2} GiB)",
        iso.total_sectors,
        (f64::from(iso.total_sectors) * 2048.0) / (1024.0 * 1024.0 * 1024.0)
    );
    println!(
        "  UDF 1.02     : VRS(NSR02)={}, AVDP@256={}",
        iso.has_udf_vrs, iso.has_udf_avdp
    );
    println!("  VIDEO_TS Files ({}):", iso.video_ts_files.len());
    for f in &iso.video_ts_files {
        println!(
            "    {:<16} LBN {:>10}  ({:>10} bytes)",
            f.name, f.lba, f.size
        );
    }
    println!();

    let Ok(vmg_bytes) = iso.read_file("VIDEO_TS.IFO") else {
        eprintln!("error: VIDEO_TS.IFO missing in ISO");
        return ExitCode::FAILURE;
    };
    let vmg = match VmgIfo::parse(&vmg_bytes) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("error: failed to parse VIDEO_TS.IFO: {e}");
            return ExitCode::FAILURE;
        }
    };
    print_vmg(&vmg);

    for vts_nr in 1..=vmg.nr_of_title_sets {
        let name = format!("VTS_{vts_nr:02}_0.IFO");
        if let Ok(bytes) = iso.read_file(&name) {
            match VtsIfo::parse(&bytes) {
                Ok(vts) => print_vts(vts_nr, &vts),
                Err(e) => eprintln!("error: failed to parse {name}: {e}"),
            }
        }
    }
    ExitCode::SUCCESS
}

fn inspect_video_ts(dir: &Path) -> ExitCode {
    let vmg_path = dir.join("VIDEO_TS.IFO");
    let Ok(vmg_bytes) = fs::read(&vmg_path) else {
        eprintln!("error: cannot read {}", vmg_path.display());
        return ExitCode::FAILURE;
    };
    let vmg = match VmgIfo::parse(&vmg_bytes) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("error: failed to parse VIDEO_TS.IFO: {e}");
            return ExitCode::FAILURE;
        }
    };
    print_vmg(&vmg);

    for vts_nr in 1..=vmg.nr_of_title_sets {
        let p = dir.join(format!("VTS_{vts_nr:02}_0.IFO"));
        if let Ok(bytes) = fs::read(&p) {
            match VtsIfo::parse(&bytes) {
                Ok(vts) => print_vts(vts_nr, &vts),
                Err(e) => eprintln!("error: failed to parse {}: {e}", p.display()),
            }
        }
        let menu_vob: PathBuf = dir.join(format!("VTS_{vts_nr:02}_0.VOB"));
        if let Ok(bytes) = fs::read(&menu_vob) {
            inspect_vob_bytes(&menu_vob, &bytes);
        }
    }
    ExitCode::SUCCESS
}

fn print_vmg(vmg: &VmgIfo) {
    let provider = String::from_utf8_lossy(&vmg.provider_id);
    println!("=== VIDEO_TS.IFO (VMG) ===");
    println!("  Spec Version : 0x{:04X}", vmg.spec_version);
    println!("  Provider ID  : {}", provider.trim());
    println!("  Title Sets   : {}", vmg.nr_of_title_sets);
    println!("  Titles       : {}", vmg.titles.len());
    println!(
        "  VMGM Video   : {:?} {:?} {:?}",
        vmg.vmgm_video_attr.standard,
        vmg.vmgm_video_attr.aspect_ratio,
        vmg.vmgm_video_attr.picture_size
    );
    println!("  First-Play PGC:");
    print_pgc("    ", &vmg.first_play_pgc);

    for (i, t) in vmg.titles.iter().enumerate() {
        println!(
            "  Title {:02}: VTS {:02} (VTS Title {:02}), {} chapter(s), {} angle(s), VTS start LBN {}",
            i + 1,
            t.vts_nr,
            t.vts_title_nr,
            t.nr_of_ptts,
            t.nr_of_angles,
            t.vts_start_sector
        );
    }
    if let Some(ut) = &vmg.vmgm_pgci_ut {
        println!("  VMGM Menu Units:");
        print_pgci_ut("    ", ut);
    }
}

fn print_vts(vts_nr: u16, vts: &VtsIfo) {
    println!("\n=== VTS_{vts_nr:02}_0.IFO ===");
    println!(
        "  Title Video  : {:?} {:?} {:?}",
        vts.vts_video_attr.standard,
        vts.vts_video_attr.aspect_ratio,
        vts.vts_video_attr.picture_size
    );
    println!("  Audio Streams: {}", vts.vts_audio_attrs.len());
    println!("  Subp Streams : {}", vts.vts_subp_attrs.len());
    println!(
        "  VOBUs (Title): {}, Cells: {}",
        vts.vts_vobu_admap.vobu_start_sectors.len(),
        vts.vts_c_adt.cells.len()
    );
    if let Some(ut) = &vts.vtsm_pgci_ut {
        println!("  VTSM Menu Units:");
        print_pgci_ut("    ", ut);
    }
    println!("  Title PGCs:");
    print_pgcit("    ", &vts.pgcit);
}

fn print_pgci_ut(indent: &str, ut: &PgciUt) {
    for lu in &ut.units {
        let lang = String::from_utf8_lossy(&lu.language_code);
        println!(
            "{indent}Language `{lang}` (existence=0x{:02X}):",
            lu.menu_existence
        );
        print_pgcit(&format!("{indent}  "), &lu.pgcit);
    }
}

fn print_pgcit(indent: &str, pgcit: &Pgcit) {
    for (idx, entry) in pgcit.entries.iter().enumerate() {
        println!(
            "{indent}PGC {:02} (entry={}, id={}, duration={}):",
            idx + 1,
            entry.is_entry_pgc(),
            entry.title_nr(),
            entry.pgc.playback_time
        );
        print_pgc(&format!("{indent}  "), &entry.pgc);
    }
}

fn format_vm_cmd(cmd: quark_spec::vm::VmCommand) -> String {
    match quark_vm::isa::decode(cmd) {
        Ok(inst) => inst.to_string(),
        Err(_) => cmd.disassemble(),
    }
}

fn print_pgc(indent: &str, pgc: &Pgc) {
    println!(
        "{indent}Programs: {}, Cells: {}, Still: {}s",
        pgc.program_map.len(),
        pgc.cell_playback.len(),
        pgc.still_time
    );
    for (i, &cmd) in pgc.commands.pre_commands.iter().enumerate() {
        println!("{indent}Pre[{:02}]  : {}", i + 1, format_vm_cmd(cmd));
    }
    for (i, &cmd) in pgc.commands.post_commands.iter().enumerate() {
        println!("{indent}Post[{:02}] : {}", i + 1, format_vm_cmd(cmd));
    }
    for (i, &cmd) in pgc.commands.cell_commands.iter().enumerate() {
        println!("{indent}Cell[{:02}] : {}", i + 1, format_vm_cmd(cmd));
    }
}

fn inspect_vob_bytes(path: &Path, bytes: &[u8]) {
    let total_sectors = bytes.len() / SECTOR_SIZE;
    let mut nav_count = 0usize;
    let mut hli_buttons = Vec::new();
    for sec in 0..total_sectors {
        let slice = &bytes[sec * SECTOR_SIZE..(sec + 1) * SECTOR_SIZE];
        if NavPack::is_nav_pack(slice)
            && let Ok(nav) = NavPack::parse(slice)
        {
            nav_count += 1;
            if nav.pci.hli.gi.hli_ss == 1 && !nav.pci.hli.button_group(0).is_empty() {
                hli_buttons.push((sec, nav.pci.hli.button_group(0).to_vec()));
            }
        }
    }
    println!(
        "\n--- VOB {} ({total_sectors} sectors, {nav_count} NV_PCK(s)) ---",
        path.display()
    );
    for (sec, buttons) in hli_buttons {
        println!("  HLI @ LBN {sec} ({} button(s)):", buttons.len());
        for (i, b) in buttons.iter().enumerate() {
            println!(
                "    Btn {:02}: rect=({},{})..({},{}) route(U={},D={},L={},R={}) cmd={}",
                i + 1,
                b.x_start,
                b.y_start,
                b.x_end,
                b.y_end,
                b.up,
                b.down,
                b.left,
                b.right,
                b.command
            );
        }
    }
}

fn cmd_chapters(args: &[String]) -> ExitCode {
    let Some(video_path) = args.first() else {
        eprintln!("error: `chapters` requires <VIDEO.m2v>");
        return ExitCode::FAILURE;
    };
    let mut celltimes_path: Option<PathBuf> = None;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--celltimes" | "-c" => {
                celltimes_path = args.get(i + 1).map(PathBuf::from);
                i += 2;
            }
            other => {
                eprintln!("error: unknown option `{other}`");
                return ExitCode::FAILURE;
            }
        }
    }

    let bytes = match fs::read(video_path) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("error: read {video_path}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let info = match analyze_mpeg2_video(&bytes) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("error: analyze MPEG-2 video: {e}");
            return ExitCode::FAILURE;
        }
    };

    println!(
        "MPEG-2 GOP Map: {}x{} {:?} · {} GOPs · {} frames",
        info.width,
        info.height,
        info.standard,
        info.gops.len(),
        info.total_frames
    );

    if let Some(ct_path) = celltimes_path {
        let text = match fs::read_to_string(&ct_path) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("error: read {}: {e}", ct_path.display());
                return ExitCode::FAILURE;
            }
        };
        let frames = match parse_cell_times(&text) {
            Ok(f) => f,
            Err(e) => {
                eprintln!("error: parse celltimes: {e}");
                return ExitCode::FAILURE;
            }
        };
        let snapped = map_frames_to_chapter_gops(&frames, &info);
        for (idx, (&req_frame, &gop_idx)) in frames.iter().zip(&snapped).enumerate() {
            let gop = &info.gops[gop_idx];
            let p_count = gop
                .pictures
                .iter()
                .filter(|p| p.coding_type == quark_es::mpeg2::PictureType::P)
                .count();
            let iframe_start: usize = info.gops[..gop_idx].iter().map(|g| g.pictures.len()).sum();
            let delta = i64::try_from(iframe_start).unwrap_or(0) - i64::from(req_frame);
            println!(
                "  Ch {:02}: req_frame={req_frame} -> GOP {gop_idx:04} (I-frame #{iframe_start}, delta={delta:+}f, {}f, P-frames={p_count}, closed={})",
                idx + 1,
                gop.pictures.len(),
                gop.closed_gop
            );
        }
    } else {
        let mut frame_cursor = 0usize;
        for (gi, g) in info.gops.iter().enumerate() {
            let p_count = g
                .pictures
                .iter()
                .filter(|p| p.coding_type == quark_es::mpeg2::PictureType::P)
                .count();
            println!(
                "  GOP {gi:04}: I-frame #{frame_cursor:06} · {} frames (P={p_count}) · closed={} · bytes={}..{}",
                g.pictures.len(),
                g.closed_gop,
                g.start_offset,
                g.end_offset
            );
            frame_cursor += g.pictures.len();
        }
    }
    ExitCode::SUCCESS
}

fn cmd_encode_spu(args: &[String]) -> ExitCode {
    let Some(input_path) = args.first() else {
        eprintln!("error: `encode-spu` requires <INPUT.sst|.son|.png|.bmp>");
        return ExitCode::FAILURE;
    };
    let mut out_path: Option<PathBuf> = None;
    let mut standard = VideoStandard::Ntsc;
    let mut x_start = 0u16;
    let mut y_start = 0u16;
    let mut forced = false;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "-o" | "--out" => {
                out_path = args.get(i + 1).map(PathBuf::from);
                i += 2;
            }
            "--standard" => {
                if let Some(s) = args.get(i + 1) {
                    standard = if s.eq_ignore_ascii_case("pal") {
                        VideoStandard::Pal
                    } else {
                        VideoStandard::Ntsc
                    };
                }
                i += 2;
            }
            "--x" => {
                x_start = args.get(i + 1).and_then(|s| s.parse().ok()).unwrap_or(0);
                i += 2;
            }
            "--y" => {
                y_start = args.get(i + 1).and_then(|s| s.parse().ok()).unwrap_or(0);
                i += 2;
            }
            "--forced" => {
                forced = true;
                i += 1;
            }
            other => {
                eprintln!("error: unknown option `{other}`");
                return ExitCode::FAILURE;
            }
        }
    }
    let Some(out_path) = out_path else {
        eprintln!("error: `encode-spu` requires `-o <OUT.sup>`");
        return ExitCode::FAILURE;
    };

    let in_p = Path::new(input_path);
    let ext = in_p
        .extension()
        .and_then(|e| e.to_str())
        .map_or_default(str::to_ascii_lowercase);

    let mut events = Vec::new();
    if ext == "sst" || ext == "son" {
        let text = match fs::read_to_string(in_p) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("error: read {input_path}: {e}");
                return ExitCode::FAILURE;
            }
        };
        let script = match quark_es::sub_scripts::parse_subtitle_script(&text, standard) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("error: parse subtitle script: {e}");
                return ExitCode::FAILURE;
            }
        };
        let base_dir = in_p.parent().unwrap_or_else(|| Path::new("."));
        let (x1, y1, x2, y2) = script.display_area;
        for entry in &script.entries {
            let img_p = script.directory.as_deref().map_or_else(
                || base_dir.join(&entry.filename),
                |d| base_dir.join(d).join(&entry.filename),
            );
            let img_bytes = match fs::read(&img_p) {
                Ok(b) => b,
                Err(e) => {
                    eprintln!("error: read {}: {e}", img_p.display());
                    return ExitCode::FAILURE;
                }
            };
            let cfg = quark_es::spu::SpuEncodeConfig {
                x_start: x1,
                y_start: y1,
                width: x2.saturating_sub(x1).saturating_add(1).min(720),
                height: y2.saturating_sub(y1).saturating_add(1).min(576),
                colors: script.colors,
                contrast: script.contrast,
                forced: forced || entry.forced,
                duration_ticks: Some(entry.duration_ticks),
            };
            match quark_es::spu::encode_image_to_spu(&img_bytes, &cfg) {
                Ok(packet) => events.push(quark_es::spu::SupEvent {
                    pts_90khz: entry.start_pts_90khz,
                    packet,
                }),
                Err(e) => {
                    eprintln!("error: encode {}: {e}", img_p.display());
                    return ExitCode::FAILURE;
                }
            }
        }
    } else if ext == "png" || ext == "bmp" {
        let img_bytes = match fs::read(in_p) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("error: read {input_path}: {e}");
                return ExitCode::FAILURE;
            }
        };
        let cfg = quark_es::spu::SpuEncodeConfig {
            x_start,
            y_start,
            width: 720,
            height: if standard == VideoStandard::Pal {
                576
            } else {
                480
            },
            colors: [3, 2, 1, 0],
            contrast: [15, 15, 15, 0],
            forced,
            duration_ticks: None,
        };
        match quark_es::spu::encode_image_to_spu(&img_bytes, &cfg) {
            Ok(packet) => events.push(quark_es::spu::SupEvent {
                pts_90khz: 0,
                packet,
            }),
            Err(e) => {
                eprintln!("error: encode image to SPU: {e}");
                return ExitCode::FAILURE;
            }
        }
    } else {
        eprintln!("error: unsupported input format `.{ext}` (expected .sst, .son, .png, or .bmp)");
        return ExitCode::FAILURE;
    }

    let sup_bytes = write_sup_stream(&events);
    if let Err(e) = fs::write(&out_path, &sup_bytes) {
        eprintln!("error: write {}: {e}", out_path.display());
        return ExitCode::FAILURE;
    }
    println!(
        "Encoded {} SPU event(s) ({} bytes) -> {}",
        events.len(),
        sup_bytes.len(),
        out_path.display()
    );
    ExitCode::SUCCESS
}

fn cmd_inject_bov(args: &[String]) -> ExitCode {
    let Some(in_vob) = args.first() else {
        eprintln!("error: `inject-bov` requires <IN.VOB>");
        return ExitCode::FAILURE;
    };
    let mut out_vob: Option<PathBuf> = None;
    let mut start_ptm: Option<u32> = None;
    let mut end_ptm: Option<u32> = None;
    let mut select_end_ptm: Option<u32> = None;
    let mut rect: (u16, u16, u16, u16) = (100, 360, 300, 420);
    let mut cmd_src = "link_pgcn(1);".to_string();
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "-o" | "--out" => {
                out_vob = args.get(i + 1).map(PathBuf::from);
                i += 2;
            }
            "--start" => {
                start_ptm = args.get(i + 1).and_then(|s| s.parse().ok());
                i += 2;
            }
            "--end" => {
                end_ptm = args.get(i + 1).and_then(|s| s.parse().ok());
                i += 2;
            }
            "--select-end" => {
                select_end_ptm = args.get(i + 1).and_then(|s| s.parse().ok());
                i += 2;
            }
            "--rect" => {
                if let Some(r) = args.get(i + 1) {
                    let parts: Vec<u16> =
                        r.split(',').filter_map(|p| p.trim().parse().ok()).collect();
                    if parts.len() == 4 {
                        rect = (parts[0], parts[1], parts[2], parts[3]);
                    }
                }
                i += 2;
            }
            "--cmd" => {
                if let Some(c) = args.get(i + 1) {
                    cmd_src.clone_from(c);
                }
                i += 2;
            }
            other => {
                eprintln!("error: unknown option `{other}`");
                return ExitCode::FAILURE;
            }
        }
    }
    let (Some(out_vob), Some(s_ptm), Some(e_ptm)) = (out_vob, start_ptm, end_ptm) else {
        eprintln!("error: `inject-bov` requires `-o <OUT.VOB> --start <PTM> --end <PTM>`");
        return ExitCode::FAILURE;
    };

    let compiled_cmds =
        match quark_vm::script::compile_script(&cmd_src, quark_vm::VmDomain::VtsTitle) {
            Ok(c) if !c.is_empty() => c,
            Ok(_) => vec![quark_spec::vm::VmCommand::default()],
            Err(e) => {
                eprintln!("error: compile BOV button command `{cmd_src}`: {e}");
                return ExitCode::FAILURE;
            }
        };
    let sel_end = select_end_ptm.unwrap_or(e_ptm);
    let hli = quark_spec::vob::Hli {
        gi: quark_spec::vob::HliGi {
            hli_ss: 1,
            hli_s_ptm: s_ptm,
            hli_e_ptm: e_ptm,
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
            command: compiled_cmds[0],
        }],
    };
    let track = quark_mux::bov::BovTrack {
        intervals: vec![quark_mux::bov::BovInterval {
            start_ptm: s_ptm,
            select_end_ptm: sel_end,
            end_ptm: e_ptm,
            hli,
            spu_stream_idx: 0,
            spu_packet: Vec::new(),
        }],
    };

    let mut vob_bytes = match fs::read(in_vob) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("error: read {in_vob}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let patched = match quark_mux::bov::inject_bov_into_vob(&mut vob_bytes, &track) {
        Ok(n) => n,
        Err(e) => {
            eprintln!("error: inject BOV: {e}");
            return ExitCode::FAILURE;
        }
    };
    if let Err(e) = fs::write(&out_vob, &vob_bytes) {
        eprintln!("error: write {}: {e}", out_vob.display());
        return ExitCode::FAILURE;
    }
    println!(
        "Injected BOV interval [{s_ptm}..{e_ptm}] into {patched} NV_PCK(s) -> {}",
        out_vob.display()
    );
    ExitCode::SUCCESS
}

fn cmd_mux_angles(args: &[String]) -> ExitCode {
    let mut out_path: Option<PathBuf> = None;
    let mut angle_paths: Vec<PathBuf> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-o" | "--out" => {
                out_path = args.get(i + 1).map(PathBuf::from);
                i += 2;
            }
            other => {
                angle_paths.push(PathBuf::from(other));
                i += 1;
            }
        }
    }
    let Some(out_path) = out_path else {
        eprintln!("error: `mux-angles` requires `-o <OUT.VOB>` and 2..=9 `<ANGLE.m2v>` files");
        return ExitCode::FAILURE;
    };

    let mut loaded: Vec<(Vec<u8>, quark_es::mpeg2::Mpeg2VideoInfo)> = Vec::new();
    for p in &angle_paths {
        let bytes = match fs::read(p) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("error: read {}: {e}", p.display());
                return ExitCode::FAILURE;
            }
        };
        let info = match analyze_mpeg2_video(&bytes) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("error: analyze {}: {e}", p.display());
                return ExitCode::FAILURE;
            }
        };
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

    let out = match quark_mux::ilvu::mux_multi_angle_vob(&specs) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("error: mux multi-angle ILVU: {e}");
            return ExitCode::FAILURE;
        }
    };
    if let Err(e) = fs::write(&out_path, &out.vob_bytes) {
        eprintln!("error: write {}: {e}", out_path.display());
        return ExitCode::FAILURE;
    }
    println!(
        "Muxed {}-angle ILVU VOB: {} sectors ({} NV_PCKs) -> {}",
        specs.len(),
        out.vob_bytes.len() / SECTOR_SIZE,
        out.vobu_sectors.len(),
        out_path.display()
    );
    ExitCode::SUCCESS
}

fn cmd_export_ddp(args: &[String]) -> ExitCode {
    let Some(iso_path) = args.first() else {
        eprintln!("error: `export-ddp` requires <DISC.ISO>");
        return ExitCode::FAILURE;
    };
    let mut out_dir: Option<PathBuf> = None;
    let mut mds_path: Option<PathBuf> = None;
    let mut layer0_sectors: Option<u32> = None;
    let mut track_path = quark_fs::layer_break::TrackPath::Otp;
    let mut volume_id = "QUARK_DVD_MASTER".to_string();
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "-o" | "--out" => {
                out_dir = args.get(i + 1).map(PathBuf::from);
                i += 2;
            }
            "--layer0" => {
                layer0_sectors = args.get(i + 1).and_then(|s| s.parse().ok());
                i += 2;
            }
            "--otp" => {
                track_path = quark_fs::layer_break::TrackPath::Otp;
                i += 1;
            }
            "--ptp" => {
                track_path = quark_fs::layer_break::TrackPath::Ptp;
                i += 1;
            }
            "--volume" => {
                if let Some(v) = args.get(i + 1) {
                    volume_id.clone_from(v);
                }
                i += 2;
            }
            "--mds" => {
                mds_path = args.get(i + 1).map(PathBuf::from);
                i += 2;
            }
            other => {
                eprintln!("error: unknown option `{other}`");
                return ExitCode::FAILURE;
            }
        }
    }
    let Some(out_dir) = out_dir else {
        eprintln!("error: `export-ddp` requires `-o <DDP_DIR>`");
        return ExitCode::FAILURE;
    };

    let iso_bytes = match fs::read(iso_path) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("error: read {iso_path}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let total_sectors = (iso_bytes.len() / SECTOR_SIZE) as u32;
    let l0 = layer0_sectors.unwrap_or(total_sectors);
    let l1 = total_sectors.saturating_sub(l0);

    let cfg = quark_fs::ddp::DdpMasterConfig {
        volume_id,
        track_path,
        layer0_sectors: l0,
        layer1_sectors: l1,
    };
    if let Err(e) = quark_fs::ddp::export_ddp_2_00(&iso_bytes, &cfg, &out_dir) {
        eprintln!("error: export DDP 2.00: {e}");
        return ExitCode::FAILURE;
    }
    println!(
        "Exported DDP 2.00 master (L0={l0} sectors, L1={l1} sectors, {track_path:?}) -> {}",
        out_dir.display()
    );
    if let Some(mds) = mds_path {
        let desc = quark_fs::ddp::MdsLayerBreakDescriptor {
            layer_break_lba: l0,
            total_sectors,
            track_path,
        };
        if let Err(e) = quark_fs::ddp::export_mds_for_image(desc, &mds, Path::new(iso_path)) {
            eprintln!("error: export .mds: {e}");
            return ExitCode::FAILURE;
        }
        println!("Exported .mds layer-break descriptor -> {}", mds.display());
    }
    ExitCode::SUCCESS
}

fn cmd_encode_audio(args: &[String]) -> ExitCode {
    fn run(args: &[String]) -> Result<(), String> {
        let mut cursor = args::ArgCursor::new(args);
        let input = cursor.next().ok_or("missing input WAV")?;
        let mut output = None;
        let mut bitrate = None;
        while let Some(flag) = cursor.next() {
            match flag {
                "-o" | "--out" => output = Some(cursor.require_value(flag)?),
                "--bitrate" => bitrate = Some(cursor.require_parsed(flag)?),
                _ => return Err(format!("unknown encode-audio option {flag}")),
            }
        }
        let output = output.ok_or("missing -o <output.ac3|output.mp2>")?;
        let report = quark_audio::encode(Path::new(input), Path::new(output), bitrate)?;
        println!(
            "Encoded {output} (48 kHz, {} channels, {} kb/s, {} bytes)",
            report.channels, report.bitrate_kbps, report.bytes
        );
        Ok(())
    }
    match run(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}

fn cmd_encode_video(args: &[String]) -> ExitCode {
    let Some(in_path) = args.first() else {
        eprintln!("error: `encode-video` requires <IN.y4m|.mp4|.mkv|.mov|.vpy|.avs>");
        return ExitCode::FAILURE;
    };
    let mut out_path: Option<PathBuf> = None;
    let mut cfg = quark_mpeg2::encoder::EncodeConfig::default();
    let mut filters = quark_mpeg2::filters::FilterConfig::default();
    let mut scale_mode = quark_mpeg2::y4m::ScaleMode::Stretch;
    let mut bt709_to_bt601 = true;
    let mut custom_ffmpeg: Option<String> = None;
    let mut custom_vspipe: Option<String> = None;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "-o" | "--out" => {
                out_path = args.get(i + 1).map(PathBuf::from);
                i += 2;
            }
            "--standard" => {
                if let Some(s) = args.get(i + 1) {
                    cfg.standard = match s.to_ascii_lowercase().as_str() {
                        "ntsc" => quark_mpeg2::encoder::VideoStandard::Ntsc2997,
                        "pal" => quark_mpeg2::encoder::VideoStandard::Pal25,
                        "film" | "pulldown" => {
                            quark_mpeg2::encoder::VideoStandard::NtscFilm23976Pulldown
                        }
                        other => {
                            eprintln!("error: unknown standard `{other}` (expected ntsc|pal|film)");
                            return ExitCode::FAILURE;
                        }
                    };
                }
                i += 2;
            }
            "--aspect" => {
                if let Some(a) = args.get(i + 1) {
                    cfg.aspect = match a.as_str() {
                        "4:3" => quark_mpeg2::encoder::AspectRatio::Dar4x3,
                        "16:9" => quark_mpeg2::encoder::AspectRatio::Dar16x9,
                        other => {
                            eprintln!("error: unknown aspect `{other}` (expected 16:9|4:3)");
                            return ExitCode::FAILURE;
                        }
                    };
                }
                i += 2;
            }
            "--bitrate" => {
                if let Some(v) = args.get(i + 1).and_then(|s| s.parse::<u32>().ok()) {
                    cfg.target_bitrate_bps = v.saturating_mul(1000);
                }
                i += 2;
            }
            "--strict-buffer" => {
                let Some(rate) = args
                    .get(i + 1)
                    .and_then(|s| s.parse::<u32>().ok())
                    .filter(|&n| n < quark_mpeg2::encoder::DVD_TRANSPORT_KBPS)
                else {
                    eprintln!(
                        "error: --strict-buffer requires reserved audio/subtitle bandwidth in kb/s (0 to 10079)"
                    );
                    return ExitCode::FAILURE;
                };
                cfg.strict_mux_reserve_kbps = Some(rate);
                i += 2;
            }
            "--maxrate" => {
                if let Some(v) = args.get(i + 1).and_then(|s| s.parse::<u32>().ok()) {
                    cfg.max_bitrate_bps = v.saturating_mul(1000);
                }
                i += 2;
            }
            "--tune" => {
                if let Some(t) = args.get(i + 1) {
                    match t.to_ascii_lowercase().as_str() {
                        "standard" | "default" => {
                            cfg.tune = quark_mpeg2::encoder::EncodeTune::Standard;
                        }
                        "film" | "grain" => {
                            cfg.tune = quark_mpeg2::encoder::EncodeTune::Film;
                        }
                        "anime" | "cel" | "cg" => {
                            cfg.tune = quark_mpeg2::encoder::EncodeTune::Anime;
                            cfg.matrix = quark_mpeg2::tables::QuantMatrixPreset::Anime;
                            cfg.aq_strength = 1.15;
                            cfg.scene_change_threshold = 0.24;
                        }
                        other => {
                            eprintln!(
                                "error: unknown tune `{other}` (expected standard|anime|film)"
                            );
                            return ExitCode::FAILURE;
                        }
                    }
                }
                i += 2;
            }
            "--interlaced" => {
                if let Some(m) = args.get(i + 1) {
                    cfg.interlace = match m.to_ascii_lowercase().as_str() {
                        "tff" | "top" => quark_mpeg2::encoder::InterlaceMode::InterlacedTff,
                        "bff" | "bottom" | "dv" => {
                            quark_mpeg2::encoder::InterlaceMode::InterlacedBff
                        }
                        "no" | "off" | "progressive" => {
                            quark_mpeg2::encoder::InterlaceMode::Progressive
                        }
                        other => {
                            eprintln!(
                                "error: unknown interlace mode `{other}` (expected tff|bff|progressive)"
                            );
                            return ExitCode::FAILURE;
                        }
                    };
                }
                i += 2;
            }
            "--matrix" => {
                if let Some(m) = args.get(i + 1) {
                    let Some(preset) = quark_mpeg2::tables::QuantMatrixPreset::from_id(m) else {
                        eprintln!(
                            "error: unknown matrix `{m}` (expected hc-mpeg|mpeg-default|hc|fox1|avamat6|qlb|anime)"
                        );
                        return ExitCode::FAILURE;
                    };
                    cfg.matrix = preset;
                }
                i += 2;
            }
            "--aq" => {
                if let Some(v) = args.get(i + 1).and_then(|s| s.parse::<f32>().ok()) {
                    cfg.aq_strength = v;
                }
                i += 2;
            }
            "--gop" => {
                if let Some(v) = args.get(i + 1).and_then(|s| s.parse::<usize>().ok()) {
                    cfg.gop_size = v;
                }
                i += 2;
            }
            "--bframes" => {
                if let Some(v) = args.get(i + 1).and_then(|s| s.parse::<usize>().ok()) {
                    cfg.b_frames = v;
                }
                i += 2;
            }
            "--1pass" => {
                cfg.two_pass = false;
                i += 1;
            }
            "--2pass" => {
                cfg.two_pass = true;
                i += 1;
            }
            "--intravlc" => {
                if let Some(m) = args.get(i + 1) {
                    cfg.intra_vlc = match m.to_ascii_lowercase().as_str() {
                        "auto" | "2" => quark_mpeg2::encoder::IntraVlcMode::Auto,
                        "b14" | "0" => quark_mpeg2::encoder::IntraVlcMode::TableB14,
                        "b15" | "1" => quark_mpeg2::encoder::IntraVlcMode::TableB15,
                        other => {
                            eprintln!(
                                "error: unknown intravlc mode `{other}` (expected auto|b14|b15)"
                            );
                            return ExitCode::FAILURE;
                        }
                    };
                }
                i += 2;
            }
            "--no-adaptive-b" => {
                cfg.adaptive_b_frames = false;
                i += 1;
            }
            "--no-trellis" => {
                cfg.trellis = false;
                i += 1;
            }
            "--psy-trellis" => {
                if let Some(v) = args.get(i + 1).and_then(|s| s.parse::<f32>().ok()) {
                    cfg.psy_trellis = v.clamp(0.0, 2.0);
                }
                i += 2;
            }
            "--no-mbtree" => {
                cfg.mbtree = false;
                i += 1;
            }
            "--no-joint-bi-me" => {
                cfg.joint_bi_me = false;
                i += 1;
            }
            "--spectral-cqm" => {
                cfg.spectral_cqm = true;
                i += 1;
            }
            "--no-adaptive-matrix" => {
                cfg.adaptive_matrix = false;
                i += 1;
            }
            "--profile" => {
                cfg.profile = true;
                i += 1;
            }
            "--scale" => {
                if let Some(m) = args.get(i + 1) {
                    scale_mode = match m.to_ascii_lowercase().as_str() {
                        "stretch" | "anamorphic" => quark_mpeg2::y4m::ScaleMode::Stretch,
                        "letterbox" | "pad" => quark_mpeg2::y4m::ScaleMode::Letterbox,
                        "crop" | "fill" => quark_mpeg2::y4m::ScaleMode::Crop,
                        other => {
                            eprintln!(
                                "error: unknown `--scale` `{other}` (expected stretch|letterbox|crop)"
                            );
                            return ExitCode::FAILURE;
                        }
                    };
                }
                i += 2;
            }
            "--bt709-to-bt601" => {
                bt709_to_bt601 = true;
                i += 1;
            }
            "--no-bt709-to-bt601" => {
                bt709_to_bt601 = false;
                i += 1;
            }
            "--ffmpeg" => {
                custom_ffmpeg = args.get(i + 1).cloned();
                i += 2;
            }
            "--vspipe" => {
                custom_vspipe = args.get(i + 1).cloned();
                i += 2;
            }
            "--stab" => {
                filters.stab_enabled = true;
                if let Some(v) = args.get(i + 1).and_then(|s| s.parse::<i32>().ok()) {
                    filters.stab_max_shift = v;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            "--despot" => {
                filters.despot_enabled = true;
                if let Some(v) = args.get(i + 1).and_then(|s| s.parse::<u8>().ok()) {
                    filters.despot_threshold = v;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            "--degrain" => {
                filters.degrain_enabled = true;
                if let Some(v) = args.get(i + 1).and_then(|s| s.parse::<u32>().ok()) {
                    filters.degrain_th_sad = v;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            "--sharpen" => {
                if let Some(v) = args.get(i + 1).and_then(|s| s.parse::<f32>().ok()) {
                    filters.sharpen_strength = v;
                }
                i += 2;
            }
            "--sharpen-overshoot" => {
                if let Some(v) = args.get(i + 1).and_then(|s| s.parse::<u8>().ok()) {
                    filters.sharpen_overshoot = v;
                }
                i += 2;
            }
            "--deband" => {
                filters.deband_enabled = true;
                if let Some(v) = args.get(i + 1).and_then(|s| s.parse::<u8>().ok()) {
                    filters.deband_threshold = v;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            "--deband-grain" => {
                if let Some(v) = args.get(i + 1).and_then(|s| s.parse::<u8>().ok()) {
                    filters.deband_grain = v;
                }
                i += 2;
            }
            "--brightness" => {
                if let Some(v) = args.get(i + 1).and_then(|s| s.parse::<i32>().ok()) {
                    filters.brightness = v;
                }
                i += 2;
            }
            "--contrast" => {
                if let Some(v) = args.get(i + 1).and_then(|s| s.parse::<f32>().ok()) {
                    filters.contrast = v;
                }
                i += 2;
            }
            "--gamma" => {
                if let Some(v) = args.get(i + 1).and_then(|s| s.parse::<f32>().ok()) {
                    filters.gamma = v;
                }
                i += 2;
            }
            "--saturation" => {
                if let Some(v) = args.get(i + 1).and_then(|s| s.parse::<f32>().ok()) {
                    filters.saturation = v;
                }
                i += 2;
            }
            "--limiter" => {
                filters.broadcast_limiter = true;
                i += 1;
            }
            "--chroma-shift" => {
                if let Some(spec) = args.get(i + 1)
                    && let Some((sx, sy)) = spec.split_once(',')
                {
                    filters.chroma_shift_x = sx.parse().unwrap_or(0);
                    filters.chroma_shift_y = sy.parse().unwrap_or(0);
                }
                i += 2;
            }
            "--gop-mode" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("error: `--gop-mode` requires `auto` or `closed`");
                    return ExitCode::FAILURE;
                };
                match val.to_ascii_lowercase().as_str() {
                    "auto" | "variable" | "open" => cfg.closed_gop = false,
                    "closed" | "strict" => cfg.closed_gop = true,
                    other => {
                        eprintln!(
                            "error: unknown `--gop-mode` `{other}` (expected `auto` or `closed`)"
                        );
                        return ExitCode::FAILURE;
                    }
                }
                i += 2;
            }
            "--open-gop" => {
                cfg.closed_gop = false;
                i += 1;
            }
            "--closed-gop" => {
                cfg.closed_gop = true;
                i += 1;
            }
            "--chapters" => {
                let Some(path) = args.get(i + 1) else {
                    eprintln!("error: `--chapters` requires <CellTimes.txt>");
                    return ExitCode::FAILURE;
                };
                let text = match fs::read_to_string(path) {
                    Ok(t) => t,
                    Err(e) => {
                        eprintln!("error: read chapters file `{path}`: {e}");
                        return ExitCode::FAILURE;
                    }
                };
                match parse_cell_times(&text) {
                    Ok(frames) => {
                        cfg.chapter_frames = frames.into_iter().map(|f| f as usize).collect();
                    }
                    Err(e) => {
                        eprintln!("error: parse chapters file `{path}`: {e}");
                        return ExitCode::FAILURE;
                    }
                }
                i += 2;
            }
            "--zone" => {
                let Some(spec) = args.get(i + 1) else {
                    eprintln!("error: `--zone` requires <start>-<end>:<factor>");
                    return ExitCode::FAILURE;
                };
                let parsed = spec.split_once(':').and_then(|(range, fac)| {
                    let (s, e) = range.split_once('-')?;
                    Some(quark_mpeg2::encoder::RateZone {
                        start_frame: s.parse::<usize>().ok()?,
                        end_frame: e.parse::<usize>().ok()?,
                        bitrate_factor: fac.parse::<f32>().ok()?,
                    })
                });
                let Some(zone) = parsed else {
                    eprintln!(
                        "error: invalid `--zone` `{spec}` (expected <start>-<end>:<factor>, e.g. 0-149:1.5)"
                    );
                    return ExitCode::FAILURE;
                };
                cfg.zones.push(zone);
                i += 2;
            }
            other => {
                eprintln!("error: unknown option `{other}`");
                return ExitCode::FAILURE;
            }
        }
    }

    let Some(out_path) = out_path else {
        eprintln!("error: `encode-video` requires `-o <OUT.m2v>`");
        return ExitCode::FAILURE;
    };

    let target_h = match cfg.standard {
        quark_mpeg2::encoder::VideoStandard::Pal25 => 576,
        quark_mpeg2::encoder::VideoStandard::Ntsc2997
        | quark_mpeg2::encoder::VideoStandard::NtscFilm23976Pulldown => 480,
    };
    let mut reader = match quark_mpeg2::y4m::AutoFrameSource::open_auto(
        Path::new(in_path),
        720,
        target_h,
        scale_mode,
        bt709_to_bt601,
        custom_ffmpeg.as_deref(),
        custom_vspipe.as_deref(),
    ) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("error: open video input `{in_path}`: {e}");
            return ExitCode::FAILURE;
        }
    };
    let out_file = match fs::File::create(&out_path) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("error: create {}: {e}", out_path.display());
            return ExitCode::FAILURE;
        }
    };
    let mut writer = std::io::BufWriter::with_capacity(1 << 20, out_file);

    let enc = quark_mpeg2::encoder::Mpeg2Encoder::new(cfg);
    let encode_res = if filters.is_active() {
        let mut filtered = quark_mpeg2::filters::FilteredFrameSource::new(reader, filters);
        enc.encode_stream(&mut filtered, &mut writer)
    } else {
        enc.encode_stream(&mut reader, &mut writer)
    };
    let s = match encode_res {
        Ok(stats) => stats,
        Err(e) => {
            eprintln!("error: MPEG-2 encode failed: {e}");
            return ExitCode::FAILURE;
        }
    };
    if let Err(e) = std::io::Write::flush(&mut writer) {
        eprintln!("error: flush {}: {e}", out_path.display());
        return ExitCode::FAILURE;
    }

    println!(
        "Encoded {} frames (I={} P={} B={}, {} scene cuts) -> {} ({} bytes)",
        s.frames_encoded,
        s.i_frames,
        s.p_frames,
        s.b_frames,
        s.scene_cuts,
        out_path.display(),
        s.total_bytes
    );
    println!(
        "  Avg bitrate: {:.2} Mbps | Peak 1s: {:.2} Mbps | Avg Q: {:.2} | Avg Y-PSNR: {:.2} dB",
        f64::from(s.avg_bitrate_bps) / 1_000_000.0,
        f64::from(s.peak_1s_bitrate_bps) / 1_000_000.0,
        s.avg_q_scale,
        s.avg_psnr_y
    );
    println!(
        "  VBV (224 KiB): min={} bits, max={} bits, underflows={}, re-encodes={}",
        s.min_vbv_bits, s.max_vbv_bits, s.vbv_underflows, s.vbv_reencodes
    );
    if let Some(p) = &s.profile {
        println!(
            "  Profile (wall): Pass1={:.1} ms | Pass2={:.1} ms | Y4M-IO={:.1} ms | AutoVLC={:.1} ms | VBV-Reenc={:.1} ms",
            p.pass1_wall_ms,
            p.pass2_wall_ms,
            p.io_read_wall_ms,
            p.autovlc_wall_ms,
            p.vbv_reencode_wall_ms
        );
        let cpu_tot = (p.me_cpu_ms
            + p.mc_fetch_cpu_ms
            + p.quant_dct_cpu_ms
            + p.rdo_cpu_ms
            + p.vlc_write_cpu_ms)
            .max(0.001);
        println!(
            "  Profile (Pass2 worker CPU): ME={:.0} ms ({:.1}%) | MC={:.0} ms ({:.1}%) | Quant+DCT={:.0} ms ({:.1}%, Trellis={:.0} ms) | RDO={:.0} ms ({:.1}%) | VLC={:.0} ms ({:.1}%)",
            p.me_cpu_ms,
            100.0 * p.me_cpu_ms / cpu_tot,
            p.mc_fetch_cpu_ms,
            100.0 * p.mc_fetch_cpu_ms / cpu_tot,
            p.quant_dct_cpu_ms,
            100.0 * p.quant_dct_cpu_ms / cpu_tot,
            p.trellis_cpu_ms,
            p.rdo_cpu_ms,
            100.0 * p.rdo_cpu_ms / cpu_tot,
            p.vlc_write_cpu_ms,
            100.0 * p.vlc_write_cpu_ms / cpu_tot
        );
    }
    ExitCode::SUCCESS
}

fn cmd_decode_video(args: &[String]) -> ExitCode {
    let Some(in_path) = args.first() else {
        eprintln!("error: `decode-video` requires <IN.m2v|.VOB>");
        return ExitCode::FAILURE;
    };
    let mut out_path: Option<PathBuf> = None;
    let mut max_frames = usize::MAX;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "-o" | "--out" => {
                out_path = args.get(i + 1).map(PathBuf::from);
                i += 2;
            }
            "--frames" => {
                if let Some(n) = args.get(i + 1).and_then(|s| s.parse::<usize>().ok()) {
                    max_frames = n;
                }
                i += 2;
            }
            other => {
                eprintln!("error: unknown option `{other}`");
                return ExitCode::FAILURE;
            }
        }
    }
    let Some(out_path) = out_path else {
        eprintln!("error: `decode-video` requires `-o <OUT.y4m>`");
        return ExitCode::FAILURE;
    };

    let data = match fs::read(in_path) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("error: read {in_path}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let mut dec = quark_mpeg2::decoder::Mpeg2Decoder::new();
    let frames = match dec.decode_up_to(&data, max_frames) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("error: MPEG-2 decode failed: {e}");
            return ExitCode::FAILURE;
        }
    };
    if frames.is_empty() {
        eprintln!("error: no MPEG-2 video frames decoded from `{in_path}`");
        return ExitCode::FAILURE;
    }
    let (fps, sar, progressive) = dec.display_format();
    let order = if progressive {
        'p'
    } else if frames[0].top_field_first {
        't'
    } else {
        'b'
    };
    let y4m = quark_mpeg2::y4m::write_y4m_with_format(&frames, fps, sar, order);
    if let Err(e) = fs::write(&out_path, &y4m) {
        eprintln!("error: write {}: {e}", out_path.display());
        return ExitCode::FAILURE;
    }
    println!(
        "Decoded {} MPEG-2 frames ({}x{}) -> {} ({} bytes)",
        frames.len(),
        frames[0].width,
        frames[0].height,
        out_path.display(),
        y4m.len()
    );
    ExitCode::SUCCESS
}

fn cmd_inject_cc(args: &[String]) -> ExitCode {
    let Some(in_m2v) = args.first() else {
        eprintln!("error: `inject-cc` requires <IN.m2v> --scc <CAPTIONS.scc> -o <OUT.m2v>");
        return ExitCode::FAILURE;
    };
    let mut scc_path: Option<PathBuf> = None;
    let mut out_path: Option<PathBuf> = None;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--scc" => {
                scc_path = args.get(i + 1).map(PathBuf::from);
                i += 2;
            }
            "-o" | "--out" | "--output" => {
                out_path = args.get(i + 1).map(PathBuf::from);
                i += 2;
            }
            other => {
                eprintln!("error: unknown option `{other}`");
                return ExitCode::FAILURE;
            }
        }
    }
    let (Some(scc_path), Some(out_path)) = (scc_path, out_path) else {
        eprintln!("error: `inject-cc` requires --scc <CAPTIONS.scc> and -o <OUT.m2v>");
        return ExitCode::FAILURE;
    };
    let m2v = match fs::read(in_m2v) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("error: read {in_m2v}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let scc_text = match fs::read_to_string(&scc_path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("error: read {}: {e}", scc_path.display());
            return ExitCode::FAILURE;
        }
    };
    let track = match quark_es::cc::parse_scc(&scc_text) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("error: parse .scc: {e}");
            return ExitCode::FAILURE;
        }
    };
    let injected = match quark_es::cc::inject_cc_into_mpeg2(&m2v, &track) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("error: inject Line-21 CC: {e}");
            return ExitCode::FAILURE;
        }
    };
    if let Err(e) = fs::write(&out_path, &injected) {
        eprintln!("error: write {}: {e}", out_path.display());
        return ExitCode::FAILURE;
    }
    println!(
        "Injected {} Line-21 EIA-608 caption frame pair(s) -> {} ({} bytes)",
        track.field1.len(),
        out_path.display(),
        injected.len()
    );
    ExitCode::SUCCESS
}

fn cmd_extract_cc(args: &[String]) -> ExitCode {
    let Some(in_m2v) = args.first() else {
        eprintln!("error: `extract-cc` requires <IN.m2v> -o <OUT.scc>");
        return ExitCode::FAILURE;
    };
    let mut out_path: Option<PathBuf> = None;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "-o" | "--out" | "--output" => {
                out_path = args.get(i + 1).map(PathBuf::from);
                i += 2;
            }
            other => {
                eprintln!("error: unknown option `{other}`");
                return ExitCode::FAILURE;
            }
        }
    }
    let Some(out_path) = out_path else {
        eprintln!("error: `extract-cc` requires -o <OUT.scc>");
        return ExitCode::FAILURE;
    };
    let m2v = match fs::read(in_m2v) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("error: read {in_m2v}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let (f1, f2) = quark_es::cc::detect_mpeg2_line21_cc(&m2v);
    let scc = quark_es::cc::extract_scc_from_mpeg2(&m2v);
    if let Err(e) = fs::write(&out_path, &scc) {
        eprintln!("error: write {}: {e}", out_path.display());
        return ExitCode::FAILURE;
    }
    println!(
        "Extracted Line-21 CC (Field1={f1}, Field2={f2}) -> {} ({} bytes)",
        out_path.display(),
        scc.len()
    );
    ExitCode::SUCCESS
}
