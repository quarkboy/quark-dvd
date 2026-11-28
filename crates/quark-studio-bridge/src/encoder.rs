//! MPEG-2 encoder bridge, quant matrix presets, external tool detection, and Line-21 CC tools.

use std::fs;
use std::io::BufWriter;
use std::path::Path;
use std::time::Instant;

use quark_json::{Fixed, FromJson, JsonValue, JsonWriter};
use quark_mpeg2::encoder::{
    AspectRatio, EncodeConfig, EncodeTune, InterlaceMode, IntraVlcMode, Mpeg2Encoder, RateZone,
    VideoStandard as EncStandard,
};
use quark_mpeg2::filters::{FilterConfig, FilteredFrameSource};
use quark_mpeg2::tables::QuantMatrixPreset;
use quark_mpeg2::y4m::{AutoFrameSource, ScaleMode, probe_ffmpeg, probe_vspipe};

use crate::util::ensure_parent_dir;

/// Returns all built-in MPEG-2 quantization matrix presets (raster order, 64 entries each) as JSON.
pub fn get_quant_matrix_presets_json() -> String {
    let mut w = JsonWriter::new();
    w.object(|o| {
        o.field_array("presets", |a| {
            for &preset in QuantMatrixPreset::ALL {
                let (intra, non_intra) = preset.matrices();
                a.elem_object(|po| {
                    po.field("id", preset.id());
                    po.field("label", preset.label());
                    po.field("description", preset.description());
                    po.field("intra", &intra[..]);
                    po.field("nonIntra", &non_intra[..]);
                });
            }
        });
    });
    w.finish()
}

/// Probes for optional external decoder tools (`ffmpeg` and VapourSynth `vspipe`) and returns
/// runtime setup status JSON including the current OS for install guidance.
pub fn detect_encoder_tools_json(
    custom_ffmpeg: Option<&str>,
    custom_vspipe: Option<&str>,
) -> String {
    let ff = probe_ffmpeg(custom_ffmpeg);
    let vs = probe_vspipe(custom_vspipe);
    let mut w = JsonWriter::new();
    w.object(|o| {
        o.field("os", std::env::consts::OS);
        o.field_object("ffmpeg", |fo| {
            fo.field("available", ff.available);
            fo.field("path", ff.path.as_str());
            fo.field("version", ff.version.as_str());
        });
        o.field_object("vspipe", |vo| {
            vo.field("available", vs.available);
            vo.field("path", vs.path.as_str());
            vo.field("version", vs.version.as_str());
        });
    });
    w.finish()
}

/// Request payload for encoding a `.y4m`, `.vpy`, or any `ffmpeg`-readable video into `.m2v`.
#[derive(Debug, Clone)]
pub struct StudioEncodeRequest {
    pub input_path: String,
    pub output_path: String,
    pub standard: String,
    pub aspect: String,
    pub resolution: String,
    pub target_bitrate_kbps: u32,
    pub max_bitrate_kbps: u32,
    pub strict_mux_reserve_kbps: Option<u32>,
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
    pub psy_trellis: f32,
    pub mbtree: bool,
    pub joint_bi_me: bool,
    pub spectral_cqm: bool,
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
    pub filters: FilterConfig,
}

impl FromJson for StudioEncodeRequest {
    fn from_json(v: &JsonValue) -> Result<Self, String> {
        let input_path = v
            .get_str("inputPath")
            .ok_or_else(|| "missing `inputPath`".to_string())?
            .to_string();
        let output_path = v
            .get_str("outputPath")
            .ok_or_else(|| "missing `outputPath`".to_string())?
            .to_string();

        let parse_opt_matrix = |key: &str| -> Option<Vec<u8>> {
            v.get_array(key).map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_u64().map(|n| n.min(255) as u8))
                    .collect()
            })
        };

        let chapter_frames = v.get_array("chapterFrames").map_or_default(|arr| {
            arr.iter()
                .filter_map(|x| x.as_u64().map(|n| n as usize))
                .collect()
        });

        let zones = v.get_array("zones").map_or_default(|arr| {
            arr.iter()
                .filter_map(|z| {
                    let a = z.as_array()?;
                    if a.len() >= 3 {
                        Some((
                            a[0].as_u64()? as usize,
                            a[1].as_u64()? as usize,
                            a[2].as_f64()? as f32,
                        ))
                    } else {
                        None
                    }
                })
                .collect()
        });

        let opt_str = |key: &str| -> Option<String> {
            v.get_str(key)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
        };

        let def_f = FilterConfig::default();
        let filters = FilterConfig {
            stab_enabled: v.get_bool("stabEnabled").unwrap_or(def_f.stab_enabled),
            stab_max_shift: v
                .get_i64("stabMaxShift")
                .map_or(def_f.stab_max_shift, |n| n as i32),
            despot_enabled: v.get_bool("despotEnabled").unwrap_or(def_f.despot_enabled),
            despot_threshold: v
                .get_u64("despotThreshold")
                .map_or(def_f.despot_threshold, |n| n as u8),
            degrain_enabled: v
                .get_bool("degrainEnabled")
                .unwrap_or(def_f.degrain_enabled),
            degrain_th_sad: v
                .get_u64("degrainThSad")
                .map_or(def_f.degrain_th_sad, |n| n as u32),
            sharpen_strength: v
                .get_f64("sharpenStrength")
                .map_or(def_f.sharpen_strength, |n| n as f32),
            sharpen_overshoot: v
                .get_u64("sharpenOvershoot")
                .map_or(def_f.sharpen_overshoot, |n| n as u8),
            deband_enabled: v.get_bool("debandEnabled").unwrap_or(def_f.deband_enabled),
            deband_threshold: v
                .get_u64("debandThreshold")
                .map_or(def_f.deband_threshold, |n| n as u8),
            deband_range: v
                .get_u64("debandRange")
                .map_or(def_f.deband_range, |n| n as usize),
            deband_grain: v
                .get_u64("debandGrain")
                .map_or(def_f.deband_grain, |n| n as u8),
            brightness: v
                .get_i64("brightness")
                .map_or(def_f.brightness, |n| n as i32),
            contrast: v.get_f64("contrast").map_or(def_f.contrast, |n| n as f32),
            gamma: v.get_f64("gamma").map_or(def_f.gamma, |n| n as f32),
            saturation: v
                .get_f64("saturation")
                .map_or(def_f.saturation, |n| n as f32),
            broadcast_limiter: v
                .get_bool("broadcastLimiter")
                .unwrap_or(def_f.broadcast_limiter),
            chroma_shift_x: v
                .get_i64("chromaShiftX")
                .map_or(def_f.chroma_shift_x, |n| n as i32),
            chroma_shift_y: v
                .get_i64("chromaShiftY")
                .map_or(def_f.chroma_shift_y, |n| n as i32),
        };

        Ok(Self {
            input_path,
            output_path,
            standard: v.get_str("standard").unwrap_or("ntsc").to_string(),
            aspect: v.get_str("aspect").unwrap_or("16:9").to_string(),
            resolution: v.get_str("resolution").unwrap_or("full").to_string(),
            target_bitrate_kbps: v.get_u64("targetBitrateKbps").unwrap_or(4500) as u32,
            max_bitrate_kbps: v.get_u64("maxBitrateKbps").unwrap_or(8500) as u32,
            strict_mux_reserve_kbps: v
                .get("strictMuxReserveKbps")
                .map(|value| {
                    value
                        .as_u64()
                        .filter(|&n| n < u64::from(quark_mpeg2::encoder::DVD_TRANSPORT_KBPS))
                        .map(|n| n as u32)
                        .ok_or_else(|| {
                            "strictMuxReserveKbps must be a whole number from 0 to 10079"
                                .to_string()
                        })
                })
                .transpose()?,
            gop_size: v.get_u64("gopSize").unwrap_or(15) as usize,
            b_frames: v.get_u64("bFrames").unwrap_or(2) as usize,
            closed_gop: v.get_bool("closedGop").unwrap_or(false),
            tune: v.get_str("tune").unwrap_or("standard").to_string(),
            interlace: v.get_str("interlace").unwrap_or("progressive").to_string(),
            matrix: v.get_str("matrix").unwrap_or("hc-mpeg").to_string(),
            custom_intra_matrix: parse_opt_matrix("customIntraMatrix"),
            custom_non_intra_matrix: parse_opt_matrix("customNonIntraMatrix"),
            aq_strength: v.get_f64("aqStrength").unwrap_or(0.6) as f32,
            two_pass: v.get_bool("twoPass").unwrap_or(true),
            trellis: v.get_bool("trellis").unwrap_or(true),
            psy_trellis: v.get_f64("psyTrellis").unwrap_or(0.40) as f32,
            mbtree: v.get_bool("mbtree").unwrap_or(true),
            joint_bi_me: v.get_bool("jointBiMe").unwrap_or(true),
            spectral_cqm: v.get_bool("spectralCqm").unwrap_or(false),
            intra_vlc: v.get_str("intraVlc").unwrap_or("auto").to_string(),
            adaptive_b_frames: v.get_bool("adaptiveBFrames").unwrap_or(true),
            adaptive_matrix: v.get_bool("adaptiveMatrix").unwrap_or(true),
            intra_dc_precision: v.get_u64("intraDcPrecision").unwrap_or(2) as u8,
            scene_change_threshold: v.get_f64("sceneChangeThreshold").unwrap_or(0.35) as f32,
            search_range: v.get_i64("searchRange").unwrap_or(16) as i32,
            chapter_frames,
            zones,
            profile: v.get_bool("profile").unwrap_or(false),
            scale_mode: v.get_str("scaleMode").unwrap_or("stretch").to_string(),
            bt709_to_bt601: v.get_bool("bt709ToBt601").unwrap_or(true),
            ffmpeg_path: opt_str("ffmpegPath"),
            vspipe_path: opt_str("vspipePath"),
            scc_path: opt_str("sccPath"),
            filters,
        })
    }
}

/// Encodes a `.y4m`/`.vpy`/video file to a DVD-Video MPEG-2 `.m2v` elementary stream with streaming constant RAM.
pub fn encode_mpeg2_video_json(req: &StudioEncodeRequest) -> Result<String, String> {
    let input_path = Path::new(&req.input_path);
    let output_path = Path::new(&req.output_path);
    if !input_path.exists() {
        return Err(format!("input file not found: {}", input_path.display()));
    }
    ensure_parent_dir(output_path)?;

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
        "film" | "grain" => EncodeTune::Film,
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
    let matrix = QuantMatrixPreset::from_id(&req.matrix)
        .ok_or_else(|| format!("unsupported quant matrix preset `{}`", req.matrix))?;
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

    let custom_intra_matrix = parse_custom_matrix(req.custom_intra_matrix.as_deref(), true)?;
    let custom_non_intra_matrix =
        parse_custom_matrix(req.custom_non_intra_matrix.as_deref(), false)?;

    let cfg = EncodeConfig {
        standard,
        aspect,
        target_bitrate_bps: req.target_bitrate_kbps.saturating_mul(1000).max(200_000),
        max_bitrate_bps: req
            .max_bitrate_kbps
            .saturating_mul(1000)
            .clamp(500_000, 9_800_000),
        strict_mux_reserve_kbps: req.strict_mux_reserve_kbps,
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
        psy_trellis: req.psy_trellis.clamp(0.0, 2.0),
        mbtree: req.mbtree,
        joint_bi_me: req.joint_bi_me,
        spectral_cqm: req.spectral_cqm,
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
    let (target_w, target_h) = match (req.resolution.to_ascii_lowercase().as_str(), standard) {
        ("cropped" | "704" | "704x480" | "704x576", EncStandard::Pal25) => (704, 576),
        ("cropped" | "704" | "704x480" | "704x576", _) => (704, 480),
        ("half_d1" | "half" | "352" | "352x480" | "352x576", EncStandard::Pal25) => (352, 576),
        ("half_d1" | "half" | "352" | "352x480" | "352x576", _) => (352, 480),
        ("sif" | "352x240" | "352x288", EncStandard::Pal25) => (352, 288),
        ("sif" | "352x240" | "352x288", _) => (352, 240),
        (_, EncStandard::Pal25) => (720, 576),
        (_, _) => (720, 480),
    };

    let t0 = Instant::now();
    let mut reader = AutoFrameSource::open_auto(
        input_path,
        target_w,
        target_h,
        scale_mode,
        req.bt709_to_bt601,
        req.ffmpeg_path.as_deref(),
        req.vspipe_path.as_deref(),
    )
    .map_err(|e| format!("open video input: {e}"))?;
    let folder = output_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let staged =
        tempfile::NamedTempFile::new_in(folder).map_err(|e| format!("stage output: {e}"))?;
    let out_file = staged.as_file();
    let mut writer = BufWriter::with_capacity(256 * 1024, out_file);

    let encoder = Mpeg2Encoder::new(cfg);
    let stats = if req.filters.is_active() {
        let mut filtered = FilteredFrameSource::new(reader, req.filters);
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
        let raw_m2v = fs::read(staged.path()).map_err(|e| format!("read encoded .m2v: {e}"))?;
        let injected = quark_es::cc::inject_cc_into_mpeg2(&raw_m2v, &track)
            .map_err(|e| format!("inject Line-21 CC: {e}"))?;
        fs::write(staged.path(), &injected).map_err(|e| format!("write CC .m2v: {e}"))?;
        line21_cc_pairs = track.field1.len();
        final_bytes = injected.len();
    }

    staged
        .persist(output_path)
        .map_err(|e| format!("publish encoded video: {e}"))?;
    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let fps = if elapsed_ms > 0.0 {
        f64::from(u32::try_from(stats.frames_encoded).unwrap_or(u32::MAX)) / (elapsed_ms / 1000.0)
    } else {
        0.0
    };

    let mut w = JsonWriter::new();
    w.object(|o| {
        o.field("ok", true);
        o.field("outputPath", req.output_path.as_str());
        o.field("framesEncoded", stats.frames_encoded);
        o.field("iFrames", stats.i_frames);
        o.field("pFrames", stats.p_frames);
        o.field("bFrames", stats.b_frames);
        o.field("sceneCuts", stats.scene_cuts);
        o.field("totalBytes", final_bytes);
        o.field(
            "avgBitrateMbps",
            Fixed(f64::from(stats.avg_bitrate_bps) / 1_000_000.0, 3),
        );
        o.field(
            "peak1sBitrateMbps",
            Fixed(f64::from(stats.peak_1s_bitrate_bps) / 1_000_000.0, 3),
        );
        o.field("minVbvBits", stats.min_vbv_bits);
        o.field("maxVbvBits", stats.max_vbv_bits);
        o.field("vbvUnderflows", stats.vbv_underflows);
        o.field("vbvReencodes", stats.vbv_reencodes);
        o.field("avgQScale", Fixed(f64::from(stats.avg_q_scale), 3));
        o.field("avgPsnrY", Fixed(stats.avg_psnr_y, 3));
        o.field("elapsedMs", Fixed(elapsed_ms, 1));
        o.field("fps", Fixed(fps, 2));
        o.field("line21CcPairs", line21_cc_pairs);
        if let Some(p) = &stats.profile {
            o.field_object("profile", |po| {
                po.field("pass1WallMs", Fixed(p.pass1_wall_ms, 1));
                po.field("pass2WallMs", Fixed(p.pass2_wall_ms, 1));
                po.field("ioReadWallMs", Fixed(p.io_read_wall_ms, 1));
                po.field("vbvReencodeWallMs", Fixed(p.vbv_reencode_wall_ms, 1));
                po.field("autovlcWallMs", Fixed(p.autovlc_wall_ms, 1));
                po.field("meCpuMs", Fixed(p.me_cpu_ms, 1));
                po.field("mcFetchCpuMs", Fixed(p.mc_fetch_cpu_ms, 1));
                po.field("quantDctCpuMs", Fixed(p.quant_dct_cpu_ms, 1));
                po.field("trellisCpuMs", Fixed(p.trellis_cpu_ms, 1));
                po.field("rdoCpuMs", Fixed(p.rdo_cpu_ms, 1));
                po.field("vlcWriteCpuMs", Fixed(p.vlc_write_cpu_ms, 1));
            });
        }
    });
    Ok(w.finish())
}

fn parse_custom_matrix(opt: Option<&[u8]>, is_intra: bool) -> Result<Option<[u8; 64]>, String> {
    let Some(v) = opt else {
        return Ok(None);
    };
    if v.len() != 64 {
        return Err(format!(
            "custom {} matrix must have 64 entries, got {}",
            if is_intra { "intra" } else { "non-intra" },
            v.len()
        ));
    }
    let mut arr = [0u8; 64];
    arr.copy_from_slice(v);
    if is_intra {
        arr[0] = 8;
    }
    for x in &mut arr {
        *x = (*x).max(1);
    }
    Ok(Some(arr))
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
    ensure_parent_dir(out_path)?;
    fs::write(out_path, &injected).map_err(|e| format!("write {}: {e}", out_path.display()))?;
    let out_str = out_path.to_string_lossy();
    let mut w = JsonWriter::new();
    w.object(|o| {
        o.field("ok", true);
        o.field("outputPath", out_str.as_ref());
        o.field("captionPairs", track.field1.len());
        o.field("totalBytes", injected.len());
    });
    Ok(w.finish())
}

/// Extracts DVD-Video Line-21 Closed Captions from an `.m2v` file into a `.scc` file.
pub fn extract_line21_cc_json(m2v_path: &Path, out_scc_path: &Path) -> Result<String, String> {
    let m2v = fs::read(m2v_path).map_err(|e| format!("read {}: {e}", m2v_path.display()))?;
    let (f1, f2) = quark_es::cc::detect_mpeg2_line21_cc(&m2v);
    let scc = quark_es::cc::extract_scc_from_mpeg2(&m2v);
    ensure_parent_dir(out_scc_path)?;
    fs::write(out_scc_path, &scc).map_err(|e| format!("write {}: {e}", out_scc_path.display()))?;
    let out_str = out_scc_path.to_string_lossy();
    let mut w = JsonWriter::new();
    w.object(|o| {
        o.field("ok", true);
        o.field("outputPath", out_str.as_ref());
        o.field("field1", f1);
        o.field("field2", f2);
        o.field("totalBytes", scc.len());
    });
    Ok(w.finish())
}
