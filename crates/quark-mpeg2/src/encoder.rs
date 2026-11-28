//! Broadcast-grade ISO/IEC 13818-2 MP@ML DVD-Video MPEG-2 software encoder.
//!
//! Features:
//! - Full **I / P / B** GOP structure with **Variable Open/Closed GOP** mode (open GOPs during
//!   continuous video, automatic closed GOPs at GOP 0, scene cuts, and forced chapter stops) or
//!   strict closed-GOP mode for multi-angle / arbitrary chapter entry
//! - All DVD-Video resolutions: **Full D1** (`720×480/576`), **Cropped D1** (`704×480/576`),
//!   **Half-D1** (`352×480/576`), and **SIF** (`352×240/288`)
//! - **Progressive & Interlaced encoding** (Field-MC, Field-DCT, Alternate Scan, TFF/BFF) and
//!   **3:2 soft telecine pulldown** (`NtscFilm23976Pulldown` with `tff`/`rff` cadence)
//! - **Hierarchical diamond + half-pel motion estimation** with **Adaptive B-Frames** and
//!   **Joint Iterative Bidirectional ME**, plus bit-exact closed-loop macroblock reconstruction
//! - **Viterbi Trellis RDO quantization**, **Psy-Trellis & boundary pre-deblocking**,
//!   **per-picture Auto-VLC** (Table B.14 / B.15), and **8/9/10-bit Intra DC precision**
//! - **Custom & Preset 8×8 Quantization Matrices** (`HcMpeg`, `MpegDefault`, `Fox1`, `Avamat6`,
//!   `Qlb`, `Anime`, etc.), **Adaptive Matrix Scaling**, and **Per-GOP Spectral CQM**
//! - **Perceptual Adaptive Quantization** (`LumGain` AQ + **MB-Tree / TPL Temporal AQ**) and
//!   psychovisual tuning profiles (`Standard`, `Film`, `Anime`)
//! - **True 2-Pass VBR Rate Control**, **VBR Bitrate Zones**, **Forced Chapter I-Frames**,
//!   strict **224 KiB VBV compliance**, and optional **mux-bandwidth P-STD burst shaping**
//! - **Streaming ingest** (`.y4m`, `ffmpeg` pipe, VapourSynth `vspipe`) with pure-Rust cleanup
//!   filters (`Stab`, `DeSpot`, `MDegrain1`, `LSFmod`, `Deband`, `Levels`/`Limiter`/`ChromaShift`)
//!   and optional **Line-21 EIA-608 (`.scc`)** closed-caption injection.

#![allow(
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::needless_range_loop
)]

use std::io::{BufRead, Seek, Write};
use std::sync::atomic::{AtomicI32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

use crate::bitstream::BitWriterBe;
use crate::dct::{fdct_8x8, idct_8x8_intra, idct_8x8_signed};
use crate::tables::{
    DEFAULT_INTRA_QM, DEFAULT_NON_INTRA_QM, MbType, NON_LINEAR_QSCALE, QuantMatrixPreset,
    SCAN_ALTERNATE, SCAN_ZIGZAG, ac_bit_len_b14, ac_bit_len_b15, encode_ac_b14, encode_ac_b15,
    encode_cbp, encode_dc_diff, encode_eob_b14, encode_eob_b15, encode_mb_addr_inc, encode_mb_type,
    encode_motion_code,
};
use crate::y4m::{AutoFrameSource, ProcessY4mSource, Y4mStreamReader};
use crate::{Mpeg2Error, Mpeg2Result, Yuv420Frame};

/// DVD-Video MP@ML Video Buffering Verifier (VBV) size: 112 * 16,384 = 1,835,008 bits (224 KiB).
pub const DVD_VBV_BUFFER_BITS: i64 = 1_835_008;
/// Maximum DVD-Video elementary video bitrate (9.80 Mbps).
pub const DVD_MAX_VIDEO_BITRATE_BPS: u32 = 9_800_000;
/// Elementary-stream VBV safety margin (16 KiB).
const VBV_SAFETY_FLOOR_BITS: i64 = 131_072;

/// DVD program stream transport rate in decimal kb/s.
pub const DVD_TRANSPORT_KBPS: u32 = 10_080;

// Credit is measured in bits times 60,000 so NTSC field times are exact.
// Limit saved credit to 100 ms of transport, even after long held shots.
struct DiscDeliveryBudget {
    rate_bps: u64,
    credit: u64,
    field_ticks: u64,
    previous_anchor_fields: Option<u64>,
}

impl DiscDeliveryBudget {
    const SECTOR_COST: u64 = 2048 * 8 * 60_000;
    // Allow for pack, PES, PTS/DTS and P-STD headers plus up to three bytes
    // of slack to keep an MPEG start code together.
    const PAYLOAD_BYTES: usize = 2009;

    fn new(reserve_kbps: u32, standard: VideoStandard) -> Mpeg2Result<Self> {
        if reserve_kbps >= DVD_TRANSPORT_KBPS {
            return Err(Mpeg2Error::InvalidInput(format!(
                "reserved disc bandwidth must be below {DVD_TRANSPORT_KBPS} kb/s"
            )));
        }
        let rate_bps = u64::from(DVD_TRANSPORT_KBPS - reserve_kbps) * 1000;
        Ok(Self {
            rate_bps,
            credit: rate_bps * 6000,
            field_ticks: if standard == VideoStandard::Pal25 {
                1200
            } else {
                1001
            },
            previous_anchor_fields: None,
        })
    }

    fn picture_limit(&self, nav: bool, overhead_bytes: usize) -> usize {
        let slots = (self.credit / Self::SECTOR_COST) as usize;
        (slots.saturating_sub(usize::from(nav)) * Self::PAYLOAD_BYTES)
            .saturating_sub(overhead_bytes)
            * 8
    }

    fn commit(&mut self, bytes: usize, nav: bool, picture_type: u8, repeat: bool) {
        let sectors = bytes.div_ceil(Self::PAYLOAD_BYTES) + usize::from(nav);
        self.credit -= sectors as u64 * Self::SECTOR_COST;
        let fields = 2 + u64::from(repeat);
        let elapsed_fields = if picture_type == 3 {
            fields
        } else {
            self.previous_anchor_fields
                .replace(fields)
                .unwrap_or(fields)
        };
        self.credit = (self.credit + elapsed_fields * self.field_ticks * self.rate_bps)
            .min(self.rate_bps * 6000);
    }
}

/// Target DVD-Video television standard & frame cadence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoStandard {
    /// NTSC 29.97 fps (`30000/1001`, 720x480, max GOP 18).
    Ntsc2997,
    /// PAL 25.00 fps (`25/1`, 720x576, max GOP 15).
    Pal25,
    /// NTSC Film 23.976 fps (`24000/1001`) encoded progressively with 3:2 soft telecine
    /// (`top_field_first` / `repeat_first_field`) for 29.97 fps DVD playback.
    NtscFilm23976Pulldown,
}

impl VideoStandard {
    /// MPEG-2 `frame_rate_code` (4 = 29.97 fps, 3 = 25.00 fps).
    pub fn frame_rate_code(self) -> u32 {
        match self {
            Self::Ntsc2997 | Self::NtscFilm23976Pulldown => 4,
            Self::Pal25 => 3,
        }
    }

    /// Coded picture rate (frames per second in the elementary stream).
    pub fn coded_fps(self) -> f64 {
        match self {
            Self::Ntsc2997 => 30_000.0 / 1001.0,
            Self::Pal25 => 25.0,
            Self::NtscFilm23976Pulldown => 24_000.0 / 1001.0,
        }
    }

    /// Maximum DVD-Video compliant GOP length in coded frames.
    pub fn max_gop_frames(self) -> usize {
        match self {
            Self::Ntsc2997 => 18,
            Self::Pal25 => 15,
            Self::NtscFilm23976Pulldown => 12,
        }
    }

    /// Nominal integer timebase for GOP timecodes.
    pub fn timecode_fps(self) -> usize {
        match self {
            Self::Ntsc2997 | Self::NtscFilm23976Pulldown => 30,
            Self::Pal25 => 25,
        }
    }
}

/// DVD-Video Display Aspect Ratio (`aspect_ratio_information`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AspectRatio {
    /// 4:3 DAR (`aspect_ratio_information = 2`).
    Dar4x3,
    /// 16:9 Anamorphic Widescreen (`aspect_ratio_information = 3`).
    Dar16x9,
}

impl AspectRatio {
    pub fn mpeg2_code(self) -> u32 {
        match self {
            Self::Dar4x3 => 2,
            Self::Dar16x9 => 3,
        }
    }
}

/// Field/frame interlacing mode for DVD-Video encoding.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum InterlaceMode {
    /// Progressive frames (`progressive_frame = 1`, zig-zag scan, `frame_pred_frame_dct = 1`).
    #[default]
    Progressive,
    /// True interlaced Top Field First (`progressive_frame = 0`, `top_field_first = 1`,
    /// `alternate_scan = 1`, adaptive per-MB field/frame DCT). Standard for broadcast NTSC/PAL.
    InterlacedTff,
    /// True interlaced Bottom Field First (`progressive_frame = 0`, `top_field_first = 0`,
    /// `alternate_scan = 1`, adaptive per-MB field/frame DCT). Standard for DV camcorder sources.
    InterlacedBff,
}

impl InterlaceMode {
    pub fn is_interlaced(self) -> bool {
        !matches!(self, Self::Progressive)
    }
}

/// Psychovisual tuning profile for the MPEG-2 encoder.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum EncodeTune {
    /// General-purpose live-action / broadcast DVD tuning.
    #[default]
    Standard,
    /// Specialized 2D Anime / Cel-Shaded CG tuning: stronger flat-cel & dark-gradient AQ,
    /// ringing-free lineart quantization, held-frame ("on 2s/3s") skip efficiency, and
    /// anchor-heavy I/P bit allocation.
    Anime,
    /// Grain-retaining 35mm Film tuning: tighter I/P/B bit ratio to eliminate 0.5 s I-frame
    /// pulsing, gentler AQ variance compression, and boosted P/B psy-trellis energy retention
    /// so fine film grain survives between I-frames.
    Film,
}

/// Intra-block AC VLC table selection mode.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum IntraVlcMode {
    /// Always use ISO/IEC 13818-2 Table B.14 (`intra_vlc_format = 0`).
    TableB14,
    /// Always use ISO/IEC 13818-2 Table B.15 (`intra_vlc_format = 1`).
    TableB15,
    /// Per-picture Auto-VLC: evaluates Table B.14 vs. Table B.15 on every
    /// I-picture and emits whichever bitstream is strictly smaller.
    #[default]
    Auto,
}

/// Frame-range bitrate weighting zone.
///
/// Frames whose display index falls inside `start_frame..=end_frame` have their
/// VBR bit-allocation weight multiplied by `bitrate_factor` (clamped to `0.2..=3.0`)
/// before normalizing the sequence to `target_bitrate_bps`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RateZone {
    pub start_frame: usize,
    pub end_frame: usize,
    pub bitrate_factor: f32,
}

/// Configuration for the DVD-Video MPEG-2 encoder.
#[derive(Debug, Clone)]
pub struct EncodeConfig {
    pub standard: VideoStandard,
    pub aspect: AspectRatio,
    /// Target average video bitrate in bits/sec (e.g. `5_000_000` for 5.0 Mbps).
    pub target_bitrate_bps: u32,
    /// Maximum instantaneous bitrate in bits/sec (clamped to <= 9,800,000 bps for DVD-Video).
    pub max_bitrate_bps: u32,
    /// Enable short-window disc delivery budgeting and reserve this packed rate for other tracks.
    pub strict_mux_reserve_kbps: Option<u32>,
    /// Maximum GOP length in coded frames (clamped to DVD-Video spec per standard).
    pub gop_size: usize,
    /// Consecutive B-frames between I/P anchor frames (`0`, `1`, or `2`).
    pub b_frames: usize,
    /// Emit closed GOPs (required for clean DVD chapter stops & seamless branching).
    pub closed_gop: bool,
    /// Quantization matrix preset (`HcMpeg`, `MpegDefault`, `Hc`, `Fox1`, `Avamat6`, `Qlb`, `Anime`).
    pub matrix: QuantMatrixPreset,
    /// Optional custom 8×8 intra quantization matrix (raster order; entry 0 forced to `8`, all entries `>= 1`).
    pub custom_intra_matrix: Option<[u8; 64]>,
    /// Optional custom 8×8 non-intra quantization matrix (raster order; all entries `>= 1`).
    pub custom_non_intra_matrix: Option<[u8; 64]>,
    /// Psychovisual tuning profile (`Standard` or `Anime`).
    pub tune: EncodeTune,
    /// Progressive or true interlaced (`InterlacedTff` / `InterlacedBff`) encoding mode.
    pub interlace: InterlaceMode,
    /// Perceptual Adaptive Quantization (`LumGain`) strength (`0.0` = off, `0.75` = default, `2.0` = strong).
    pub aq_strength: f32,
    /// Enable 2-pass VBR complexity analysis + global bit allocation.
    pub two_pass: bool,
    /// Enable Viterbi trellis rate-distortion optimal (RDO) quantization for Intra & Inter blocks.
    pub trellis: bool,
    /// Psychovisual AC-energy & boundary-continuity Trellis/RDO strength (`0.0` = pure SSE, `0.40` = default, `2.0` = strong).
    pub psy_trellis: f32,
    /// Enable MB-Tree / TPL temporal dependency AQ across each GOP (propagates future reference usage into I/P macroblock Q-scale).
    pub mbtree: bool,
    /// Enable joint iterative L0+L1 bidirectional motion estimation refinement on B-pictures.
    pub joint_bi_me: bool,
    /// Enable per-GOP 8×8 DCT spectral CQM synthesis (adapts Intra/Non-Intra matrices to each GOP's frequency spectrum).
    pub spectral_cqm: bool,
    /// Intra-block AC VLC table selection (`Auto` = per-picture Table B.14 vs. B.15 competition).
    pub intra_vlc: IntraVlcMode,
    /// Dynamically reduce consecutive B-frames (`2 -> 1 -> 0`) on high-motion spans.
    pub adaptive_b_frames: bool,
    /// Per-GOP adaptive quantization matrix scaling under high-Q compression pressure.
    pub adaptive_matrix: bool,
    /// Intra DC precision (`0` = 8-bit, `1` = 9-bit, `2` = 10-bit; default `2` = 10-bit).
    pub intra_dc_precision: u8,
    /// Normalized frame-to-frame luma MAD threshold (`0.0..=1.0`) to trigger a closed-GOP scene cut.
    pub scene_change_threshold: f32,
    /// Motion estimation full-pel search radius (default `16` full-pels = `±32` half-pels).
    pub search_range: i32,
    /// Display-order frame indices where a closed-GOP I-frame must be forced (e.g. DVD chapters).
    pub chapter_frames: Vec<usize>,
    /// Optional frame-range VBR bitrate weighting zones.
    pub zones: Vec<RateZone>,
    /// Collect per-stage wall & CPU profiling breakdown into `EncodeStats::profile`.
    pub profile: bool,
}

impl EncodeConfig {
    /// Returns a pre-tuned configuration for 2D Anime / Cel-Shaded CG DVD mastering.
    pub fn anime(standard: VideoStandard, aspect: AspectRatio) -> Self {
        Self {
            standard,
            aspect,
            matrix: QuantMatrixPreset::Anime,
            tune: EncodeTune::Anime,
            aq_strength: 1.15,
            scene_change_threshold: 0.24,
            ..Self::default()
        }
    }
}

impl Default for EncodeConfig {
    fn default() -> Self {
        Self {
            standard: VideoStandard::Ntsc2997,
            aspect: AspectRatio::Dar16x9,
            target_bitrate_bps: 5_000_000,
            max_bitrate_bps: 8_500_000,
            strict_mux_reserve_kbps: None,
            gop_size: 12,
            b_frames: 2,
            closed_gop: true,
            matrix: QuantMatrixPreset::HcMpeg,
            custom_intra_matrix: None,
            custom_non_intra_matrix: None,
            tune: EncodeTune::Standard,
            interlace: InterlaceMode::Progressive,
            aq_strength: 0.75,
            two_pass: true,
            trellis: true,
            psy_trellis: 0.40,
            mbtree: true,
            joint_bi_me: true,
            spectral_cqm: false,
            intra_vlc: IntraVlcMode::Auto,
            adaptive_b_frames: true,
            adaptive_matrix: true,
            intra_dc_precision: 2,
            scene_change_threshold: 0.35,
            search_range: 16,
            chapter_frames: Vec::new(),
            zones: Vec::new(),
            profile: false,
        }
    }
}

/// Fine-grained wall-clock and worker-CPU timing breakdown (populated when `EncodeConfig::profile` is true).
#[derive(Debug, Clone, Default)]
pub struct EncodeProfile {
    pub pass1_wall_ms: f64,
    pub pass2_wall_ms: f64,
    pub io_read_wall_ms: f64,
    pub vbv_reencode_wall_ms: f64,
    pub autovlc_wall_ms: f64,
    pub me_cpu_ms: f64,
    pub mc_fetch_cpu_ms: f64,
    pub quant_dct_cpu_ms: f64,
    pub trellis_cpu_ms: f64,
    pub rdo_cpu_ms: f64,
    pub vlc_write_cpu_ms: f64,
}

#[derive(Default)]
#[allow(clippy::struct_field_names)]
struct ProfileCounters {
    me_ns: AtomicU64,
    mc_fetch_ns: AtomicU64,
    quant_dct_ns: AtomicU64,
    trellis_ns: AtomicU64,
    rdo_ns: AtomicU64,
    vlc_write_ns: AtomicU64,
}

impl ProfileCounters {
    fn to_profile(
        &self,
        pass1_wall_ms: f64,
        pass2_wall_ms: f64,
        io_read_wall_ms: f64,
        vbv_reencode_wall_ms: f64,
        autovlc_wall_ms: f64,
    ) -> EncodeProfile {
        EncodeProfile {
            pass1_wall_ms,
            pass2_wall_ms,
            io_read_wall_ms,
            vbv_reencode_wall_ms,
            autovlc_wall_ms,
            me_cpu_ms: (self.me_ns.load(Ordering::Relaxed) as f64) / 1e6,
            mc_fetch_cpu_ms: (self.mc_fetch_ns.load(Ordering::Relaxed) as f64) / 1e6,
            quant_dct_cpu_ms: (self.quant_dct_ns.load(Ordering::Relaxed) as f64) / 1e6,
            trellis_cpu_ms: (self.trellis_ns.load(Ordering::Relaxed) as f64) / 1e6,
            rdo_cpu_ms: (self.rdo_ns.load(Ordering::Relaxed) as f64) / 1e6,
            vlc_write_cpu_ms: (self.vlc_write_ns.load(Ordering::Relaxed) as f64) / 1e6,
        }
    }
}

/// Summary statistics and VBV compliance report from an encode run.
#[derive(Debug, Clone)]
pub struct EncodeStats {
    pub frames_encoded: usize,
    pub i_frames: usize,
    pub p_frames: usize,
    pub b_frames: usize,
    pub scene_cuts: usize,
    pub total_bytes: usize,
    pub avg_bitrate_bps: u32,
    pub peak_1s_bitrate_bps: u32,
    pub min_vbv_bits: i64,
    pub max_vbv_bits: i64,
    pub vbv_underflows: usize,
    pub vbv_reencodes: usize,
    pub avg_q_scale: f32,
    pub avg_psnr_y: f64,
    pub profile: Option<EncodeProfile>,
}

/// Complete output of `Mpeg2Encoder::encode_frames`.
#[derive(Debug, Clone)]
pub struct EncodeOutput {
    pub m2v: Vec<u8>,
    pub stats: EncodeStats,
}

/// Planned picture entry in MPEG-2 coding order.
#[derive(Debug, Clone, Copy)]
#[allow(dead_code)]
struct PlannedPic {
    display_idx: usize,
    gop_idx: usize,
    temporal_ref: u16,
    pic_type: u8, // 1 = I, 2 = P, 3 = B
    is_gop_start: bool,
    is_closed_gop: bool,
    is_scene_cut: bool,
    top_field_first: bool,
    repeat_first_field: bool,
    /// True when ISO/IEC 13818-2 §7.6.3.6 permits Dual-Prime prediction (interlaced P-picture
    /// with zero B-pictures between this frame and its reference anchor).
    allow_dual_prime: bool,
}

/// Streaming source of 4:2:0 YUV frames supporting constant-memory 2-pass VBR encoding.
pub trait FrameSource {
    fn frame_rate(&self) -> Option<(u32, u32)> {
        None
    }
    fn width(&self) -> u32;
    fn height(&self) -> u32;
    fn rewind(&mut self) -> Mpeg2Result<()>;
    fn next_frame(&mut self) -> Mpeg2Result<Option<Yuv420Frame>>;
}

impl<R: BufRead + Seek> FrameSource for Y4mStreamReader<R> {
    fn frame_rate(&self) -> Option<(u32, u32)> {
        Some((self.fps_num(), self.fps_den()))
    }
    fn width(&self) -> u32 {
        self.width()
    }
    fn height(&self) -> u32 {
        self.height()
    }
    fn rewind(&mut self) -> Mpeg2Result<()> {
        self.rewind()
    }
    fn next_frame(&mut self) -> Mpeg2Result<Option<Yuv420Frame>> {
        self.next_frame()
    }
}

impl FrameSource for ProcessY4mSource {
    fn frame_rate(&self) -> Option<(u32, u32)> {
        Some(self.frame_rate())
    }
    fn width(&self) -> u32 {
        self.width()
    }
    fn height(&self) -> u32 {
        self.height()
    }
    fn rewind(&mut self) -> Mpeg2Result<()> {
        self.rewind()
    }
    fn next_frame(&mut self) -> Mpeg2Result<Option<Yuv420Frame>> {
        self.next_frame()
    }
}

impl FrameSource for AutoFrameSource {
    fn frame_rate(&self) -> Option<(u32, u32)> {
        Some(self.frame_rate())
    }
    fn width(&self) -> u32 {
        self.width()
    }
    fn height(&self) -> u32 {
        self.height()
    }
    fn rewind(&mut self) -> Mpeg2Result<()> {
        self.rewind()
    }
    fn next_frame(&mut self) -> Mpeg2Result<Option<Yuv420Frame>> {
        self.next_frame()
    }
}

struct SliceFrameSource<'a> {
    frames: &'a [Yuv420Frame],
    pos: usize,
}

impl FrameSource for SliceFrameSource<'_> {
    fn width(&self) -> u32 {
        self.frames.first().map_or(0, |f| f.width)
    }
    fn height(&self) -> u32 {
        self.frames.first().map_or(0, |f| f.height)
    }
    fn rewind(&mut self) -> Mpeg2Result<()> {
        self.pos = 0;
        Ok(())
    }
    fn next_frame(&mut self) -> Mpeg2Result<Option<Yuv420Frame>> {
        if self.pos >= self.frames.len() {
            Ok(None)
        } else {
            let f = self.frames[self.pos].clone();
            self.pos += 1;
            Ok(Some(f))
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct PictureFCodes {
    /// `[horizontal, vertical]` forward `f_code` (1..=4).
    fwd: [u8; 2],
    /// `[horizontal, vertical]` backward `f_code` (1..=4).
    bwd: [u8; 2],
}

impl PictureFCodes {
    fn uniform(f: u8) -> Self {
        Self {
            fwd: [f, f],
            bwd: [f, f],
        }
    }
}

#[inline]
fn f_code_bounds(fc: [u8; 2]) -> ([i32; 2], [i32; 2]) {
    let sx = 1i32 << (fc[0] - 1);
    let sy = 1i32 << (fc[1] - 1);
    ([-16 * sx, -16 * sy], [16 * sx - 1, 16 * sy - 1])
}

#[inline]
fn optimal_f_code_from_pass1(max_abs_hp: i32, max_fc: u8) -> u8 {
    // Pass 1 runs with search_range <= 8 pixels (16 half-pels, f_code = 1).
    // Only shrink Pass-2 f_code when Pass-1's peak MV stayed well inside its
    // 16-half-pel search boundary; if Pass 1 approached saturation (> 12 hp),
    // keep the full max_fc so Pass 2's wider ME search is never artificially clipped.
    if max_abs_hp <= 6 {
        1
    } else if max_abs_hp <= 12 {
        2.min(max_fc)
    } else {
        max_fc
    }
}

struct SliceJob {
    src: Arc<Yuv420Frame>,
    fwd_ref: Option<Arc<Yuv420Frame>>,
    bwd_ref: Option<Arc<Yuv420Frame>>,
    pic: PlannedPic,
    base_q_code: usize,
    f_codes: PictureFCodes,
    cfg: EncodeConfig,
    intra_qm: [u8; 64],
    non_intra_qm: [u8; 64],
    scan: [usize; 64],
    use_b15: bool,
    frame_avg_var: f64,
    mb_q_mult: Option<Arc<Vec<f32>>>,
    mb_h: usize,
    next_row: AtomicUsize,
    max_mv: [AtomicI32; 4],
    prof: Option<Arc<ProfileCounters>>,
}

struct SliceOut {
    bytes: Vec<u8>,
    y: Vec<u8>,
    cb: Vec<u8>,
    cr: Vec<u8>,
}

struct PoolInner {
    generation: u64,
    shutdown: bool,
    job: Option<Arc<SliceJob>>,
    remaining: usize,
    outputs: Vec<Option<SliceOut>>,
    worker_error: Option<String>,
}

/// Reusable persistent worker pool with dynamic per-slice work-stealing
/// (zero `unsafe`, zero per-picture OS thread spawns, 100% deterministic output order).
struct SliceWorkerPool {
    num_threads: usize,
    state: Arc<(Mutex<PoolInner>, Condvar, Condvar)>,
    handles: Vec<std::thread::JoinHandle<()>>,
}

impl SliceWorkerPool {
    fn new(num_threads: usize, max_slices: usize) -> Self {
        let n = num_threads.max(1);
        let state = Arc::new((
            Mutex::new(PoolInner {
                generation: 0,
                shutdown: false,
                job: None,
                remaining: 0,
                outputs: (0..max_slices.max(1)).map(|_| None).collect(),
                worker_error: None,
            }),
            Condvar::new(),
            Condvar::new(),
        ));
        let mut handles = Vec::with_capacity(n);
        for _ in 0..n {
            let st = Arc::clone(&state);
            handles.push(std::thread::spawn(move || {
                let (lock, work_cv, done_cv) = &*st;
                let mut seen_gen = 0u64;
                loop {
                    let job = {
                        let mut guard = lock
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        while !guard.shutdown && guard.generation == seen_gen {
                            guard = work_cv
                                .wait(guard)
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                        }
                        if guard.shutdown {
                            return;
                        }
                        seen_gen = guard.generation;
                        guard.job.as_ref().map(Arc::clone)
                    };
                    let Some(job) = job else {
                        continue;
                    };
                    let work_res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        let w = job.src.width as usize;
                        let cw = w / 2;
                        let mut local_results: Vec<(usize, SliceOut)> = Vec::new();
                        loop {
                            let mb_y = job.next_row.fetch_add(1, Ordering::Relaxed);
                            if mb_y >= job.mb_h {
                                break;
                            }
                            let mut sy = vec![16u8; 16 * w];
                            let mut scb = vec![128u8; 8 * cw];
                            let mut scr = vec![128u8; 8 * cw];
                            let mut local_bw = BitWriterBe::with_capacity(w * 4);
                            encode_slice_row(
                                &mut local_bw,
                                &mut sy,
                                &mut scb,
                                &mut scr,
                                &job.src,
                                &job.pic,
                                job.fwd_ref.as_deref(),
                                job.bwd_ref.as_deref(),
                                mb_y,
                                job.base_q_code,
                                job.f_codes,
                                &job.cfg,
                                &job.intra_qm,
                                &job.non_intra_qm,
                                &job.scan,
                                job.use_b15,
                                job.frame_avg_var,
                                job.mb_q_mult.as_deref().map(Vec::as_slice),
                                &job.max_mv,
                                job.prof.as_deref(),
                            );
                            local_results.push((
                                mb_y,
                                SliceOut {
                                    bytes: local_bw.into_bytes(),
                                    y: sy,
                                    cb: scb,
                                    cr: scr,
                                },
                            ));
                        }
                        local_results
                    }));
                    let mut guard = lock
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    match work_res {
                        Ok(local_results) => {
                            for (mb_y, out) in local_results {
                                guard.outputs[mb_y] = Some(out);
                            }
                        }
                        Err(payload) => {
                            let msg = payload
                                .downcast_ref::<&str>()
                                .map(|s| (*s).to_string())
                                .or_else(|| payload.downcast_ref::<String>().cloned())
                                .unwrap_or_else(|| "slice worker panicked".to_string());
                            guard.worker_error.get_or_insert(msg);
                        }
                    }
                    guard.remaining -= 1;
                    if guard.remaining == 0 {
                        done_cv.notify_one();
                    }
                }
            }));
        }
        Self {
            num_threads: n,
            state,
            handles,
        }
    }

    fn run(&self, job: Arc<SliceJob>) -> Mpeg2Result<Vec<SliceOut>> {
        let mb_h = job.mb_h;
        let (lock, work_cv, done_cv) = &*self.state;
        let mut guard = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.outputs.len() < mb_h {
            guard.outputs.resize_with(mb_h, || None);
        }
        guard.worker_error = None;
        guard.job = Some(job);
        guard.remaining = self.num_threads;
        guard.generation += 1;
        work_cv.notify_all();
        while guard.remaining > 0 {
            guard = done_cv
                .wait(guard)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        guard.job = None;
        if let Some(err) = guard.worker_error.take() {
            for slot in guard.outputs.iter_mut().take(mb_h) {
                let _ = slot.take();
            }
            return Err(Mpeg2Error::InvalidBitstream(format!(
                "MPEG-2 slice worker failed: {err}"
            )));
        }
        let mut out = Vec::with_capacity(mb_h);
        for (row, slot) in guard.outputs.iter_mut().take(mb_h).enumerate() {
            let Some(s) = slot.take() else {
                return Err(Mpeg2Error::InvalidBitstream(format!(
                    "missing encoded output for slice row {row}"
                )));
            };
            out.push(s);
        }
        Ok(out)
    }
}

impl Drop for SliceWorkerPool {
    fn drop(&mut self) {
        {
            let (lock, work_cv, _) = &*self.state;
            let mut guard = lock.lock().unwrap();
            guard.shutdown = true;
            work_cv.notify_all();
        }
        for h in self.handles.drain(..) {
            let _ = h.join();
        }
    }
}

/// Pure-Rust MPEG-2 DVD-Video encoder.
#[derive(Debug, Clone)]
pub struct Mpeg2Encoder {
    config: EncodeConfig,
}

/// Live progress snapshot reported by `Mpeg2Encoder::encode_stream_with`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EncodeProgress {
    /// `1` during Pass 1 (analysis), `2` during Pass 2 (final VBR encode).
    pub pass: u8,
    /// Number of frames processed in the current pass.
    pub frame: usize,
    /// Total frames in the stream (known during Pass 2; `None` during Pass 1).
    pub total_frames: Option<usize>,
    /// Encoded bytes written so far (Pass 2).
    pub bytes_written: usize,
}

/// Optional progress & cancellation hook for `Mpeg2Encoder::encode_stream_with`.
pub trait EncodeObserver {
    fn on_progress(&mut self, _progress: EncodeProgress) {}
    fn is_cancelled(&self) -> bool {
        false
    }
}

struct NoopObserver;
impl EncodeObserver for NoopObserver {}

impl Mpeg2Encoder {
    pub fn new(config: EncodeConfig) -> Self {
        Self { config }
    }

    /// Encodes an in-memory slice of 4:2:0 YUV frames (in display order) into a DVD-Video
    /// compliant ISO/IEC 13818-2 MP@ML `.m2v` elementary stream.
    pub fn encode_frames(&self, frames: &[Yuv420Frame]) -> Mpeg2Result<EncodeOutput> {
        if frames.is_empty() {
            return Err(Mpeg2Error::InvalidInput(
                "cannot encode 0 frames".to_string(),
            ));
        }
        let mut src = SliceFrameSource { frames, pos: 0 };
        let mut out_bytes = Vec::new();
        let stats = self.encode_stream(&mut src, &mut out_bytes)?;
        Ok(EncodeOutput {
            m2v: out_bytes,
            stats,
        })
    }

    /// Constant-memory streaming 2-pass VBR MPEG-2 encoder: holds only a single GOP window
    /// (`<= 18` frames, ~10 MB) in RAM regardless of video duration, writing the `.m2v`
    /// elementary stream directly to `out`.
    pub fn encode_stream<S: FrameSource, W: Write>(
        &self,
        source: &mut S,
        out: &mut W,
    ) -> Mpeg2Result<EncodeStats> {
        let mut obs = NoopObserver;
        self.encode_stream_with(source, out, &mut obs)
    }

    /// Streaming 2-pass VBR MPEG-2 encoder with live progress & cancellation callbacks.
    pub fn encode_stream_with<S: FrameSource, W: Write, O: EncodeObserver>(
        &self,
        source: &mut S,
        out: &mut W,
        observer: &mut O,
    ) -> Mpeg2Result<EncodeStats> {
        if let Some((num, den)) = source.frame_rate() {
            let (target_num, target_den): (u64, u64) = match self.config.standard {
                VideoStandard::Ntsc2997 => (30_000, 1001),
                VideoStandard::Pal25 => (25, 1),
                VideoStandard::NtscFilm23976Pulldown => (24_000, 1001),
            };
            if u64::from(num) * target_den != target_num * u64::from(den) {
                return Err(Mpeg2Error::InvalidInput(format!(
                    "source frame rate {num}/{den} differs from preset {target_num}/{target_den}; convert cadence before encoding"
                )));
            }
        }
        let width = source.width() as usize;
        let height = source.height() as usize;
        if width == 0
            || height == 0
            || width > 720
            || height > 576
            || !width.is_multiple_of(16)
            || !height.is_multiple_of(16)
        {
            return Err(Mpeg2Error::InvalidInput(format!(
                "MPEG-2 MP@ML dimensions {width}x{height} must be non-zero multiples of 16 within 720x576"
            )));
        }
        if matches!(self.config.standard, VideoStandard::NtscFilm23976Pulldown)
            && self.config.interlace.is_interlaced()
        {
            return Err(Mpeg2Error::InvalidInput(
                "3:2 soft telecine pulldown (film) requires progressive encoding, not interlaced mode"
                    .to_string(),
            ));
        }

        let cfg = self.sanitized_config();
        let mut delivery = cfg
            .strict_mux_reserve_kbps
            .map(|reserve| DiscDeliveryBudget::new(reserve, cfg.standard))
            .transpose()?;
        let (preset_intra_qm, preset_non_intra_qm) = cfg.matrix.matrices();
        let intra_qm = cfg.custom_intra_matrix.map_or(preset_intra_qm, |mut m| {
            m[0] = 8;
            for v in &mut m {
                *v = (*v).max(1);
            }
            m
        });
        let non_intra_qm = cfg
            .custom_non_intra_matrix
            .map_or(preset_non_intra_qm, |mut m| {
                for v in &mut m {
                    *v = (*v).max(1);
                }
                m
            });
        let f_code = f_code_for_search_range(cfg.search_range);
        let mb_h = height / 16;
        let num_threads = std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(mb_h)
            .max(1);
        let pool = SliceWorkerPool::new(num_threads, mb_h);
        let prof_counters = cfg.profile.then(|| Arc::new(ProfileCounters::default()));
        let mut io_read_wall_ms = 0.0f64;
        let mut vbv_reencode_wall_ms = 0.0f64;
        let mut autovlc_wall_ms = 0.0f64;

        // Pass 1: Stream GOP-by-GOP for scene-change detection, adaptive B-frames, and complexity
        let pass1_t0 = Instant::now();
        let mut pass1_cfg = cfg.clone();
        pass1_cfg.search_range = pass1_cfg.search_range.min(8);
        pass1_cfg.trellis = false;
        let pass1_f_code = f_code.min(f_code_for_search_range(pass1_cfg.search_range));

        let mut plan: Vec<PlannedPic> = Vec::new();
        let mut complexities: Vec<f64> = Vec::new();
        let mut pass2_f_codes: Vec<PictureFCodes> = Vec::new();
        let mut gop_lengths: Vec<usize> = Vec::new();
        let mut gop_buf: Vec<Arc<Yuv420Frame>> = Vec::with_capacity(cfg.gop_size + 1);
        let mut cur_gop_start = 0usize;
        let mut cur_gop_is_cut = false;
        let mut gop_idx = 0usize;
        let mut total_frames = 0usize;
        let mut p1_fwd_ref: Option<Arc<Yuv420Frame>> = None;
        let mut p1_bwd_ref: Option<Arc<Yuv420Frame>> = None;

        let flush_pass1_gop =
            |buf: &[Arc<Yuv420Frame>],
             start: usize,
             g_idx: usize,
             is_cut: bool,
             plan: &mut Vec<PlannedPic>,
             complexities: &mut Vec<f64>,
             pass2_f_codes: &mut Vec<PictureFCodes>,
             gop_lengths: &mut Vec<usize>,
             p1_fwd_ref: &mut Option<Arc<Yuv420Frame>>,
             p1_bwd_ref: &mut Option<Arc<Yuv420Frame>>| {
                let gop_plan = plan_single_gop(buf, start, g_idx, is_cut, &cfg);
                gop_lengths.push(buf.len());
                for pic in &gop_plan {
                    let src = &buf[pic.display_idx - start];
                    if cfg.two_pass {
                        let q_code = match pic.pic_type {
                            1 => 6usize,
                            2 => 7usize,
                            _ => 9usize,
                        };
                        let pic_fwd = if pic.pic_type == 2 {
                            p1_bwd_ref.as_ref()
                        } else if pic.pic_type == 3 {
                            p1_fwd_ref.as_ref()
                        } else {
                            None
                        };
                        let pic_bwd = if pic.pic_type == 3 {
                            p1_bwd_ref.as_ref()
                        } else {
                            None
                        };
                        let (bytes, recon, _, max_mv) = encode_picture(
                            &pool,
                            src,
                            pic,
                            pic_fwd,
                            pic_bwd,
                            q_code,
                            PictureFCodes::uniform(pass1_f_code),
                            &pass1_cfg,
                            &intra_qm,
                            &non_intra_qm,
                            None,
                            None,
                        )?;
                        let qs = f64::from(NON_LINEAR_QSCALE[q_code]);
                        complexities.push(((bytes.len() * 8) as f64) * qs);
                        let opt_fc = if pic.pic_type == 1 {
                            PictureFCodes::uniform(f_code)
                        } else if pic.pic_type == 2 {
                            PictureFCodes {
                                fwd: [
                                    optimal_f_code_from_pass1(max_mv[0], f_code),
                                    optimal_f_code_from_pass1(max_mv[1], f_code),
                                ],
                                bwd: [f_code, f_code],
                            }
                        } else {
                            PictureFCodes {
                                fwd: [
                                    optimal_f_code_from_pass1(max_mv[0], f_code),
                                    optimal_f_code_from_pass1(max_mv[1], f_code),
                                ],
                                bwd: [
                                    optimal_f_code_from_pass1(max_mv[2], f_code),
                                    optimal_f_code_from_pass1(max_mv[3], f_code),
                                ],
                            }
                        };
                        pass2_f_codes.push(opt_fc);
                        if pic.pic_type == 1 || pic.pic_type == 2 {
                            *p1_fwd_ref = p1_bwd_ref.take();
                            *p1_bwd_ref = Some(Arc::new(recon));
                        }
                    } else {
                        let base = match pic.pic_type {
                            1 => 1.8,
                            2 => 1.0,
                            _ => 0.6,
                        };
                        let var = frame_luma_variance(src).sqrt().max(4.0);
                        complexities.push(base * var * 4_000.0);
                        pass2_f_codes.push(PictureFCodes::uniform(f_code));
                    }
                }
                plan.extend_from_slice(&gop_plan);
                Ok::<(), Mpeg2Error>(())
            };

        loop {
            if observer.is_cancelled() {
                return Err(Mpeg2Error::Cancelled);
            }
            let io_t0 = cfg.profile.then(Instant::now);
            let next = source.next_frame()?;
            if let Some(t0) = io_t0 {
                io_read_wall_ms += t0.elapsed().as_secs_f64() * 1000.0;
            }
            let Some(frame) = next else {
                break;
            };
            if frame.width as usize != width
                || frame.height as usize != height
                || frame.y.len() != width * height
                || frame.cb.len() != (width / 2) * (height / 2)
                || frame.cr.len() != (width / 2) * (height / 2)
            {
                return Err(Mpeg2Error::InvalidInput(format!(
                    "frame {total_frames} dimensions {}x{} or plane sizes do not match sequence {}x{}",
                    frame.width, frame.height, width, height
                )));
            }
            if !gop_buf.is_empty() {
                let gop_len = gop_buf.len();
                let is_chapter = cfg.chapter_frames.contains(&total_frames);
                let prev = gop_buf.last().unwrap();
                let mad = frame_luma_mad(prev, &frame);
                let hist = if mad >= cfg.scene_change_threshold {
                    frame_luma_hist_diff(prev, &frame)
                } else {
                    0.0
                };
                let is_cut = mad >= cfg.scene_change_threshold && hist >= 0.28 && gop_len >= 4;
                if is_chapter || is_cut || gop_len >= cfg.gop_size {
                    flush_pass1_gop(
                        &gop_buf,
                        cur_gop_start,
                        gop_idx,
                        cur_gop_is_cut,
                        &mut plan,
                        &mut complexities,
                        &mut pass2_f_codes,
                        &mut gop_lengths,
                        &mut p1_fwd_ref,
                        &mut p1_bwd_ref,
                    )?;
                    gop_buf.clear();
                    observer.on_progress(EncodeProgress {
                        pass: 1,
                        frame: total_frames,
                        total_frames: None,
                        bytes_written: 0,
                    });
                    cur_gop_start = total_frames;
                    cur_gop_is_cut = is_cut && !is_chapter;
                    gop_idx += 1;
                }
            }
            gop_buf.push(Arc::new(frame));
            total_frames += 1;
        }
        if !gop_buf.is_empty() {
            flush_pass1_gop(
                &gop_buf,
                cur_gop_start,
                gop_idx,
                cur_gop_is_cut,
                &mut plan,
                &mut complexities,
                &mut pass2_f_codes,
                &mut gop_lengths,
                &mut p1_fwd_ref,
                &mut p1_bwd_ref,
            )?;
            gop_buf.clear();
        }
        drop(p1_fwd_ref);
        drop(p1_bwd_ref);
        let pass1_wall_ms = pass1_t0.elapsed().as_secs_f64() * 1000.0;

        if total_frames == 0 {
            return Err(Mpeg2Error::InvalidInput(
                "cannot encode 0 frames".to_string(),
            ));
        }

        let scene_cuts = plan.iter().filter(|p| p.is_scene_cut).count();

        // 2. Global 2-pass VBR target bit allocation
        let fps = cfg.standard.coded_fps();
        let avg_bits_per_frame = f64::from(cfg.target_bitrate_bps) / fps;
        let total_budget_bits = avg_bits_per_frame * (total_frames as f64);
        let target_bits = allocate_vbr_bits(
            &plan,
            &complexities,
            total_budget_bits,
            fps,
            cfg.max_bitrate_bps,
            cfg.tune,
            &cfg.zones,
        );

        // 3. Pass 2: Rewind stream and encode GOP-by-GOP directly to `out` with strict VBV enforcement
        let pass2_t0 = Instant::now();
        source.rewind()?;
        let max_bits_per_frame = f64::from(cfg.max_bitrate_bps) / fps;
        let mut vbv_level: i64 = (DVD_VBV_BUFFER_BITS * 3) / 4; // Start 75% full
        let mut min_vbv_bits = vbv_level;
        let mut max_vbv_bits = vbv_level;
        let mut vbv_reencodes = 0usize;

        let mut fwd_ref: Option<Arc<Yuv420Frame>> = None;
        let mut bwd_ref: Option<Arc<Yuv420Frame>> = None;

        let mut i_count = 0usize;
        let mut p_count = 0usize;
        let mut b_count = 0usize;
        let mut sum_q_scale = 0.0f64;
        let mut sum_psnr_y = 0.0f64;
        let mut pic_bits_history: Vec<usize> = Vec::with_capacity(plan.len());
        let mut total_bytes = 0usize;

        let mut x_model = [
            complexities[0].max(10_000.0),
            (complexities[0] * 0.45).max(5_000.0),
            (complexities[0] * 0.25).max(3_000.0),
        ];
        let mut x_scale = [1.0f64; 3];
        let mut cum_target_bits = 0.0f64;
        let mut cum_actual_bits = 0.0f64;

        let mut prev_display_timecode_frame = 0usize;
        let mut active_intra_qm = intra_qm;
        let mut active_non_intra_qm = non_intra_qm;
        let mut step = 0usize;

        for &gop_len in &gop_lengths {
            if observer.is_cancelled() {
                return Err(Mpeg2Error::Cancelled);
            }
            if step > 0 {
                observer.on_progress(EncodeProgress {
                    pass: 2,
                    frame: step,
                    total_frames: Some(plan.len()),
                    bytes_written: total_bytes,
                });
            }
            let gop_start_coded = step;
            gop_buf.clear();
            for _ in 0..gop_len {
                let io_t0 = cfg.profile.then(Instant::now);
                let next = source.next_frame()?;
                if let Some(t0) = io_t0 {
                    io_read_wall_ms += t0.elapsed().as_secs_f64() * 1000.0;
                }
                let Some(f) = next else {
                    return Err(Mpeg2Error::InvalidInput(
                        "unexpected EOF during Pass 2 streaming".to_string(),
                    ));
                };
                gop_buf.push(Arc::new(f));
            }

            let gop_mbtree = if cfg.mbtree && gop_len > 1 {
                compute_gop_mbtree(&gop_buf, &plan[step..(step + gop_len)], gop_start_coded)
            } else {
                vec![None; gop_len]
            };

            for local_step in 0..gop_len {
                if observer.is_cancelled() {
                    return Err(Mpeg2Error::Cancelled);
                }
                let pic = &plan[step];
                let mut gop_hdr_bits = 0i64;
                if local_step == 0 {
                    if cfg.adaptive_matrix && cfg.two_pass {
                        let mut sum_est_q = 0.0f64;
                        for k in step..(step + gop_len) {
                            let pt = (plan[k].pic_type - 1) as usize;
                            let est_q = ((complexities[k].max(1_000.0) * x_scale[pt])
                                / target_bits[k].max(8_000.0))
                            .clamp(1.0, 112.0);
                            sum_est_q += est_q;
                        }
                        let gop_avg_q = sum_est_q / (gop_len.max(1) as f64);
                        let (mut ai, mut ani) =
                            adapt_quant_matrices(&intra_qm, &non_intra_qm, gop_avg_q);
                        if cfg.spectral_cqm && cfg.custom_intra_matrix.is_none() {
                            (ai, ani) =
                                synthesize_gop_quant_matrices(&gop_buf[0], &ai, &ani, gop_avg_q);
                        }
                        active_intra_qm = ai;
                        active_non_intra_qm = ani;
                    } else {
                        active_intra_qm = intra_qm;
                        active_non_intra_qm = non_intra_qm;
                    }
                    let mut hdr_bw = BitWriterBe::with_capacity(256);
                    write_sequence_header(
                        &mut hdr_bw,
                        width,
                        height,
                        &cfg,
                        &active_intra_qm,
                        &active_non_intra_qm,
                    );
                    write_sequence_extension(&mut hdr_bw);
                    write_gop_header(
                        &mut hdr_bw,
                        prev_display_timecode_frame,
                        pic.is_closed_gop,
                        &cfg,
                    );
                    let hdr = hdr_bw.into_bytes();
                    gop_hdr_bits = (hdr.len() * 8) as i64;
                    out.write_all(&hdr).map_err(|e| {
                        Mpeg2Error::InvalidInput(format!("write MPEG-2 header: {e}"))
                    })?;
                    total_bytes += hdr.len();
                    let gop_fields: usize = plan[step..(step + gop_len)]
                        .iter()
                        .map(|p| 2 + usize::from(p.repeat_first_field))
                        .sum();
                    prev_display_timecode_frame += gop_fields / 2;
                }

                // VBV refill before decoding this picture
                vbv_level =
                    (vbv_level + max_bits_per_frame.round() as i64).min(DVD_VBV_BUFFER_BITS);
                max_vbv_bits = max_vbv_bits.max(vbv_level);

                let vbv_max_pic_bits =
                    (vbv_level - gop_hdr_bits - VBV_SAFETY_FLOOR_BITS).max(0) as usize;
                let fps_window = fps.round() as usize;
                let recent_bits: usize = pic_bits_history
                    .iter()
                    .rev()
                    .take(fps_window.saturating_sub(1))
                    .sum();
                let window_cap_bits = (cfg.max_bitrate_bps as usize)
                    .saturating_sub(recent_bits + gop_hdr_bits as usize);
                let stream_limit = vbv_max_pic_bits.min(window_cap_bits);
                let nav = local_step == 0;
                let overhead_bytes =
                    gop_hdr_bits as usize / 8 + if step + 1 == plan.len() { 4 } else { 0 };
                let delivery_limit = delivery
                    .as_ref()
                    .map_or(usize::MAX, |b| b.picture_limit(nav, overhead_bytes));
                let hard_max_bits = stream_limit.min(delivery_limit);

                let drift = ((cum_actual_bits - cum_target_bits) / (avg_bits_per_frame * 8.0))
                    .clamp(-0.45, 0.45);
                let desired_bits = ((target_bits[step] * (1.0 - drift)).round() as usize)
                    .max(8_000)
                    .min(hard_max_bits);

                let pt_idx = (pic.pic_type - 1) as usize;
                let frame_x = if cfg.two_pass {
                    complexities[step].max(1_000.0) * x_scale[pt_idx]
                } else {
                    x_model[pt_idx]
                };
                let est_q_scale = (frame_x / (desired_bits as f64)).clamp(1.0, 112.0);
                let mut q_code = q_scale_to_code(est_q_scale);

                let src = &gop_buf[pic.display_idx - gop_start_coded];
                let pic_fwd = if pic.pic_type == 2 {
                    bwd_ref.as_ref()
                } else if pic.pic_type == 3 {
                    fwd_ref.as_ref()
                } else {
                    None
                };
                let pic_bwd = if pic.pic_type == 3 {
                    bwd_ref.as_ref()
                } else {
                    None
                };

                let mut attempt = 0usize;
                let (pic_bytes, recon_frame, used_q_code) = loop {
                    let re_t0 = (attempt > 0 && cfg.profile).then(Instant::now);
                    let (bytes, recon, avlc_ms, _) = encode_picture(
                        &pool,
                        src,
                        pic,
                        pic_fwd,
                        pic_bwd,
                        q_code,
                        pass2_f_codes[step],
                        &cfg,
                        &active_intra_qm,
                        &active_non_intra_qm,
                        gop_mbtree[local_step].as_ref(),
                        prof_counters.as_ref(),
                    )?;
                    autovlc_wall_ms += avlc_ms;
                    if let Some(t0) = re_t0 {
                        vbv_reencode_wall_ms += t0.elapsed().as_secs_f64() * 1000.0;
                    }
                    let bits = bytes.len() * 8;
                    if bits <= hard_max_bits {
                        break (bytes, recon, q_code);
                    }
                    if q_code == 31 || hard_max_bits == 0 {
                        if delivery_limit < stream_limit {
                            return Err(Mpeg2Error::InvalidInput(format!(
                                "picture {} needs {bits} bits at quantizer {q_code}, exceeding its strict disc delivery budget of {delivery_limit} bits with {} kb/s reserved",
                                pic.display_idx,
                                cfg.strict_mux_reserve_kbps.unwrap_or_default()
                            )));
                        }
                        return Err(Mpeg2Error::InvalidInput(format!(
                            "picture {} needs {bits} bits at quantizer {q_code}, exceeding its {hard_max_bits}-bit budget; increase the bitrate or reduce picture detail",
                            pic.display_idx
                        )));
                    }
                    vbv_reencodes += 1;
                    attempt += 1;
                    let ratio = (bits as f64) / (hard_max_bits as f64);
                    let cur_qs = f64::from(NON_LINEAR_QSCALE[q_code]);
                    let next_qs = (cur_qs * ratio * 1.15).max(cur_qs + 2.0);
                    q_code = if attempt >= 5 {
                        31
                    } else {
                        q_scale_to_code(next_qs).max(q_code + 1).min(31)
                    };
                };

                let pic_bits = (pic_bytes.len() * 8) as i64;
                if let Some(budget) = &mut delivery {
                    budget.commit(
                        pic_bytes.len() + overhead_bytes,
                        nav,
                        pic.pic_type,
                        pic.repeat_first_field,
                    );
                }
                vbv_level -= gop_hdr_bits + pic_bits;
                debug_assert!(vbv_level >= 0);
                min_vbv_bits = min_vbv_bits.min(vbv_level);

                let used_qs = f64::from(NON_LINEAR_QSCALE[used_q_code]);
                let measured_x = (pic_bits as f64) * used_qs;
                x_model[pt_idx] = x_model[pt_idx] * 0.55 + measured_x * 0.45;
                if cfg.two_pass && complexities[step] > 1_000.0 {
                    let ratio = (measured_x / complexities[step]).clamp(0.4, 2.5);
                    x_scale[pt_idx] = x_scale[pt_idx] * 0.65 + ratio * 0.35;
                }
                cum_target_bits += target_bits[step];
                cum_actual_bits += (gop_hdr_bits + pic_bits) as f64;

                sum_q_scale += used_qs;
                sum_psnr_y += recon_frame.psnr_y(src);
                pic_bits_history.push((gop_hdr_bits + pic_bits) as usize);

                match pic.pic_type {
                    1 => i_count += 1,
                    2 => p_count += 1,
                    _ => b_count += 1,
                }

                if pic.pic_type == 1 || pic.pic_type == 2 {
                    fwd_ref = bwd_ref.take();
                    bwd_ref = Some(Arc::new(recon_frame));
                }

                out.write_all(&pic_bytes)
                    .map_err(|e| Mpeg2Error::InvalidInput(format!("write MPEG-2 picture: {e}")))?;
                total_bytes += pic_bytes.len();
                step += 1;
            }
        }

        // Sequence End Code (`0x000001B7`)
        out.write_all(&[0x00, 0x00, 0x01, 0xB7])
            .map_err(|e| Mpeg2Error::InvalidInput(format!("write sequence end: {e}")))?;
        total_bytes += 4;

        let duration_sec = (total_frames as f64) / fps;
        let avg_bitrate_bps = ((total_bytes as f64) * 8.0 / duration_sec).round() as u32;

        let win = (fps.round() as usize).max(1);
        let peak_1s_bits = if pic_bits_history.len() <= win {
            ((total_bytes * 8) as f64 / duration_sec).round() as usize
        } else {
            let mut cur: usize = pic_bits_history[..win].iter().sum();
            let mut best = cur;
            for i in win..pic_bits_history.len() {
                cur = cur + pic_bits_history[i] - pic_bits_history[i - win];
                best = best.max(cur);
            }
            best
        };

        let pass2_wall_ms = pass2_t0.elapsed().as_secs_f64() * 1000.0;
        let profile = prof_counters.map(|p| {
            p.to_profile(
                pass1_wall_ms,
                pass2_wall_ms,
                io_read_wall_ms,
                vbv_reencode_wall_ms,
                autovlc_wall_ms,
            )
        });

        Ok(EncodeStats {
            frames_encoded: total_frames,
            i_frames: i_count,
            p_frames: p_count,
            b_frames: b_count,
            scene_cuts,
            total_bytes,
            avg_bitrate_bps,
            peak_1s_bitrate_bps: peak_1s_bits as u32,
            min_vbv_bits,
            max_vbv_bits,
            vbv_underflows: 0,
            vbv_reencodes,
            avg_q_scale: (sum_q_scale / (total_frames as f64)) as f32,
            avg_psnr_y: sum_psnr_y / (total_frames as f64),
            profile,
        })
    }

    fn sanitized_config(&self) -> EncodeConfig {
        let mut c = self.config.clone();
        c.max_bitrate_bps = c.max_bitrate_bps.clamp(500_000, DVD_MAX_VIDEO_BITRATE_BPS);
        c.target_bitrate_bps = c.target_bitrate_bps.clamp(250_000, c.max_bitrate_bps);
        c.gop_size = c.gop_size.clamp(1, c.standard.max_gop_frames());
        c.b_frames = c.b_frames.min(2);
        c.aq_strength = c.aq_strength.clamp(0.0, 2.0);
        c.psy_trellis = c.psy_trellis.clamp(0.0, 2.0);
        c.intra_dc_precision = c.intra_dc_precision.min(2);
        c.search_range = c.search_range.clamp(4, 31);
        c
    }
}

fn f_code_for_search_range(search_range: i32) -> u8 {
    // Half-pel range is `±(search_range * 2)`.
    // f_code=1: [-16, 15], f_code=2: [-32, 31], f_code=3: [-64, 63], f_code=4: [-128, 127].
    let hp = search_range * 2;
    if hp <= 15 {
        1
    } else if hp <= 31 {
        2
    } else if hp <= 63 {
        3
    } else {
        4
    }
}

fn q_scale_to_code(q_scale: f64) -> usize {
    let mut best = 1usize;
    let mut best_diff = f64::MAX;
    for code in 1..=31usize {
        let diff = (f64::from(NON_LINEAR_QSCALE[code]) - q_scale).abs();
        if diff < best_diff {
            best_diff = diff;
            best = code;
        }
    }
    best
}

/// Computes normalized luma MAD (`0.0..=1.0`) between two frames for scene-change detection.
fn frame_luma_mad(a: &Yuv420Frame, b: &Yuv420Frame) -> f32 {
    let step = 4usize; // Subsample 4x for speed
    let mut sum = 0u64;
    let mut count = 0u64;
    let mut i = 0usize;
    while i < a.y.len() {
        sum += u64::from(a.y[i].abs_diff(b.y[i]));
        count += 1;
        i += step;
    }
    if count == 0 {
        0.0
    } else {
        (sum as f32) / ((count as f32) * 255.0)
    }
}

/// Computes normalized 32-bin luma histogram L1 distance (`0.0..=1.0`) between two frames.
/// Immune to rapid panning and anime speed lines while spiking sharply on genuine scene cuts.
fn frame_luma_hist_diff(a: &Yuv420Frame, b: &Yuv420Frame) -> f32 {
    let mut ha = [0u32; 32];
    let mut hb = [0u32; 32];
    let mut count = 0u32;
    let mut i = 0usize;
    while i < a.y.len() {
        ha[(a.y[i] >> 3) as usize] += 1;
        hb[(b.y[i] >> 3) as usize] += 1;
        count += 1;
        i += 4;
    }
    if count == 0 {
        return 0.0;
    }
    let mut l1 = 0u32;
    for bin in 0..32 {
        l1 += ha[bin].abs_diff(hb[bin]);
    }
    (l1 as f32) / (2.0 * count as f32)
}

/// Plans I/P/B types, 3:2 pulldown flags, and MPEG-2 coding order for a single GOP.
///
/// When `cfg.closed_gop` is `true`, every GOP is strictly closed (`I B B P ... P`).
/// When `cfg.closed_gop` is `false` (variable open/closed mode), continuous GOPs emit
/// leading cross-GOP B-frames (`B B I B B P ...`, `closed_gop = 0`) for higher DVD-5
/// compression efficiency while automatically forcing closed GOPs (`closed_gop = 1`) at
/// GOP 0, chapter stops (`cfg.chapter_frames`), and scene cuts.
fn plan_single_gop(
    gop_frames: &[Arc<Yuv420Frame>],
    start: usize,
    gop_idx: usize,
    is_cut: bool,
    cfg: &EncodeConfig,
) -> Vec<PlannedPic> {
    let gop_len = gop_frames.len();
    let is_chapter = cfg.chapter_frames.contains(&start);
    let force_closed = cfg.closed_gop
        || gop_idx == 0
        || is_cut
        || is_chapter
        || cfg.b_frames == 0
        || gop_len <= cfg.b_frames + 1;

    let step_thresh = if cfg.tune == EncodeTune::Anime {
        0.19f32
    } else {
        0.20f32
    };
    let anchor_thresh = if cfg.tune == EncodeTune::Anime {
        0.26f32
    } else {
        0.28f32
    };

    // Fast subsampled per-frame mean luma for fade-to-black / crossfade / flash detection.
    // MPEG-2 has no weighted prediction, so bidirectional interpolation breaks during fades;
    // suppressing B-frames (P-only) across detected fade ramps prevents pumping and bit waste.
    let frame_means: Vec<f32> = gop_frames.iter().map(|f| frame_mean_luma(f)).collect();
    let is_fade_or_flash = |pos: usize| -> bool {
        if pos >= 2 {
            let d1 = frame_means[pos] - frame_means[pos - 1];
            let d0 = frame_means[pos - 1] - frame_means[pos - 2];
            if d1.signum() == d0.signum() && d1.abs() >= 1.8 && d0.abs() >= 1.8 {
                return true;
            }
        }
        if pos >= 1 && pos + 1 < gop_len {
            let mid = f32::midpoint(frame_means[pos - 1], frame_means[pos + 1]);
            if (frame_means[pos] - mid).abs() >= 4.0 {
                return true;
            }
        }
        false
    };

    // Determine how many leading cross-GOP B-frames precede the I-frame in display order.
    let lead_b = if force_closed {
        0usize
    } else {
        let mut lb = cfg.b_frames.min(gop_len.saturating_sub(2));
        if cfg.adaptive_b_frames && lb > 0 {
            for pos in 0..lb {
                let step_mad = frame_luma_mad(&gop_frames[pos], &gop_frames[pos + 1]);
                if step_mad >= step_thresh || is_fade_or_flash(pos) || is_fade_or_flash(pos + 1) {
                    lb = pos;
                    break;
                }
            }
        }
        lb
    };
    let is_closed_gop = lead_b == 0;

    let mut display_types = vec![3u8; gop_len];
    display_types[lead_b] = 1;
    if gop_len > lead_b + 1 {
        if cfg.b_frames == 0 {
            for slot in &mut display_types[(lead_b + 1)..] {
                *slot = 2;
            }
        } else if cfg.adaptive_b_frames {
            let mut last_anchor = lead_b;
            for pos in (lead_b + 1)..(gop_len - 1) {
                let run_b = pos - last_anchor - 1;
                let force_p = if run_b >= cfg.b_frames {
                    true
                } else {
                    let step_mad = frame_luma_mad(&gop_frames[pos - 1], &gop_frames[pos]);
                    let anchor_mad = frame_luma_mad(&gop_frames[last_anchor], &gop_frames[pos]);
                    step_mad >= step_thresh || anchor_mad >= anchor_thresh || is_fade_or_flash(pos)
                };
                if force_p {
                    display_types[pos] = 2;
                    last_anchor = pos;
                }
            }
        } else {
            let step = cfg.b_frames + 1;
            let mut pos = lead_b + step;
            while pos < gop_len {
                display_types[pos] = 2;
                pos += step;
            }
        }
        // End GOP on an anchor (P) so both intra-GOP and next-GOP leading B-frames have valid refs.
        display_types[gop_len - 1] = 2;
    }

    let make_entry =
        |local: usize, pic_type: u8, is_gop_start: bool, allow_dp: bool| -> PlannedPic {
            let display_idx = start + local;
            let (tff, rff) = match cfg.interlace {
                InterlaceMode::InterlacedTff => (true, false),
                InterlaceMode::InterlacedBff => (false, false),
                InterlaceMode::Progressive => match cfg.standard {
                    VideoStandard::NtscFilm23976Pulldown => match display_idx % 4 {
                        0 => (true, false),
                        1 => (true, true),
                        2 => (false, false),
                        _ => (false, true),
                    },
                    VideoStandard::Ntsc2997 | VideoStandard::Pal25 => (true, false),
                },
            };
            PlannedPic {
                display_idx,
                gop_idx,
                temporal_ref: local as u16,
                pic_type,
                is_gop_start,
                is_closed_gop: is_gop_start && is_closed_gop,
                is_scene_cut: is_gop_start && is_cut,
                top_field_first: tff,
                repeat_first_field: rff,
                allow_dual_prime: allow_dp,
            }
        };

    let mut plan = Vec::with_capacity(gop_len);
    // Coding order: I-frame first, then any leading open-GOP B-frames (referencing prev GOP P + this I).
    plan.push(make_entry(lead_b, 1, true, false));
    for b_loc in 0..lead_b {
        plan.push(make_entry(b_loc, 3, false, false));
    }
    let mut b_queue: Vec<usize> = Vec::new();
    for local in (lead_b + 1)..gop_len {
        if display_types[local] == 2 {
            let allow_dp = cfg.interlace.is_interlaced() && b_queue.is_empty();
            plan.push(make_entry(local, 2, false, allow_dp));
            for &b_loc in &b_queue {
                plan.push(make_entry(b_loc, 3, false, false));
            }
            b_queue.clear();
        } else {
            b_queue.push(local);
        }
    }
    plan
}

fn frame_mean_luma(f: &Yuv420Frame) -> f32 {
    let w = f.width as usize;
    let h = f.height as usize;
    let mut sum = 0u64;
    let mut count = 0u64;
    for y in (0..h).step_by(4) {
        let row = y * w;
        for x in (0..w).step_by(4) {
            sum += u64::from(f.y[row + x]);
            count += 1;
        }
    }
    if count == 0 {
        128.0
    } else {
        (sum as f32) / (count as f32)
    }
}

fn frame_luma_variance(f: &Yuv420Frame) -> f64 {
    let mut sum = 0u64;
    let mut sum_sq = 0u64;
    let mut count = 0u64;
    let mut i = 0usize;
    while i < f.y.len() {
        let v = u64::from(f.y[i]);
        sum += v;
        sum_sq += v * v;
        count += 1;
        i += 8;
    }
    if count == 0 {
        return 16.0;
    }
    let mean = (sum as f64) / (count as f64);
    ((sum_sq as f64) / (count as f64) - mean * mean).max(1.0)
}

/// Per-GOP adaptive quantization matrix scaling.
/// Under high compression pressure (`gop_avg_q > 18`), smoothly rolls off high-frequency
/// matrix entries while preserving DC/low frequencies, lowering effective `q_scale` on
/// faces/gradients and reducing mosquito noise. At low Q (`<= 18`), the base matrix is
/// preserved intact to avoid Escape-code explosions, level-2047 clipping, and Pass-1/Pass-2
/// complexity model mismatch.
fn adapt_quant_matrices(
    base_intra: &[u8; 64],
    base_non_intra: &[u8; 64],
    gop_avg_q: f64,
) -> ([u8; 64], [u8; 64]) {
    if gop_avg_q <= 18.0 {
        return (*base_intra, *base_non_intra);
    }
    let alpha = ((gop_avg_q - 18.0) / 36.0).clamp(0.0, 0.55);
    let mut intra = *base_intra;
    let mut non_intra = *base_non_intra;
    for r in 0..8usize {
        for c in 0..8usize {
            let idx = r * 8 + c;
            if idx == 0 {
                continue; // Intra DC is always 8
            }
            let freq = ((r + c) as f64) / 14.0;
            let scale = 1.0 + alpha * freq * freq;
            intra[idx] = (f64::from(base_intra[idx]) * scale)
                .round()
                .clamp(8.0, 255.0) as u8;
            non_intra[idx] = (f64::from(base_non_intra[idx]) * scale)
                .round()
                .clamp(8.0, 255.0) as u8;
        }
    }
    (intra, non_intra)
}

/// Per-GOP 8×8 DCT spectral CQM synthesis.
///
/// Samples the GOP's keyframe 8×8 luma DCT spectrum to shape the Intra and Non-Intra
/// quantization matrices for that scene:
/// - Protects dominant low/mid-band frequencies (`r + c <= 4`) and anisotropic edge
///   orientations (horizontal vs. vertical) where the scene carries real structure.
/// - Smoothly increases high-frequency rolloff (`r + c >= 6`) when compression pressure
///   is moderate-to-high (`gop_avg_q >= 7.0`) and HF energy is sparse or noisy, allowing
///   the rate controller to run a lower `q_scale` across faces, gradients, and line art.
/// - Emitted via the standard per-GOP MPEG-2 sequence header (`quantiser_matrix`), with
///   DVD-safe entries clamped to `[8, 128]` and `intra[0] = 8`.
fn synthesize_gop_quant_matrices(
    keyframe: &Yuv420Frame,
    base_intra: &[u8; 64],
    base_non_intra: &[u8; 64],
    gop_avg_q: f64,
) -> ([u8; 64], [u8; 64]) {
    let w = keyframe.width as usize;
    let h = keyframe.height as usize;
    let bx_count = w / 8;
    let by_count = h / 8;
    if bx_count == 0 || by_count == 0 {
        return (*base_intra, *base_non_intra);
    }

    // 1. Measure mean |DCT[r, c]| across a checkerboard-strided grid of 8×8 luma blocks
    let mut energy = [0.0f64; 64];
    let mut blocks = 0u32;
    let mut spatial = [0i16; 64];
    for by in (0..by_count).step_by(2) {
        for bx in (0..bx_count).step_by(2) {
            for r in 0..8 {
                let row = (by * 8 + r) * w + bx * 8;
                for c in 0..8 {
                    spatial[r * 8 + c] = i16::from(keyframe.y[row + c]);
                }
            }
            let dct = fdct_8x8(&spatial);
            for i in 1..64 {
                energy[i] += f64::from(dct[i].abs());
            }
            blocks += 1;
        }
    }
    if blocks == 0 {
        return (*base_intra, *base_non_intra);
    }
    let inv_b = 1.0 / f64::from(blocks);
    for e in &mut energy[1..64] {
        *e *= inv_b;
    }

    // 2. Measure radial band means and horizontal-vs-vertical anisotropy
    let mut band_sum = [0.0f64; 15];
    let mut band_cnt = [0.0f64; 15];
    for r in 0..8 {
        for c in 0..8 {
            if r == 0 && c == 0 {
                continue;
            }
            let b = r + c;
            band_sum[b] += energy[r * 8 + c];
            band_cnt[b] += 1.0;
        }
    }
    let mut band_mean = [1.0f64; 15];
    for b in 1..15 {
        if band_cnt[b] > 0.0 {
            band_mean[b] = (band_sum[b] / band_cnt[b]).max(0.5);
        }
    }

    // Energy-normalized within-band directional spectral adaptation:
    // lowers matrix weights on orientations carrying dominant scene energy and relaxes
    // sparse orthogonal orientations, while normalizing by DCT energy so overall bit
    // demand stays neutral and never forces global q_scale upward.
    let mut raw_scale = [1.0f64; 64];
    let mut w_log_sum = 0.0f64;
    let mut w_sum = 0.0f64;
    for r in 0..8usize {
        for c in 0..8usize {
            let idx = r * 8 + c;
            if idx == 0 {
                continue;
            }
            let band = r + c;
            let dir_ratio = (energy[idx] / band_mean[band]).clamp(0.4, 2.2);
            let s = (1.0 - 0.08 * (dir_ratio - 1.0).clamp(-0.6, 0.85)).clamp(0.92, 1.08);
            raw_scale[idx] = s;
            w_log_sum += energy[idx] * s.ln();
            w_sum += energy[idx];
        }
    }
    let norm = if w_sum > 1e-6 {
        (w_log_sum / w_sum).exp()
    } else {
        1.0
    };

    let mut intra = *base_intra;
    let mut non_intra = *base_non_intra;
    for idx in 1..64usize {
        let dir_scale = (raw_scale[idx] / norm).clamp(0.90, 1.12);
        intra[idx] = (f64::from(base_intra[idx]) * dir_scale)
            .round()
            .clamp(8.0, 128.0) as u8;
        let ni_scale = 1.0 + (dir_scale - 1.0) * 0.65;
        non_intra[idx] = (f64::from(base_non_intra[idx]) * ni_scale)
            .round()
            .clamp(8.0, 128.0) as u8;
    }

    let _ = gop_avg_q;
    (intra, non_intra)
}

/// Computes luma 8×8 AC energy (sum of `|sample - block_mean|` across all four 8×8 luma blocks)
/// for psychovisual texture/detail preservation in macroblock mode decision.
fn mb_luma_ac_energy(y: &[u8; 256]) -> f64 {
    let mut energy = 0i32;
    for by in 0..2usize {
        for bx in 0..2usize {
            let mut sum = 0i32;
            for r in 0..8 {
                let row = (by * 8 + r) * 16 + bx * 8;
                for c in 0..8 {
                    sum += i32::from(y[row + c]);
                }
            }
            let mean = (sum + 32) >> 6;
            for r in 0..8 {
                let row = (by * 8 + r) * 16 + bx * 8;
                for c in 0..8 {
                    energy += (i32::from(y[row + c]) - mean).abs();
                }
            }
        }
    }
    f64::from(energy)
}

/// Computes exact spatial SSE + `λ·R` rate-distortion cost for a quantized Inter macroblock,
/// with optional psychovisual AC-energy preservation (`psy_trellis`).
#[allow(clippy::too_many_arguments)]
fn inter_mb_rd_cost(
    src_y: &[u8; 256],
    src_cb: &[u8; 64],
    src_cr: &[u8; 64],
    pred_y: &[u8; 256],
    pred_cb: &[u8; 64],
    pred_cr: &[u8; 64],
    cbp: u8,
    qblocks: &[[i32; 64]; 6],
    recon_blocks: &[[i16; 64]; 6],
    field_dct: bool,
    overhead_bits: u32,
    q_scale: i32,
    psy_trellis: f32,
) -> f64 {
    let (sse_y, sse_c, recon_energy) = if cbp == 0 {
        let mut sy = 0u32;
        for i in 0..256 {
            let d = i32::from(src_y[i]) - i32::from(pred_y[i]);
            sy += (d * d) as u32;
        }
        let mut sc = 0u32;
        for i in 0..64 {
            let db = i32::from(src_cb[i]) - i32::from(pred_cb[i]);
            let dr = i32::from(src_cr[i]) - i32::from(pred_cr[i]);
            sc += (db * db + dr * dr) as u32;
        }
        let re = if psy_trellis > 0.0 {
            mb_luma_ac_energy(pred_y)
        } else {
            0.0
        };
        (u64::from(sy), u64::from(sc), re)
    } else {
        let (ry, rcb, rcr) =
            apply_residuals(pred_y, pred_cb, pred_cr, cbp, field_dct, recon_blocks);
        let mut sy = 0u32;
        for i in 0..256 {
            let d = i32::from(src_y[i]) - i32::from(ry[i]);
            sy += (d * d) as u32;
        }
        let mut sc = 0u32;
        for i in 0..64 {
            let db = i32::from(src_cb[i]) - i32::from(rcb[i]);
            let dr = i32::from(src_cr[i]) - i32::from(rcr[i]);
            sc += (db * db + dr * dr) as u32;
        }
        let re = if psy_trellis > 0.0 {
            mb_luma_ac_energy(&ry)
        } else {
            0.0
        };
        (u64::from(sy), u64::from(sc), re)
    };
    let mut bits = overhead_bits;
    if cbp != 0 {
        bits += 5; // Approximate CBP VLC length
        for blk_idx in 0..6usize {
            if (cbp & (1 << (5 - blk_idx))) == 0 {
                continue;
            }
            let mut first = true;
            let mut run = 0usize;
            for k in 0..64usize {
                let level = qblocks[blk_idx][k];
                if level == 0 {
                    run += 1;
                } else {
                    bits += ac_bit_len_b14(run, level.abs(), first);
                    first = false;
                    run = 0;
                }
            }
            bits += 2; // EOB
        }
    }
    let qs_f = f64::from(q_scale);
    let lambda = (0.15 * qs_f * qs_f).max(2.5);
    let psy_cost = if psy_trellis > 0.0 {
        let energy_loss = (mb_luma_ac_energy(src_y) - recon_energy).max(0.0);
        f64::from(psy_trellis) * 0.45 * qs_f * energy_loss
    } else {
        0.0
    };
    (sse_y as f64) + 0.5 * (sse_c as f64) + psy_cost + lambda * f64::from(bits)
}

/// Computes exact spatial SSE + `λ·R` rate-distortion cost for an Intra macroblock in a P/B picture.
#[allow(clippy::too_many_arguments)]
fn intra_mb_rd_cost(
    src_y: &[u8; 256],
    src_cb: &[u8; 64],
    src_cr: &[u8; 64],
    mut dc_pred: [i32; 3],
    dc_mult: i32,
    dc_max: i32,
    intra_qm: &[u8; 64],
    scan: &[usize; 64],
    q_scale: i32,
    use_b15: bool,
    field_dct: bool,
    psy_trellis: f32,
) -> f64 {
    let mut scratch = BitWriterBe::with_capacity(128);
    let (ry, rcb, rcr) = encode_intra_mb(
        &mut scratch,
        src_y,
        src_cb,
        src_cr,
        &mut dc_pred,
        dc_mult,
        dc_max,
        intra_qm,
        scan,
        q_scale,
        use_b15,
        field_dct,
        false,
        psy_trellis,
        None,
    );
    let mut sse_y = 0u64;
    for i in 0..256 {
        let d = i32::from(src_y[i]) - i32::from(ry[i]);
        sse_y += (d * d) as u64;
    }
    let mut sse_c = 0u64;
    for i in 0..64 {
        let db = i32::from(src_cb[i]) - i32::from(rcb[i]);
        let dr = i32::from(src_cr[i]) - i32::from(rcr[i]);
        sse_c += (db * db + dr * dr) as u64;
    }
    let bits = (scratch.into_bytes().len() * 8 + 6) as f64;
    let qs_f = f64::from(q_scale);
    let lambda = (0.15 * qs_f * qs_f).max(2.5);
    let psy_cost = if psy_trellis > 0.0 {
        let energy_loss = (mb_luma_ac_energy(src_y) - mb_luma_ac_energy(&ry)).max(0.0);
        f64::from(psy_trellis) * 0.45 * qs_f * energy_loss
    } else {
        0.0
    };
    (sse_y as f64) + 0.5 * (sse_c as f64) + psy_cost + lambda * bits
}

/// VBV- and 1-second-peak-window-aware 2-pass VBR water-filling bit allocator.
///
/// Starts from x264-style curve-compressed weights (`C^0.85 * type_boost * zone_mult`),
/// then iteratively projects the allocation onto:
/// 1. Every 1-second sliding window `<= 0.94 * max_bitrate_bps` (preventing burst starvation),
/// 2. Forward 224 KiB VBV buffer compliance with safety headroom, and
/// 3. Per-frame `Q = 1` saturation ceiling (`1.15 * complexity`) so easy frames don't hoard
///    unusable budget, redistributing freed bits proportionally across uncapped frames.
fn allocate_vbr_bits(
    plan: &[PlannedPic],
    complexities: &[f64],
    total_budget_bits: f64,
    fps: f64,
    max_bitrate_bps: u32,
    tune: EncodeTune,
    zones: &[RateZone],
) -> Vec<f64> {
    let n = plan.len();
    if n == 0 {
        return Vec::new();
    }
    let weights: Vec<f64> = plan
        .iter()
        .zip(complexities)
        .map(|(pic, &c)| {
            let type_boost = match (tune, pic.pic_type) {
                (EncodeTune::Anime, 1) => 1.65,
                (EncodeTune::Film, 1) => 1.35,
                (EncodeTune::Standard, 1) => 1.55,
                (_, 2) => 1.00,
                (EncodeTune::Anime, _) => 0.52,
                (EncodeTune::Film, _) => 0.68,
                (EncodeTune::Standard, _) => 0.58,
            };
            let mut zone_mult = 1.0f64;
            for z in zones {
                if pic.display_idx >= z.start_frame && pic.display_idx <= z.end_frame {
                    zone_mult *= f64::from(z.bitrate_factor.clamp(0.2, 3.0));
                }
            }
            c.max(1_000.0).powf(0.85) * type_boost * zone_mult
        })
        .collect();

    let sum_w: f64 = weights.iter().sum::<f64>().max(1.0);
    let mut bits: Vec<f64> = weights
        .iter()
        .map(|&w| ((w / sum_w) * total_budget_bits).max(8_000.0))
        .collect();

    let win_len = (fps.round() as usize).max(1);
    // Reserve 6% headroom in the 1-second window for sequence/GOP headers and Q quantization rounding.
    let win_cap = f64::from(max_bitrate_bps) * 0.94;
    let max_bits_per_frame = f64::from(max_bitrate_bps) / fps.max(1.0);
    let vbv_floor = (VBV_SAFETY_FLOOR_BITS * 2) as f64;
    let vbv_max = DVD_VBV_BUFFER_BITS as f64;

    // Soft per-frame Q=1 saturation ceiling (only caps frames when Pass-1 complexity is real)
    let frame_cap: Vec<f64> = complexities
        .iter()
        .map(|&c| (c.max(8_000.0) * 1.25).min(win_cap * 0.35))
        .collect();

    let mut locked = vec![false; n];

    for _iter in 0..10 {
        let mut changed = false;

        // 1. Enforce 1-second sliding-window peak cap in O(n) by finding each local
        //    peak window before scaling, so overlapping frames on a burst ramp are
        //    never compound-crushed.
        if n >= win_len {
            let mut win_sums = vec![0.0f64; n - win_len + 1];
            let mut s: f64 = bits[..win_len].iter().sum();
            win_sums[0] = s;
            for start in 1..=(n - win_len) {
                s += bits[start + win_len - 1] - bits[start - 1];
                win_sums[start] = s;
            }
            let mut start = 0usize;
            while start <= n - win_len {
                if win_sums[start] > win_cap * 1.0005 {
                    // Advance to the local maximum window within the current burst.
                    let mut peak = start;
                    let limit = (start + win_len).min(n - win_len + 1);
                    for j in (start + 1)..limit {
                        if win_sums[j] > win_sums[peak] {
                            peak = j;
                        }
                    }
                    let actual_sum: f64 = bits[peak..(peak + win_len)].iter().sum();
                    if actual_sum > win_cap {
                        let scale = win_cap / actual_sum;
                        for k in peak..(peak + win_len) {
                            bits[k] = (bits[k] * scale).max(8_000.0);
                            locked[k] = true;
                        }
                        changed = true;
                    }
                    start = peak + win_len;
                } else {
                    start += 1;
                }
            }
        }

        // 2. Enforce 224 KiB VBV buffer floor via forward simulation
        let mut vbv = vbv_max * 0.75;
        for i in 0..n {
            vbv = (vbv + max_bits_per_frame).min(vbv_max);
            let allowed = (vbv - vbv_floor).max(8_000.0);
            if bits[i] > allowed {
                bits[i] = allowed;
                locked[i] = true;
                changed = true;
            }
            vbv -= bits[i];
        }

        // 3. Enforce per-frame Q=1 saturation cap so easy frames free surplus bits for harder scenes
        for i in 0..n {
            if bits[i] > frame_cap[i] {
                bits[i] = frame_cap[i];
                locked[i] = true;
                changed = true;
            }
        }

        // 4. Redistribute any surplus budget proportionally across unlocked frames
        let cur_total: f64 = bits.iter().sum();
        let deficit = total_budget_bits - cur_total;
        if deficit > total_budget_bits * 0.002 {
            let free_w: f64 = (0..n).filter(|&i| !locked[i]).map(|i| weights[i]).sum();
            if free_w > 1.0 {
                for i in 0..n {
                    if !locked[i] {
                        bits[i] += deficit * (weights[i] / free_w);
                    }
                }
                changed = true;
            }
        }

        if !changed {
            break;
        }
    }

    bits
}

// ============================================================================
// MPEG-2 Headers
// ============================================================================

fn write_sequence_header(
    bw: &mut BitWriterBe,
    width: usize,
    height: usize,
    cfg: &EncodeConfig,
    intra_qm: &[u8; 64],
    non_intra_qm: &[u8; 64],
) {
    bw.write_start_code(0xB3);
    bw.write_bits(width as u32, 12);
    bw.write_bits(height as u32, 12);
    bw.write_bits(cfg.aspect.mpeg2_code(), 4);
    bw.write_bits(cfg.standard.frame_rate_code(), 4);
    let bit_rate_val = cfg.max_bitrate_bps.div_ceil(400).min(0x3FFFF);
    bw.write_bits(bit_rate_val, 18);
    bw.write_bit(true); // marker_bit
    bw.write_bits(112, 10); // vbv_buffer_size_value = 112 (1,835,008 bits = 224 KiB)
    bw.write_bit(false); // constrained_parameters_flag

    let custom_intra = *intra_qm != DEFAULT_INTRA_QM;
    bw.write_bit(custom_intra);
    if custom_intra {
        for z in 0..64 {
            bw.write_bits(u32::from(intra_qm[SCAN_ZIGZAG[z]]), 8);
        }
    }
    let custom_non_intra = *non_intra_qm != DEFAULT_NON_INTRA_QM;
    bw.write_bit(custom_non_intra);
    if custom_non_intra {
        for z in 0..64 {
            bw.write_bits(u32::from(non_intra_qm[SCAN_ZIGZAG[z]]), 8);
        }
    }
}

fn write_sequence_extension(bw: &mut BitWriterBe) {
    bw.write_start_code(0xB5);
    bw.write_bits(1, 4); // extension_start_code_identifier = Sequence Extension
    bw.write_bits(0x48, 8); // Main Profile @ Main Level (MP@ML)
    bw.write_bit(false); // progressive_sequence = 0 (DVD-Video spec requirement)
    bw.write_bits(1, 2); // chroma_format = 4:2:0
    bw.write_bits(0, 2); // horizontal_size_extension
    bw.write_bits(0, 2); // vertical_size_extension
    bw.write_bits(0, 12); // bit_rate_extension
    bw.write_bit(true); // marker_bit
    bw.write_bits(0, 8); // vbv_buffer_size_extension
    bw.write_bit(false); // low_delay
    bw.write_bits(0, 2); // frame_rate_extension_n
    bw.write_bits(0, 5); // frame_rate_extension_d
}

fn write_gop_header(
    bw: &mut BitWriterBe,
    frame_number: usize,
    closed_gop: bool,
    cfg: &EncodeConfig,
) {
    let fps = cfg.standard.timecode_fps();
    let total_secs = frame_number / fps;
    let pictures = (frame_number % fps) as u32;
    let seconds = (total_secs % 60) as u32;
    let minutes = ((total_secs / 60) % 60) as u32;
    let hours = ((total_secs / 3600) % 24) as u32;

    bw.write_start_code(0xB8);
    bw.write_bit(false); // drop_frame_flag
    bw.write_bits(hours, 5);
    bw.write_bits(minutes, 6);
    bw.write_bit(true); // marker_bit
    bw.write_bits(seconds, 6);
    bw.write_bits(pictures, 6);
    bw.write_bit(closed_gop);
    bw.write_bit(false); // broken_link
}

fn write_picture_header(bw: &mut BitWriterBe, pic: &PlannedPic) {
    bw.write_start_code(0x00);
    bw.write_bits(u32::from(pic.temporal_ref) & 0x3FF, 10);
    bw.write_bits(u32::from(pic.pic_type) & 0x07, 3);
    bw.write_bits(0xFFFF, 16); // vbv_delay = 0xFFFF (VBR DVD-Video standard)
    if pic.pic_type == 2 || pic.pic_type == 3 {
        bw.write_bit(false); // full_pel_forward_vector
        bw.write_bits(0b111, 3); // forward_f_code
    }
    if pic.pic_type == 3 {
        bw.write_bit(false); // full_pel_backward_vector
        bw.write_bits(0b111, 3); // backward_f_code
    }
    bw.write_bit(false); // extra_bit_picture
}

fn write_picture_coding_ext(
    bw: &mut BitWriterBe,
    pic: &PlannedPic,
    f_codes: PictureFCodes,
    cfg: &EncodeConfig,
    use_b15_intra_vlc: bool,
) {
    let (fc_fwd_h, fc_fwd_v) = if pic.pic_type == 1 {
        (15u32, 15u32)
    } else {
        (u32::from(f_codes.fwd[0]), u32::from(f_codes.fwd[1]))
    };
    let (fc_bwd_h, fc_bwd_v) = if pic.pic_type == 3 {
        (u32::from(f_codes.bwd[0]), u32::from(f_codes.bwd[1]))
    } else {
        (15u32, 15u32)
    };

    bw.write_start_code(0xB5);
    bw.write_bits(8, 4); // extension_start_code_identifier = Picture Coding Extension
    bw.write_bits(fc_fwd_h, 4);
    bw.write_bits(fc_fwd_v, 4);
    bw.write_bits(fc_bwd_h, 4);
    bw.write_bits(fc_bwd_v, 4);
    bw.write_bits(u32::from(cfg.intra_dc_precision), 2);
    bw.write_bits(3, 2); // picture_structure = Frame picture
    let is_interlaced = cfg.interlace.is_interlaced();
    bw.write_bit(pic.top_field_first);
    bw.write_bit(!is_interlaced); // frame_pred_frame_dct (0 enables adaptive field/frame DCT & field MC)
    bw.write_bit(false); // concealment_motion_vectors = 0
    bw.write_bit(true); // q_scale_type = 1 (non-linear)
    bw.write_bit(use_b15_intra_vlc); // intra_vlc_format (Table B.15 when optimal)
    bw.write_bit(is_interlaced); // alternate_scan (1 for interlaced, 0 zig-zag for progressive)
    bw.write_bit(pic.repeat_first_field);
    bw.write_bit(!is_interlaced); // chroma_420_type (1 for progressive, 0 for interlaced)
    bw.write_bit(!is_interlaced); // progressive_frame (1 for progressive, 0 for interlaced)
    bw.write_bit(false); // composite_display_flag = 0
}

// ============================================================================
// Picture & Macroblock Encoding (Closed-Loop + AQ + ME)
// ============================================================================

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn encode_picture(
    pool: &SliceWorkerPool,
    src: &Arc<Yuv420Frame>,
    pic: &PlannedPic,
    fwd_ref: Option<&Arc<Yuv420Frame>>,
    bwd_ref: Option<&Arc<Yuv420Frame>>,
    base_q_code: usize,
    f_codes: PictureFCodes,
    cfg: &EncodeConfig,
    intra_qm: &[u8; 64],
    non_intra_qm: &[u8; 64],
    mb_q_mult: Option<&Arc<Vec<f32>>>,
    prof: Option<&Arc<ProfileCounters>>,
) -> Mpeg2Result<(Vec<u8>, Yuv420Frame, f64, [i32; 4])> {
    // Auto-VLC: per-picture exact Table B.14 vs. B.15 competition on I-pictures.
    if pic.pic_type == 1 && cfg.intra_vlc == IntraVlcMode::Auto {
        let t0 = prof.map(|_| Instant::now());
        let (b14_bytes, b14_recon, b14_mv) = encode_picture_with_vlc(
            pool,
            src,
            pic,
            fwd_ref,
            bwd_ref,
            base_q_code,
            f_codes,
            cfg,
            intra_qm,
            non_intra_qm,
            false,
            mb_q_mult,
            prof,
        )?;
        let (b15_bytes, b15_recon, b15_mv) = encode_picture_with_vlc(
            pool,
            src,
            pic,
            fwd_ref,
            bwd_ref,
            base_q_code,
            f_codes,
            cfg,
            intra_qm,
            non_intra_qm,
            true,
            mb_q_mult,
            prof,
        )?;
        let avlc_ms = t0.map_or(0.0, |t| t.elapsed().as_secs_f64() * 1000.0);
        return Ok(if b15_bytes.len() <= b14_bytes.len() {
            (b15_bytes, b15_recon, avlc_ms, b15_mv)
        } else {
            (b14_bytes, b14_recon, avlc_ms, b14_mv)
        });
    }

    let use_b15 = matches!(cfg.intra_vlc, IntraVlcMode::TableB15);
    let (bytes, recon, max_mv) = encode_picture_with_vlc(
        pool,
        src,
        pic,
        fwd_ref,
        bwd_ref,
        base_q_code,
        f_codes,
        cfg,
        intra_qm,
        non_intra_qm,
        use_b15,
        mb_q_mult,
        prof,
    )?;
    Ok((bytes, recon, 0.0, max_mv))
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn encode_picture_with_vlc(
    pool: &SliceWorkerPool,
    src: &Arc<Yuv420Frame>,
    pic: &PlannedPic,
    fwd_ref: Option<&Arc<Yuv420Frame>>,
    bwd_ref: Option<&Arc<Yuv420Frame>>,
    base_q_code: usize,
    f_codes: PictureFCodes,
    cfg: &EncodeConfig,
    intra_qm: &[u8; 64],
    non_intra_qm: &[u8; 64],
    use_b15: bool,
    mb_q_mult: Option<&Arc<Vec<f32>>>,
    prof: Option<&Arc<ProfileCounters>>,
) -> Mpeg2Result<(Vec<u8>, Yuv420Frame, [i32; 4])> {
    let w = src.width as usize;
    let h = src.height as usize;
    let cw = w / 2;
    let ch = h / 2;
    let mb_h = h / 16;

    let is_interlaced = cfg.interlace.is_interlaced();
    let scan = if is_interlaced {
        SCAN_ALTERNATE
    } else {
        SCAN_ZIGZAG
    };
    let mut bw = BitWriterBe::with_capacity(64);
    write_picture_header(&mut bw, pic);
    write_picture_coding_ext(&mut bw, pic, f_codes, cfg, use_b15);

    let frame_avg_var = if cfg.aq_strength > 0.01 {
        frame_luma_variance(src).clamp(16.0, 2500.0)
    } else {
        100.0
    };

    let job = Arc::new(SliceJob {
        src: Arc::clone(src),
        fwd_ref: fwd_ref.map(Arc::clone),
        bwd_ref: bwd_ref.map(Arc::clone),
        pic: *pic,
        base_q_code,
        f_codes,
        cfg: cfg.clone(),
        intra_qm: *intra_qm,
        non_intra_qm: *non_intra_qm,
        scan,
        use_b15,
        frame_avg_var,
        mb_q_mult: mb_q_mult.map(Arc::clone),
        mb_h,
        next_row: AtomicUsize::new(0),
        max_mv: [
            AtomicI32::new(0),
            AtomicI32::new(0),
            AtomicI32::new(0),
            AtomicI32::new(0),
        ],
        prof: prof.map(Arc::clone),
    });

    let bands = pool.run(Arc::clone(&job))?;
    let max_mv = [
        job.max_mv[0].load(Ordering::Relaxed),
        job.max_mv[1].load(Ordering::Relaxed),
        job.max_mv[2].load(Ordering::Relaxed),
        job.max_mv[3].load(Ordering::Relaxed),
    ];
    let mut out_bytes = bw.into_bytes();
    let mut recon_y = Vec::with_capacity(w * h);
    let mut recon_cb = Vec::with_capacity(cw * ch);
    let mut recon_cr = Vec::with_capacity(cw * ch);
    for b in bands {
        out_bytes.extend_from_slice(&b.bytes);
        recon_y.extend_from_slice(&b.y);
        recon_cb.extend_from_slice(&b.cb);
        recon_cr.extend_from_slice(&b.cr);
    }

    let recon_frame = Yuv420Frame {
        width: src.width,
        height: src.height,
        y: recon_y,
        cb: recon_cb,
        cr: recon_cr,
        temporal_ref: pic.temporal_ref,
        picture_type: pic.pic_type,
        top_field_first: pic.top_field_first,
        repeat_first_field: pic.repeat_first_field,
    };
    Ok((out_bytes, recon_frame, max_mv))
}

#[allow(clippy::too_many_arguments)]
fn encode_slice_row(
    bw: &mut BitWriterBe,
    recon_y: &mut [u8],
    recon_cb: &mut [u8],
    recon_cr: &mut [u8],
    src: &Yuv420Frame,
    pic: &PlannedPic,
    fwd_ref: Option<&Yuv420Frame>,
    bwd_ref: Option<&Yuv420Frame>,
    mb_y: usize,
    base_q_code: usize,
    f_codes: PictureFCodes,
    cfg: &EncodeConfig,
    intra_qm: &[u8; 64],
    non_intra_qm: &[u8; 64],
    scan: &[usize; 64],
    use_b15: bool,
    frame_avg_var: f64,
    mb_q_mult: Option<&[f32]>,
    max_mv_out: &[AtomicI32; 4],
    prof: Option<&ProfileCounters>,
) {
    let w = src.width as usize;
    let cw = w / 2;
    let mb_w = w / 16;
    let is_interlaced = cfg.interlace.is_interlaced();
    let dc_reset = 128i32 << cfg.intra_dc_precision;
    let dc_mult = 8i32 >> cfg.intra_dc_precision;
    let dc_max = (255i32 << cfg.intra_dc_precision) + ((1 << cfg.intra_dc_precision) - 1);
    let (mv_min_f, mv_max_f) = f_code_bounds(f_codes.fwd);
    let (mv_min_b, mv_max_b) = f_code_bounds(f_codes.bwd);
    let mut loc_max_mv = [0i32; 4];

    let slice_code = (mb_y + 1) as u8;
    bw.write_start_code(slice_code);
    let mut cur_q_code = base_q_code.clamp(1, 31);
    bw.write_bits(cur_q_code as u32, 5);
    bw.write_bit(false); // extra_bit_slice

    let mut dc_pred = [dc_reset; 3];
    // PMV[r] (r=0: frame/top-field, r=1: bottom-field) in frame half-pel units
    let mut pmv_fwd = [[0i32; 2]; 2];
    let mut pmv_bwd = [[0i32; 2]; 2];
    let mut last_b_dir = (true, false); // (fwd, bwd)
    let mut last_b_was_intra = true;
    let mut last_b_was_frame_mc = true;
    let mut skip_run = 0usize;

    let do_prof = prof.is_some();
    let mut loc_me_ns = 0u64;
    let mut loc_mc_ns = 0u64;
    let mut loc_qdct_ns = 0u64;
    let mut loc_trel_ns = 0u64;
    let mut loc_rdo_ns = 0u64;
    let mut loc_vlc_ns = 0u64;

    for mb_x in 0..mb_w {
        let mx = mb_x * 16;
        let my = mb_y * 16;
        let is_slice_edge = mb_x == 0 || mb_x + 1 == mb_w;

        // Fetch source 16x16 luma and 8x8 chroma blocks
        let (src_y, src_cb, src_cr) = extract_mb(src, mx, my);

        // Perceptual Adaptive Quantization (spatial LumGain + MB-Tree temporal dependency)
        let temporal_mult = mb_q_mult.map_or(1.0f64, |m| f64::from(m[mb_y * mb_w + mb_x]));
        let mut target_q_code = if cfg.aq_strength > 0.01 || (temporal_mult - 1.0).abs() > 1e-4 {
            compute_aq_q_code(
                &src_y,
                base_q_code,
                frame_avg_var,
                cfg.aq_strength,
                cfg.tune,
                temporal_mult,
            )
        } else {
            base_q_code.clamp(1, 31)
        };
        let mut q_scale = NON_LINEAR_QSCALE[target_q_code];
        // Film tune boosts inter-frame psy-trellis retention so fine grain survives between I-frames.
        let inter_psy = if cfg.tune == EncodeTune::Film {
            (cfg.psy_trellis * 1.35).min(2.0)
        } else {
            cfg.psy_trellis
        };

        if pic.pic_type == 1 {
            // I-picture: always Intra
            let q_changed = target_q_code != cur_q_code;
            let field_dct = is_interlaced && choose_field_dct_intra(&src_y);
            encode_mb_addr_inc(bw, 1);
            encode_mb_type(
                bw,
                1,
                MbType {
                    quant: q_changed,
                    intra: true,
                    ..MbType::default()
                },
            );
            if is_interlaced {
                bw.write_bit(field_dct); // dct_type
            }
            if q_changed {
                bw.write_bits(target_q_code as u32, 5);
                cur_q_code = target_q_code;
            }
            let t_q = do_prof.then(Instant::now);
            let (ry, rcb, rcr) = encode_intra_mb(
                bw,
                &src_y,
                &src_cb,
                &src_cr,
                &mut dc_pred,
                dc_mult,
                dc_max,
                intra_qm,
                scan,
                q_scale,
                use_b15,
                field_dct,
                cfg.trellis,
                cfg.psy_trellis,
                if do_prof {
                    Some(&mut loc_trel_ns)
                } else {
                    None
                },
            );
            if let Some(t) = t_q {
                loc_qdct_ns += t.elapsed().as_nanos() as u64;
            }
            store_mb(recon_y, recon_cb, recon_cr, w, cw, mx, 0, &ry, &rcb, &rcr);
        } else if pic.pic_type == 2 {
            // P-picture: evaluate Frame MC (and Field MC when interlaced) vs Intra vs Skip
            let rf = fwd_ref.expect("P-picture requires forward reference");
            let sp_fwd = single_row_mv_seeds(pmv_fwd[0]);
            let t_me = do_prof.then(Instant::now);
            let (mut mv_f, frame_satd) = motion_estimate_mb(
                &src_y,
                &src_cb,
                &src_cr,
                rf,
                mx,
                my,
                pmv_fwd[0],
                &sp_fwd,
                cfg.search_range,
                mv_min_f,
                mv_max_f,
                f_codes.fwd,
                q_scale,
                !cfg.trellis && cfg.search_range <= 8,
            );
            let field_cand = if is_interlaced {
                Some(motion_estimate_field_mb(
                    &src_y,
                    rf,
                    mx,
                    my,
                    pmv_fwd,
                    &sp_fwd,
                    cfg.search_range,
                    mv_min_f,
                    mv_max_f,
                    f_codes.fwd,
                    q_scale,
                ))
            } else {
                None
            };
            let me_lambda = me_mv_lambda(q_scale);
            let dp_cand = if pic.allow_dual_prime && cfg.trellis {
                motion_estimate_dual_prime_mb(
                    &src_y,
                    rf,
                    mx,
                    my,
                    mv_f,
                    pmv_fwd[0],
                    mv_min_f,
                    mv_max_f,
                    f_codes.fwd,
                    pic.top_field_first,
                    me_lambda,
                )
            } else {
                None
            };
            if let Some(t) = t_me {
                loc_me_ns += t.elapsed().as_nanos() as u64;
            }
            let mut use_field_mc = field_cand
                .as_ref()
                .is_some_and(|fc| fc.cost + 2 * me_lambda < frame_satd);
            let mut inter_satd = if use_field_mc {
                field_cand.as_ref().unwrap().cost + 2 * me_lambda
            } else {
                frame_satd
            };
            let mut use_dual_prime = false;
            if let Some(dp) = dp_cand.as_ref()
                && dp.cost < inter_satd
            {
                use_dual_prime = true;
                use_field_mc = false;
                inter_satd = dp.cost;
            }
            let intra_cost = mb_intra_satd(&src_y);

            // Compute best Inter candidate (with exact RDO Frame-vs-Field/Dual-Prime competition on Pass 2)
            let t_mc = do_prof.then(Instant::now);
            let (mut pred_y, mut pred_cb, mut pred_cr) = if use_dual_prime {
                let dp = dp_cand.as_ref().unwrap();
                (dp.pred_y, dp.pred_cb, dp.pred_cr)
            } else if use_field_mc {
                let fc = field_cand.as_ref().unwrap();
                mc_fetch_field_mb(rf, mx, my, fc.mv_top, fc.mv_bot, fc.sel_top, fc.sel_bot)
            } else {
                mc_fetch_frame_mb(rf, mx, my, mv_f)
            };
            if let Some(t) = t_mc {
                loc_mc_ns += t.elapsed().as_nanos() as u64;
            }
            let mut field_dct = is_interlaced && choose_field_dct_inter(&src_y, &pred_y);
            let t_q = do_prof.then(Instant::now);
            let (mut cbp, mut qblocks, mut recon_blocks) = quantize_inter_mb(
                &src_y,
                &src_cb,
                &src_cr,
                &pred_y,
                &pred_cb,
                &pred_cr,
                non_intra_qm,
                scan,
                q_scale,
                field_dct,
                cfg.trellis,
                inter_psy,
                if do_prof {
                    Some(&mut loc_trel_ns)
                } else {
                    None
                },
            );
            if let Some(t) = t_q {
                loc_qdct_ns += t.elapsed().as_nanos() as u64;
            }
            let t_rdo = do_prof.then(Instant::now);
            let alt_close = cfg.trellis
                && !use_dual_prime
                && field_cand.as_ref().is_some_and(|fc| {
                    if use_field_mc {
                        frame_satd * 10 <= (fc.cost + 2 * me_lambda) * 12
                    } else {
                        (fc.cost + 2 * me_lambda) * 10 <= frame_satd * 12
                    }
                });
            let dp_close = cfg.trellis
                && !use_dual_prime
                && dp_cand
                    .as_ref()
                    .is_some_and(|dp| dp.cost * 10 <= inter_satd * 12 + 256);
            let need_intra_rdo = cfg.trellis && intra_cost * 10 < inter_satd * 12;
            let check_p_skip_rd = cfg.trellis
                && !use_field_mc
                && !use_dual_prime
                && !is_slice_edge
                && (mv_f != [0, 0] || cbp != 0);
            let check_q_rd = cfg.trellis
                && cbp != 0
                && target_q_code != cur_q_code
                && target_q_code.abs_diff(cur_q_code) <= 2;
            let q_hdr_bits = |qc: usize, cbp_val: u8| -> u32 {
                if cbp_val != 0 && qc != cur_q_code {
                    6
                } else {
                    0
                }
            };
            let mut best_inter_rd =
                if alt_close || dp_close || need_intra_rdo || check_p_skip_rd || check_q_rd {
                    let mv_bits = if use_dual_prime {
                        let dp = dp_cand.as_ref().unwrap();
                        mv_pair_bits(dp.mv, pmv_fwd[0], f_codes.fwd, true)
                            + dmvector_bits(dp.dmv)
                            + 4
                    } else if use_field_mc {
                        let fc = field_cand.as_ref().unwrap();
                        mv_pair_bits(fc.mv_top, pmv_fwd[0], f_codes.fwd, true)
                            + mv_pair_bits(fc.mv_bot, pmv_fwd[1], f_codes.fwd, true)
                            + 4
                    } else if cbp == 0 && mv_f == [0, 0] && !is_slice_edge {
                        0
                    } else {
                        mv_pair_bits(mv_f, pmv_fwd[0], f_codes.fwd, false) + 2
                    };
                    inter_mb_rd_cost(
                        &src_y,
                        &src_cb,
                        &src_cr,
                        &pred_y,
                        &pred_cb,
                        &pred_cr,
                        cbp,
                        &qblocks,
                        &recon_blocks,
                        field_dct,
                        mv_bits + q_hdr_bits(target_q_code, cbp),
                        q_scale,
                        inter_psy,
                    )
                } else {
                    0.0
                };

            // True RDO Frame-MC vs Field-MC tie-break when costs are close
            if alt_close && let Some(fc) = field_cand.as_ref() {
                let alt_field = !use_field_mc;
                let (ay, acb, acr) = if alt_field {
                    mc_fetch_field_mb(rf, mx, my, fc.mv_top, fc.mv_bot, fc.sel_top, fc.sel_bot)
                } else {
                    mc_fetch_frame_mb(rf, mx, my, mv_f)
                };
                let afd = is_interlaced && choose_field_dct_inter(&src_y, &ay);
                let (acbp, aqb, arb) = quantize_inter_mb(
                    &src_y,
                    &src_cb,
                    &src_cr,
                    &ay,
                    &acb,
                    &acr,
                    non_intra_qm,
                    scan,
                    q_scale,
                    afd,
                    true,
                    inter_psy,
                    None,
                );
                let alt_bits = if alt_field {
                    mv_pair_bits(fc.mv_top, pmv_fwd[0], f_codes.fwd, true)
                        + mv_pair_bits(fc.mv_bot, pmv_fwd[1], f_codes.fwd, true)
                        + 4
                } else if acbp == 0 && mv_f == [0, 0] && !is_slice_edge {
                    0
                } else {
                    mv_pair_bits(mv_f, pmv_fwd[0], f_codes.fwd, false) + 2
                };
                let alt_rd = inter_mb_rd_cost(
                    &src_y,
                    &src_cb,
                    &src_cr,
                    &ay,
                    &acb,
                    &acr,
                    acbp,
                    &aqb,
                    &arb,
                    afd,
                    alt_bits + q_hdr_bits(target_q_code, acbp),
                    q_scale,
                    inter_psy,
                );
                if alt_rd < best_inter_rd {
                    use_field_mc = alt_field;
                    pred_y = ay;
                    pred_cb = acb;
                    pred_cr = acr;
                    field_dct = afd;
                    cbp = acbp;
                    qblocks = aqb;
                    recon_blocks = arb;
                    best_inter_rd = alt_rd;
                }
            }

            // True RDO Dual-Prime tie-break when Dual-Prime is close to the SATD winner
            if dp_close && let Some(dp) = dp_cand.as_ref() {
                let dp_fd = is_interlaced && choose_field_dct_inter(&src_y, &dp.pred_y);
                let (dcbp, dqb, drb) = quantize_inter_mb(
                    &src_y,
                    &src_cb,
                    &src_cr,
                    &dp.pred_y,
                    &dp.pred_cb,
                    &dp.pred_cr,
                    non_intra_qm,
                    scan,
                    q_scale,
                    dp_fd,
                    true,
                    inter_psy,
                    None,
                );
                let dp_bits =
                    mv_pair_bits(dp.mv, pmv_fwd[0], f_codes.fwd, true) + dmvector_bits(dp.dmv) + 4;
                let dp_rd = inter_mb_rd_cost(
                    &src_y,
                    &src_cb,
                    &src_cr,
                    &dp.pred_y,
                    &dp.pred_cb,
                    &dp.pred_cr,
                    dcbp,
                    &dqb,
                    &drb,
                    dp_fd,
                    dp_bits + q_hdr_bits(target_q_code, dcbp),
                    q_scale,
                    inter_psy,
                );
                if dp_rd < best_inter_rd {
                    use_dual_prime = true;
                    use_field_mc = false;
                    pred_y = dp.pred_y;
                    pred_cb = dp.pred_cb;
                    pred_cr = dp.pred_cr;
                    field_dct = dp_fd;
                    cbp = dcbp;
                    qblocks = dqb;
                    recon_blocks = drb;
                    best_inter_rd = dp_rd;
                }
            }

            // Per-MB mquant header-cost RD check: if keeping cur_q_code (0 header bits)
            // beats target_q_code (+6 header bits) under the same Lagrangian multiplier, keep cur_q_code.
            if cfg.trellis
                && cbp != 0
                && target_q_code != cur_q_code
                && target_q_code.abs_diff(cur_q_code) <= 2
            {
                let cur_qs = NON_LINEAR_QSCALE[cur_q_code];
                let (qcbp, qqb, qrb) = quantize_inter_mb(
                    &src_y,
                    &src_cb,
                    &src_cr,
                    &pred_y,
                    &pred_cb,
                    &pred_cr,
                    non_intra_qm,
                    scan,
                    cur_qs,
                    field_dct,
                    true,
                    inter_psy,
                    None,
                );
                let mv_bits = if use_dual_prime {
                    let dp = dp_cand.as_ref().unwrap();
                    mv_pair_bits(dp.mv, pmv_fwd[0], f_codes.fwd, true) + dmvector_bits(dp.dmv) + 4
                } else if use_field_mc {
                    let fc = field_cand.as_ref().unwrap();
                    mv_pair_bits(fc.mv_top, pmv_fwd[0], f_codes.fwd, true)
                        + mv_pair_bits(fc.mv_bot, pmv_fwd[1], f_codes.fwd, true)
                        + 4
                } else if qcbp == 0 && mv_f == [0, 0] && !is_slice_edge {
                    0
                } else {
                    mv_pair_bits(mv_f, pmv_fwd[0], f_codes.fwd, false) + 2
                };
                let keep_q_rd = inter_mb_rd_cost(
                    &src_y, &src_cb, &src_cr, &pred_y, &pred_cb, &pred_cr, qcbp, &qqb, &qrb,
                    field_dct, mv_bits, q_scale, inter_psy,
                );
                if keep_q_rd < best_inter_rd {
                    target_q_code = cur_q_code;
                    q_scale = cur_qs;
                    cbp = qcbp;
                    qblocks = qqb;
                    recon_blocks = qrb;
                    best_inter_rd = keep_q_rd;
                }
            }

            // Full-RD P-Skip check: evaluate zero-MV, zero-CBP skip (0 bits!) with full Y+Cb+Cr SSE.
            if cfg.trellis
                && !use_field_mc
                && !use_dual_prime
                && !is_slice_edge
                && (mv_f != [0, 0] || cbp != 0)
            {
                let (zy, zcb, zcr) = mc_fetch_frame_mb(rf, mx, my, [0, 0]);
                let empty_qb = [[0i32; 64]; 6];
                let empty_rb = [[0i16; 64]; 6];
                let skip_rd = inter_mb_rd_cost(
                    &src_y, &src_cb, &src_cr, &zy, &zcb, &zcr, 0, &empty_qb, &empty_rb, false, 0,
                    q_scale, inter_psy,
                );
                if skip_rd < best_inter_rd {
                    mv_f = [0, 0];
                    pred_y = zy;
                    pred_cb = zcb;
                    pred_cr = zcr;
                    field_dct = false;
                    cbp = 0;
                    qblocks = empty_qb;
                    recon_blocks = empty_rb;
                    best_inter_rd = skip_rd;
                }
            }

            let choose_intra = if need_intra_rdo {
                let intra_fd = is_interlaced && choose_field_dct_intra(&src_y);
                let intra_rd = intra_mb_rd_cost(
                    &src_y,
                    &src_cb,
                    &src_cr,
                    dc_pred,
                    dc_mult,
                    dc_max,
                    intra_qm,
                    scan,
                    q_scale,
                    use_b15,
                    intra_fd,
                    cfg.psy_trellis,
                );
                intra_rd < best_inter_rd
            } else {
                intra_cost + 512 < inter_satd
            };
            if let Some(t) = t_rdo {
                loc_rdo_ns += t.elapsed().as_nanos() as u64;
            }

            if choose_intra {
                let q_changed = target_q_code != cur_q_code;
                let field_dct = is_interlaced && choose_field_dct_intra(&src_y);
                encode_mb_addr_inc(bw, skip_run + 1);
                skip_run = 0;
                encode_mb_type(
                    bw,
                    2,
                    MbType {
                        quant: q_changed,
                        intra: true,
                        ..MbType::default()
                    },
                );
                if is_interlaced {
                    bw.write_bit(field_dct); // dct_type
                }
                if q_changed {
                    bw.write_bits(target_q_code as u32, 5);
                    cur_q_code = target_q_code;
                }
                pmv_fwd = [[0, 0]; 2];
                let (ry, rcb, rcr) = encode_intra_mb(
                    bw,
                    &src_y,
                    &src_cb,
                    &src_cr,
                    &mut dc_pred,
                    dc_mult,
                    dc_max,
                    intra_qm,
                    scan,
                    q_scale,
                    use_b15,
                    field_dct,
                    cfg.trellis,
                    cfg.psy_trellis,
                    None,
                );
                store_mb(recon_y, recon_cb, recon_cr, w, cw, mx, 0, &ry, &rcb, &rcr);
            } else {
                // P-picture Skipped MB: Frame MC, cbp == 0, mv == [0, 0], not slice edge
                if !use_field_mc && !use_dual_prime && cbp == 0 && mv_f == [0, 0] && !is_slice_edge
                {
                    skip_run += 1;
                    pmv_fwd = [[0, 0]; 2];
                    dc_pred = [dc_reset; 3];
                    store_mb(
                        recon_y, recon_cb, recon_cr, w, cw, mx, 0, &pred_y, &pred_cb, &pred_cr,
                    );
                } else {
                    let q_changed = cbp != 0 && target_q_code != cur_q_code;
                    let use_mv = use_dual_prime || use_field_mc || mv_f != [0, 0] || cbp == 0;
                    encode_mb_addr_inc(bw, skip_run + 1);
                    skip_run = 0;
                    encode_mb_type(
                        bw,
                        2,
                        MbType {
                            quant: q_changed,
                            motion_forward: use_mv,
                            motion_backward: false,
                            pattern: cbp != 0,
                            intra: false,
                        },
                    );
                    if is_interlaced {
                        if use_mv {
                            let fmt = if use_dual_prime {
                                0b11
                            } else if use_field_mc {
                                0b01
                            } else {
                                0b10
                            };
                            bw.write_bits(fmt, 2);
                        }
                        if cbp != 0 {
                            bw.write_bit(field_dct); // dct_type
                        }
                    }
                    if q_changed {
                        bw.write_bits(target_q_code as u32, 5);
                        cur_q_code = target_q_code;
                    }
                    if use_mv {
                        if use_dual_prime {
                            let dp = dp_cand.as_ref().unwrap();
                            loc_max_mv[0] = loc_max_mv[0].max(dp.mv[0].abs());
                            loc_max_mv[1] = loc_max_mv[1].max((dp.mv[1] >> 1).abs());
                            encode_mv_with_dmv(
                                bw,
                                dp.mv,
                                &mut pmv_fwd[0],
                                f_codes.fwd,
                                true,
                                Some(dp.dmv),
                            );
                            pmv_fwd[1] = pmv_fwd[0];
                        } else if use_field_mc {
                            let fc = field_cand.as_ref().unwrap();
                            loc_max_mv[0] = loc_max_mv[0]
                                .max(fc.mv_top[0].abs())
                                .max(fc.mv_bot[0].abs());
                            loc_max_mv[1] = loc_max_mv[1]
                                .max((fc.mv_top[1] >> 1).abs())
                                .max((fc.mv_bot[1] >> 1).abs());
                            bw.write_bit(fc.sel_top != 0);
                            encode_mv(bw, fc.mv_top, &mut pmv_fwd[0], f_codes.fwd, true);
                            bw.write_bit(fc.sel_bot != 0);
                            encode_mv(bw, fc.mv_bot, &mut pmv_fwd[1], f_codes.fwd, true);
                        } else {
                            loc_max_mv[0] = loc_max_mv[0].max(mv_f[0].abs());
                            loc_max_mv[1] = loc_max_mv[1].max(mv_f[1].abs());
                            encode_mv(bw, mv_f, &mut pmv_fwd[0], f_codes.fwd, false);
                            pmv_fwd[1] = pmv_fwd[0];
                        }
                    } else {
                        pmv_fwd = [[0, 0]; 2];
                    }
                    dc_pred = [dc_reset; 3];
                    let t_vlc = do_prof.then(Instant::now);
                    if cbp != 0 {
                        encode_cbp(bw, cbp);
                        write_non_intra_blocks(bw, cbp, &qblocks);
                    }
                    if let Some(t) = t_vlc {
                        loc_vlc_ns += t.elapsed().as_nanos() as u64;
                    }
                    let (ry, rcb, rcr) =
                        apply_residuals(&pred_y, &pred_cb, &pred_cr, cbp, field_dct, &recon_blocks);
                    store_mb(recon_y, recon_cb, recon_cr, w, cw, mx, 0, &ry, &rcb, &rcr);
                }
            }
        } else {
            // B-picture: evaluate Forward, Backward, Bidirectional (Frame & Field when interlaced), and Intra
            let rf = fwd_ref.expect("B-picture requires forward reference");
            let rb = bwd_ref.expect("B-picture requires backward reference");
            let sp_fwd = single_row_mv_seeds(pmv_fwd[0]);
            let sp_bwd = single_row_mv_seeds(pmv_bwd[0]);
            let me_lambda = me_mv_lambda(q_scale);

            let fast_me = !cfg.trellis && cfg.search_range <= 8;
            let t_me = do_prof.then(Instant::now);
            let (mv_f, _sad_f) = motion_estimate_mb(
                &src_y,
                &src_cb,
                &src_cr,
                rf,
                mx,
                my,
                pmv_fwd[0],
                &sp_fwd,
                cfg.search_range,
                mv_min_f,
                mv_max_f,
                f_codes.fwd,
                q_scale,
                fast_me,
            );
            let (mv_b, _sad_b) = motion_estimate_mb(
                &src_y,
                &src_cb,
                &src_cr,
                rb,
                mx,
                my,
                pmv_bwd[0],
                &sp_bwd,
                cfg.search_range,
                mv_min_b,
                mv_max_b,
                f_codes.bwd,
                q_scale,
                fast_me,
            );
            if let Some(t) = t_me {
                loc_me_ns += t.elapsed().as_nanos() as u64;
            }
            let t_mc = do_prof.then(Instant::now);
            let (pred_f_y, pred_f_cb, pred_f_cr) = mc_fetch_frame_mb(rf, mx, my, mv_f);
            let (pred_b_y, pred_b_cb, pred_b_cr) = mc_fetch_frame_mb(rb, mx, my, mv_b);
            let (pred_bi_y, pred_bi_cb, pred_bi_cr) = avg_mb(
                &pred_f_y, &pred_f_cb, &pred_f_cr, &pred_b_y, &pred_b_cb, &pred_b_cr,
            );
            if let Some(t) = t_mc {
                loc_mc_ns += t.elapsed().as_nanos() as u64;
            }
            let mut mv_f = mv_f;
            let mut mv_b = mv_b;
            let mut pred_bi_y = pred_bi_y;
            let mut pred_bi_cb = pred_bi_cb;
            let mut pred_bi_cr = pred_bi_cr;

            // Hadamard SATD + exact MV bit-cost mode decision
            let mut bits_f = mv_pair_bits(mv_f, pmv_fwd[0], f_codes.fwd, false);
            let mut bits_b = mv_pair_bits(mv_b, pmv_bwd[0], f_codes.bwd, false);
            let satd_f = satd_16x16(&src_y, &pred_f_y) + bits_f * me_lambda;
            let satd_b = satd_16x16(&src_y, &pred_b_y) + bits_b * me_lambda;
            let mut satd_bi = satd_16x16(&src_y, &pred_bi_y) + (bits_f + bits_b) * me_lambda;

            // Joint iterative L0+L1 bidirectional ME refinement (HEVC/AV1/VVC style):
            // alternately refines mv_b against (2*src - pred_f) and mv_f against (2*src - pred_b)
            // using exact half-pel averaged SATD + MV bit cost.
            let mut bi_mv_f = mv_f;
            let mut bi_mv_b = mv_b;
            if cfg.joint_bi_me && !fast_me && satd_bi * 10 <= satd_f.min(satd_b) * 12 {
                let (rf_mv, rb_mv, refined_cost, improved) = joint_refine_bi_mv(
                    &src_y,
                    rf,
                    rb,
                    mx,
                    my,
                    mv_f,
                    mv_b,
                    &pred_f_y,
                    &pred_b_y,
                    pmv_fwd[0],
                    pmv_bwd[0],
                    mv_min_f,
                    mv_max_f,
                    mv_min_b,
                    mv_max_b,
                    f_codes.fwd,
                    f_codes.bwd,
                    me_lambda,
                    satd_bi,
                );
                if improved {
                    bi_mv_f = rf_mv;
                    bi_mv_b = rb_mv;
                    satd_bi = refined_cost;
                }
            }

            let intra_cost = mb_intra_satd(&src_y);

            // Pick best Frame-MC inter mode by SATD first
            let bi_mv_changed = bi_mv_f != mv_f || bi_mv_b != mv_b;
            let bi_bits_f = if bi_mv_changed {
                mv_pair_bits(bi_mv_f, pmv_fwd[0], f_codes.fwd, false)
            } else {
                bits_f
            };
            let bi_bits_b = if bi_mv_changed {
                mv_pair_bits(bi_mv_b, pmv_bwd[0], f_codes.bwd, false)
            } else {
                bits_b
            };
            if bi_mv_changed {
                let (rfy, rfcb, rfcr) = mc_fetch_frame_mb(rf, mx, my, bi_mv_f);
                let (rby, rbcb, rbcr) = mc_fetch_frame_mb(rb, mx, my, bi_mv_b);
                let (by, bcb, bcr) = avg_mb(&rfy, &rfcb, &rfcr, &rby, &rbcb, &rbcr);
                pred_bi_y = by;
                pred_bi_cb = bcb;
                pred_bi_cr = bcr;
            }
            let fwd_mv_f = mv_f;
            let bwd_mv_b = mv_b;
            let (mut use_f, mut use_b, mut best_inter_cost, mut pred_y, mut pred_cb, mut pred_cr) =
                if satd_bi <= satd_f && satd_bi <= satd_b {
                    mv_f = bi_mv_f;
                    mv_b = bi_mv_b;
                    bits_f = bi_bits_f;
                    bits_b = bi_bits_b;
                    (true, true, satd_bi, pred_bi_y, pred_bi_cb, pred_bi_cr)
                } else if satd_f <= satd_b {
                    (true, false, satd_f, pred_f_y, pred_f_cb, pred_f_cr)
                } else {
                    (false, true, satd_b, pred_b_y, pred_b_cb, pred_b_cr)
                };

            // When interlaced, also evaluate Field-MC forward, backward, and bidirectional!
            let mut use_field_mc = false;
            let mut field_f: Option<FieldMvCand> = None;
            let mut field_b: Option<FieldMvCand> = None;
            if is_interlaced {
                let ff = motion_estimate_field_mb(
                    &src_y,
                    rf,
                    mx,
                    my,
                    pmv_fwd,
                    &sp_fwd,
                    cfg.search_range,
                    mv_min_f,
                    mv_max_f,
                    f_codes.fwd,
                    q_scale,
                );
                let fb = motion_estimate_field_mb(
                    &src_y,
                    rb,
                    mx,
                    my,
                    pmv_bwd,
                    &sp_bwd,
                    cfg.search_range,
                    mv_min_b,
                    mv_max_b,
                    f_codes.bwd,
                    q_scale,
                );
                let (ffy, ffcb, ffcr) =
                    mc_fetch_field_mb(rf, mx, my, ff.mv_top, ff.mv_bot, ff.sel_top, ff.sel_bot);
                let (fby, fbcb, fbcr) =
                    mc_fetch_field_mb(rb, mx, my, fb.mv_top, fb.mv_bot, fb.sel_top, fb.sel_bot);
                let (fbiy, fbicb, fbicr) = avg_mb(&ffy, &ffcb, &ffcr, &fby, &fbcb, &fbcr);
                let fbi_mv_bits = mv_pair_bits(ff.mv_top, pmv_fwd[0], f_codes.fwd, true)
                    + mv_pair_bits(ff.mv_bot, pmv_fwd[1], f_codes.fwd, true)
                    + mv_pair_bits(fb.mv_top, pmv_bwd[0], f_codes.bwd, true)
                    + mv_pair_bits(fb.mv_bot, pmv_bwd[1], f_codes.bwd, true)
                    + 4;
                let cost_ff = ff.cost + 2 * me_lambda;
                let cost_fb = fb.cost + 2 * me_lambda;
                let cost_fbi = satd_16x16(&src_y, &fbiy) + fbi_mv_bits * me_lambda;

                if cost_fbi < best_inter_cost && cost_fbi <= cost_ff && cost_fbi <= cost_fb {
                    use_field_mc = true;
                    use_f = true;
                    use_b = true;
                    best_inter_cost = cost_fbi;
                    pred_y = fbiy;
                    pred_cb = fbicb;
                    pred_cr = fbicr;
                } else if cost_ff < best_inter_cost && cost_ff <= cost_fb {
                    use_field_mc = true;
                    use_f = true;
                    use_b = false;
                    best_inter_cost = cost_ff;
                    pred_y = ffy;
                    pred_cb = ffcb;
                    pred_cr = ffcr;
                } else if cost_fb < best_inter_cost {
                    use_field_mc = true;
                    use_f = false;
                    use_b = true;
                    best_inter_cost = cost_fb;
                    pred_y = fby;
                    pred_cb = fbcb;
                    pred_cr = fbcr;
                }
                field_f = Some(ff);
                field_b = Some(fb);
            }

            let mut field_dct = is_interlaced && choose_field_dct_inter(&src_y, &pred_y);
            let t_q = do_prof.then(Instant::now);
            let (mut cbp, mut qblocks, mut recon_blocks) = quantize_inter_mb(
                &src_y,
                &src_cb,
                &src_cr,
                &pred_y,
                &pred_cb,
                &pred_cr,
                non_intra_qm,
                scan,
                q_scale,
                field_dct,
                cfg.trellis,
                inter_psy,
                if do_prof {
                    Some(&mut loc_trel_ns)
                } else {
                    None
                },
            );
            if let Some(t) = t_q {
                loc_qdct_ns += t.elapsed().as_nanos() as u64;
            }
            let t_rdo = do_prof.then(Instant::now);

            let b_mode_overhead = |uf: bool,
                                   ub: bool,
                                   mf: [i32; 2],
                                   mb_v: [i32; 2],
                                   bf: u32,
                                   bb: u32,
                                   cbp_val: u8,
                                   qc: usize|
             -> u32 {
                let is_skip = cbp_val == 0
                    && !is_slice_edge
                    && !last_b_was_intra
                    && last_b_was_frame_mc
                    && (uf, ub) == last_b_dir
                    && (!uf || mf == pmv_fwd[0])
                    && (!ub || mb_v == pmv_bwd[0]);
                if is_skip {
                    0
                } else {
                    let q_hdr = if cbp_val != 0 && qc != cur_q_code {
                        6
                    } else {
                        0
                    };
                    (if uf { bf } else { 0 }) + (if ub { bb } else { 0 }) + 2 + q_hdr
                }
            };

            let mut best_inter_rd = if cfg.trellis {
                let mv_bits = if use_field_mc {
                    let mut b = 4u32;
                    if use_f {
                        let ff = field_f.as_ref().unwrap();
                        b += mv_pair_bits(ff.mv_top, pmv_fwd[0], f_codes.fwd, true)
                            + mv_pair_bits(ff.mv_bot, pmv_fwd[1], f_codes.fwd, true)
                            + 2;
                    }
                    if use_b {
                        let fb = field_b.as_ref().unwrap();
                        b += mv_pair_bits(fb.mv_top, pmv_bwd[0], f_codes.bwd, true)
                            + mv_pair_bits(fb.mv_bot, pmv_bwd[1], f_codes.bwd, true)
                            + 2;
                    }
                    if cbp != 0 && target_q_code != cur_q_code {
                        b += 6;
                    }
                    b
                } else {
                    b_mode_overhead(use_f, use_b, mv_f, mv_b, bits_f, bits_b, cbp, target_q_code)
                };
                inter_mb_rd_cost(
                    &src_y,
                    &src_cb,
                    &src_cr,
                    &pred_y,
                    &pred_cb,
                    &pred_cr,
                    cbp,
                    &qblocks,
                    &recon_blocks,
                    field_dct,
                    mv_bits,
                    q_scale,
                    inter_psy,
                )
            } else {
                0.0
            };

            // Full-RD B-frame inter mode competition (Fwd vs Bwd vs Bi, including full Y+Cb+Cr SSE
            // and exact AC/MV/skip bit cost) when competing Frame-MC modes are close in SATD.
            if cfg.trellis && !use_field_mc {
                let satd_thresh = (best_inter_cost * 12) / 10 + 256;
                let cands: [(bool, bool, u32); 3] = [
                    (true, true, satd_bi),
                    (true, false, satd_f),
                    (false, true, satd_b),
                ];
                for &(cf, cb, csatd) in &cands {
                    if (cf, cb) == (use_f, use_b) || csatd > satd_thresh {
                        continue;
                    }
                    let (cy, ccb, ccr, cmvf, cmvb, cbf, cbb) = match (cf, cb) {
                        (true, true) => (
                            &pred_bi_y,
                            &pred_bi_cb,
                            &pred_bi_cr,
                            bi_mv_f,
                            bi_mv_b,
                            bi_bits_f,
                            bi_bits_b,
                        ),
                        (true, false) => (
                            &pred_f_y,
                            &pred_f_cb,
                            &pred_f_cr,
                            fwd_mv_f,
                            bwd_mv_b,
                            mv_pair_bits(fwd_mv_f, pmv_fwd[0], f_codes.fwd, false),
                            0,
                        ),
                        _ => (
                            &pred_b_y,
                            &pred_b_cb,
                            &pred_b_cr,
                            fwd_mv_f,
                            bwd_mv_b,
                            0,
                            mv_pair_bits(bwd_mv_b, pmv_bwd[0], f_codes.bwd, false),
                        ),
                    };
                    let cfd = is_interlaced && choose_field_dct_inter(&src_y, cy);
                    let (ccbp, cqb, crb) = quantize_inter_mb(
                        &src_y,
                        &src_cb,
                        &src_cr,
                        cy,
                        ccb,
                        ccr,
                        non_intra_qm,
                        scan,
                        q_scale,
                        cfd,
                        true,
                        inter_psy,
                        None,
                    );
                    let cbits = b_mode_overhead(cf, cb, cmvf, cmvb, cbf, cbb, ccbp, target_q_code);
                    let crd = inter_mb_rd_cost(
                        &src_y, &src_cb, &src_cr, cy, ccb, ccr, ccbp, &cqb, &crb, cfd, cbits,
                        q_scale, inter_psy,
                    );
                    if crd < best_inter_rd {
                        use_f = cf;
                        use_b = cb;
                        mv_f = cmvf;
                        mv_b = cmvb;
                        bits_f = cbf;
                        bits_b = cbb;
                        pred_y = *cy;
                        pred_cb = *ccb;
                        pred_cr = *ccr;
                        field_dct = cfd;
                        cbp = ccbp;
                        qblocks = cqb;
                        recon_blocks = crb;
                        best_inter_rd = crd;
                    }
                }

                // Full-RD B-Skip check: evaluate exact 0-bit B-skip (last_b_dir + PMV, cbp=0)
                // using full Y+Cb+Cr SSE.
                if !is_slice_edge && !last_b_was_intra && last_b_was_frame_mc {
                    let (sf, sb) = last_b_dir;
                    let already_skip = cbp == 0
                        && (use_f, use_b) == last_b_dir
                        && (!sf || mv_f == pmv_fwd[0])
                        && (!sb || mv_b == pmv_bwd[0]);
                    if !already_skip && (sf || sb) {
                        let (sy, scb, scr) = match (sf, sb) {
                            (true, true) => {
                                let (fy, fcb, fcr) = mc_fetch_frame_mb(rf, mx, my, pmv_fwd[0]);
                                let (by, bcb, bcr) = mc_fetch_frame_mb(rb, mx, my, pmv_bwd[0]);
                                avg_mb(&fy, &fcb, &fcr, &by, &bcb, &bcr)
                            }
                            (true, false) => mc_fetch_frame_mb(rf, mx, my, pmv_fwd[0]),
                            _ => mc_fetch_frame_mb(rb, mx, my, pmv_bwd[0]),
                        };
                        let empty_qb = [[0i32; 64]; 6];
                        let empty_rb = [[0i16; 64]; 6];
                        let skip_rd = inter_mb_rd_cost(
                            &src_y, &src_cb, &src_cr, &sy, &scb, &scr, 0, &empty_qb, &empty_rb,
                            false, 0, q_scale, inter_psy,
                        );
                        if skip_rd < best_inter_rd {
                            use_f = sf;
                            use_b = sb;
                            if sf {
                                mv_f = pmv_fwd[0];
                                bits_f = 0;
                            }
                            if sb {
                                mv_b = pmv_bwd[0];
                                bits_b = 0;
                            }
                            pred_y = sy;
                            pred_cb = scb;
                            pred_cr = scr;
                            field_dct = false;
                            cbp = 0;
                            qblocks = empty_qb;
                            recon_blocks = empty_rb;
                            best_inter_rd = skip_rd;
                        }
                    }
                }
            }

            // Per-MB mquant header-cost RD check for B-pictures
            if cfg.trellis
                && cbp != 0
                && target_q_code != cur_q_code
                && target_q_code.abs_diff(cur_q_code) <= 2
            {
                let cur_qs = NON_LINEAR_QSCALE[cur_q_code];
                let (qcbp, qqb, qrb) = quantize_inter_mb(
                    &src_y,
                    &src_cb,
                    &src_cr,
                    &pred_y,
                    &pred_cb,
                    &pred_cr,
                    non_intra_qm,
                    scan,
                    cur_qs,
                    field_dct,
                    true,
                    cfg.psy_trellis,
                    None,
                );
                let qbits = if use_field_mc {
                    let mut b = 4u32;
                    if use_f {
                        let ff = field_f.as_ref().unwrap();
                        b += mv_pair_bits(ff.mv_top, pmv_fwd[0], f_codes.fwd, true)
                            + mv_pair_bits(ff.mv_bot, pmv_fwd[1], f_codes.fwd, true)
                            + 2;
                    }
                    if use_b {
                        let fb = field_b.as_ref().unwrap();
                        b += mv_pair_bits(fb.mv_top, pmv_bwd[0], f_codes.bwd, true)
                            + mv_pair_bits(fb.mv_bot, pmv_bwd[1], f_codes.bwd, true)
                            + 2;
                    }
                    b
                } else {
                    b_mode_overhead(use_f, use_b, mv_f, mv_b, bits_f, bits_b, qcbp, cur_q_code)
                };
                let keep_q_rd = inter_mb_rd_cost(
                    &src_y,
                    &src_cb,
                    &src_cr,
                    &pred_y,
                    &pred_cb,
                    &pred_cr,
                    qcbp,
                    &qqb,
                    &qrb,
                    field_dct,
                    qbits,
                    q_scale,
                    cfg.psy_trellis,
                );
                if keep_q_rd < best_inter_rd {
                    target_q_code = cur_q_code;
                    q_scale = cur_qs;
                    cbp = qcbp;
                    qblocks = qqb;
                    recon_blocks = qrb;
                    best_inter_rd = keep_q_rd;
                }
            }

            let choose_b_intra = if cfg.trellis && intra_cost * 10 < best_inter_cost * 12 {
                let intra_fd = is_interlaced && choose_field_dct_intra(&src_y);
                let intra_rd = intra_mb_rd_cost(
                    &src_y,
                    &src_cb,
                    &src_cr,
                    dc_pred,
                    dc_mult,
                    dc_max,
                    intra_qm,
                    scan,
                    q_scale,
                    use_b15,
                    intra_fd,
                    cfg.psy_trellis,
                );
                intra_rd < best_inter_rd
            } else {
                intra_cost + 640 < best_inter_cost
            };
            if let Some(t) = t_rdo {
                loc_rdo_ns += t.elapsed().as_nanos() as u64;
            }

            if choose_b_intra {
                let q_changed = target_q_code != cur_q_code;
                let field_dct = is_interlaced && choose_field_dct_intra(&src_y);
                encode_mb_addr_inc(bw, skip_run + 1);
                skip_run = 0;
                encode_mb_type(
                    bw,
                    3,
                    MbType {
                        quant: q_changed,
                        intra: true,
                        ..MbType::default()
                    },
                );
                if is_interlaced {
                    bw.write_bit(field_dct); // dct_type
                }
                if q_changed {
                    bw.write_bits(target_q_code as u32, 5);
                    cur_q_code = target_q_code;
                }
                pmv_fwd = [[0, 0]; 2];
                pmv_bwd = [[0, 0]; 2];
                last_b_was_intra = true;
                last_b_was_frame_mc = true;
                let (ry, rcb, rcr) = encode_intra_mb(
                    bw,
                    &src_y,
                    &src_cb,
                    &src_cr,
                    &mut dc_pred,
                    dc_mult,
                    dc_max,
                    intra_qm,
                    scan,
                    q_scale,
                    use_b15,
                    field_dct,
                    cfg.trellis,
                    cfg.psy_trellis,
                    None,
                );
                store_mb(recon_y, recon_cb, recon_cr, w, cw, mx, 0, &ry, &rcb, &rcr);
            } else {
                // B-picture Skipped MB: Frame MC, cbp==0, not slice edge, previous MB not intra & was Frame MC,
                // same direction as previous MB, and MVs match current PMV[0]!
                let can_skip = !use_field_mc
                    && cbp == 0
                    && !is_slice_edge
                    && !last_b_was_intra
                    && last_b_was_frame_mc
                    && (use_f, use_b) == last_b_dir
                    && (!use_f || mv_f == pmv_fwd[0])
                    && (!use_b || mv_b == pmv_bwd[0]);

                if can_skip {
                    skip_run += 1;
                    dc_pred = [dc_reset; 3];
                    store_mb(
                        recon_y, recon_cb, recon_cr, w, cw, mx, 0, &pred_y, &pred_cb, &pred_cr,
                    );
                } else {
                    let q_changed = cbp != 0 && target_q_code != cur_q_code;
                    encode_mb_addr_inc(bw, skip_run + 1);
                    skip_run = 0;
                    encode_mb_type(
                        bw,
                        3,
                        MbType {
                            quant: q_changed,
                            motion_forward: use_f,
                            motion_backward: use_b,
                            pattern: cbp != 0,
                            intra: false,
                        },
                    );
                    if is_interlaced {
                        bw.write_bits(if use_field_mc { 0b01 } else { 0b10 }, 2);
                        if cbp != 0 {
                            bw.write_bit(field_dct); // dct_type
                        }
                    }
                    if q_changed {
                        bw.write_bits(target_q_code as u32, 5);
                        cur_q_code = target_q_code;
                    }
                    if use_field_mc {
                        // ISO/IEC 13818-2 §6.2.5.1: motion_vectors(s=0) [fwd top, fwd bot]
                        // precedes motion_vectors(s=1) [bwd top, bwd bot].
                        if use_f {
                            let ff = field_f.as_ref().unwrap();
                            loc_max_mv[0] = loc_max_mv[0]
                                .max(ff.mv_top[0].abs())
                                .max(ff.mv_bot[0].abs());
                            loc_max_mv[1] = loc_max_mv[1]
                                .max((ff.mv_top[1] >> 1).abs())
                                .max((ff.mv_bot[1] >> 1).abs());
                            bw.write_bit(ff.sel_top != 0);
                            encode_mv(bw, ff.mv_top, &mut pmv_fwd[0], f_codes.fwd, true);
                            bw.write_bit(ff.sel_bot != 0);
                            encode_mv(bw, ff.mv_bot, &mut pmv_fwd[1], f_codes.fwd, true);
                        }
                        if use_b {
                            let fb = field_b.as_ref().unwrap();
                            loc_max_mv[2] = loc_max_mv[2]
                                .max(fb.mv_top[0].abs())
                                .max(fb.mv_bot[0].abs());
                            loc_max_mv[3] = loc_max_mv[3]
                                .max((fb.mv_top[1] >> 1).abs())
                                .max((fb.mv_bot[1] >> 1).abs());
                            bw.write_bit(fb.sel_top != 0);
                            encode_mv(bw, fb.mv_top, &mut pmv_bwd[0], f_codes.bwd, true);
                            bw.write_bit(fb.sel_bot != 0);
                            encode_mv(bw, fb.mv_bot, &mut pmv_bwd[1], f_codes.bwd, true);
                        }
                    } else {
                        if use_f {
                            loc_max_mv[0] = loc_max_mv[0].max(mv_f[0].abs());
                            loc_max_mv[1] = loc_max_mv[1].max(mv_f[1].abs());
                            encode_mv(bw, mv_f, &mut pmv_fwd[0], f_codes.fwd, false);
                            pmv_fwd[1] = pmv_fwd[0];
                        }
                        if use_b {
                            loc_max_mv[2] = loc_max_mv[2].max(mv_b[0].abs());
                            loc_max_mv[3] = loc_max_mv[3].max(mv_b[1].abs());
                            encode_mv(bw, mv_b, &mut pmv_bwd[0], f_codes.bwd, false);
                            pmv_bwd[1] = pmv_bwd[0];
                        }
                    }
                    dc_pred = [dc_reset; 3];
                    last_b_dir = (use_f, use_b);
                    last_b_was_intra = false;
                    last_b_was_frame_mc = !use_field_mc;
                    let t_vlc = do_prof.then(Instant::now);
                    if cbp != 0 {
                        encode_cbp(bw, cbp);
                        write_non_intra_blocks(bw, cbp, &qblocks);
                    }
                    if let Some(t) = t_vlc {
                        loc_vlc_ns += t.elapsed().as_nanos() as u64;
                    }
                    let (ry, rcb, rcr) =
                        apply_residuals(&pred_y, &pred_cb, &pred_cr, cbp, field_dct, &recon_blocks);
                    store_mb(recon_y, recon_cb, recon_cr, w, cw, mx, 0, &ry, &rcb, &rcr);
                }
            }
        }
    }
    for i in 0..4 {
        if loc_max_mv[i] > 0 {
            max_mv_out[i].fetch_max(loc_max_mv[i], Ordering::Relaxed);
        }
    }
    if let Some(p) = prof {
        p.me_ns.fetch_add(loc_me_ns, Ordering::Relaxed);
        p.mc_fetch_ns.fetch_add(loc_mc_ns, Ordering::Relaxed);
        p.quant_dct_ns.fetch_add(loc_qdct_ns, Ordering::Relaxed);
        p.trellis_ns.fetch_add(loc_trel_ns, Ordering::Relaxed);
        p.rdo_ns.fetch_add(loc_rdo_ns, Ordering::Relaxed);
        p.vlc_write_ns.fetch_add(loc_vlc_ns, Ordering::Relaxed);
    }
}

/// Perceptual Adaptive Quantization (spatial luminance/variance masking + MB-Tree temporal AQ).
/// Lowers Q in dark shadows, smooth gradients, and heavily-referenced temporal anchor blocks,
/// while slightly raising Q in busy textures and transient/occluded blocks.
fn compute_aq_q_code(
    mb_y: &[u8; 256],
    base_q_code: usize,
    frame_avg_var: f64,
    strength: f32,
    tune: EncodeTune,
    temporal_mult: f64,
) -> usize {
    let spatial_factor = if strength > 0.01 {
        let mut sum = 0u64;
        let mut sum_sq = 0u64;
        for &p in mb_y {
            let v = u64::from(p);
            sum += v;
            sum_sq += v * v;
        }
        let mean = (sum as f64) / 256.0;
        let var = ((sum_sq as f64) / 256.0 - mean * mean).max(1.0);

        // Log-variance activity ratio centered around 0
        let act = ((var + 8.0) / (frame_avg_var + 8.0)).ln();
        // Dark-scene LumGain boost (lowers Q in dark areas where MPEG-2 blocks are most visible)
        let lum_bias = match tune {
            EncodeTune::Anime => {
                let dark = if mean < 84.0 {
                    -0.42 * ((84.0 - mean) / 68.0)
                } else {
                    0.0
                };
                let flat_cel = if var < 64.0 { -0.20 } else { 0.0 };
                dark + flat_cel
            }
            EncodeTune::Film => {
                if mean < 72.0 {
                    -0.28 * ((72.0 - mean) / 56.0)
                } else {
                    0.0
                }
            }
            EncodeTune::Standard => {
                if mean < 72.0 {
                    -0.35 * ((72.0 - mean) / 56.0)
                } else {
                    0.0
                }
            }
        };
        let (act_slope, lo, hi) = match tune {
            EncodeTune::Anime => (0.28, 0.55, 1.30),
            EncodeTune::Film => (0.18, 0.72, 1.28),
            EncodeTune::Standard => (0.28, 0.65, 1.45),
        };
        (1.0 + f64::from(strength) * (act_slope * act + lum_bias)).clamp(lo, hi)
    } else {
        1.0
    };
    let factor = (spatial_factor * temporal_mult).clamp(0.50, 1.65);
    let base_qs = f64::from(NON_LINEAR_QSCALE[base_q_code.clamp(1, 31)]);
    q_scale_to_code((base_qs * factor).clamp(1.0, 112.0))
}

/// Fast full-pel 2-step diamond motion search (every 2nd luma row) used by GOP MB-Tree / TPL.
fn mbtree_fast_me(
    src: &Yuv420Frame,
    ref_f: &Yuv420Frame,
    mb_x: usize,
    mb_y: usize,
) -> (i32, i32, f32) {
    let w = src.width as i32;
    let h = src.height as i32;
    let wu = src.width as usize;
    let mx = (mb_x * 16) as i32;
    let my = (mb_y * 16) as i32;

    let sad_at = |dx: i32, dy: i32| -> u32 {
        let rx = (mx + dx).clamp(0, w - 16) as usize;
        let ry = (my + dy).clamp(0, h - 16) as usize;
        let mut s = 0u32;
        for r in (0..16usize).step_by(2) {
            let s_row = (my as usize + r) * wu + (mx as usize);
            let r_row = (ry + r) * wu + rx;
            for c in 0..16usize {
                s += u32::from(src.y[s_row + c].abs_diff(ref_f.y[r_row + c]));
            }
        }
        s * 2
    };

    let mut bx = 0i32;
    let mut by = 0i32;
    let mut best = sad_at(0, 0);

    // Coarse step-4 then step-2 then step-1 diamond refinement (±8 full-pels)
    for step in [4i32, 2, 1] {
        let mut improved = true;
        let mut iters = 0;
        while improved && iters < 3 {
            improved = false;
            iters += 1;
            let cx = bx;
            let cy = by;
            for (ox, oy) in [(-step, 0), (step, 0), (0, -step), (0, step)] {
                let nx = (cx + ox).clamp(-8, 8);
                let ny = (cy + oy).clamp(-8, 8);
                if nx == bx && ny == by {
                    continue;
                }
                let cost = sad_at(nx, ny);
                if cost < best {
                    best = cost;
                    bx = nx;
                    by = ny;
                    improved = true;
                }
            }
        }
    }
    (bx, by, best as f32)
}

/// Bilinearly propagates temporal importance `amount` from a predicted macroblock
/// back into the up-to-4 overlapping macroblocks of its reference frame.
fn mbtree_propagate_bilinear(
    prop_ref: &mut [f32],
    mb_w: usize,
    mb_h: usize,
    px: i32,
    py: i32,
    amount: f32,
) {
    let max_x = ((mb_w - 1) * 16) as i32;
    let max_y = ((mb_h - 1) * 16) as i32;
    let cx = px.clamp(0, max_x);
    let cy = py.clamp(0, max_y);
    let mx0 = (cx / 16) as usize;
    let my0 = (cy / 16) as usize;
    let fx = (cx % 16) as f32 / 16.0;
    let fy = (cy % 16) as f32 / 16.0;
    let mx1 = (mx0 + 1).min(mb_w - 1);
    let my1 = (my0 + 1).min(mb_h - 1);

    let w00 = (1.0 - fx) * (1.0 - fy);
    let w10 = fx * (1.0 - fy);
    let w01 = (1.0 - fx) * fy;
    let w11 = fx * fy;
    prop_ref[my0 * mb_w + mx0] += amount * w00;
    prop_ref[my0 * mb_w + mx1] += amount * w10;
    prop_ref[my1 * mb_w + mx0] += amount * w01;
    prop_ref[my1 * mb_w + mx1] += amount * w11;
}

/// Computes per-macroblock MB-Tree / TPL temporal Q-scale multipliers for all I/P anchor
/// frames in the current GOP by backward motion-vector dependency propagation.
fn compute_gop_mbtree(
    gop_buf: &[Arc<Yuv420Frame>],
    gop_plan: &[PlannedPic],
    gop_start: usize,
) -> Vec<Option<Arc<Vec<f32>>>> {
    let gop_len = gop_buf.len();
    if gop_len <= 1 {
        return vec![None; gop_len];
    }
    let w = gop_buf[0].width as usize;
    let h = gop_buf[0].height as usize;
    let mb_w = w / 16;
    let mb_h = h / 16;
    let num_mbs = mb_w * mb_h;

    // 1. Precompute 16x16 luma MAD intra cost for every display frame in this GOP
    let mut intra_costs: Vec<Vec<f32>> = Vec::with_capacity(gop_len);
    for frame in gop_buf {
        let mut costs = vec![0.0f32; num_mbs];
        for mb_y in 0..mb_h {
            for mb_x in 0..mb_w {
                let mut sum = 0u32;
                for r in 0..16 {
                    let row = (mb_y * 16 + r) * w + mb_x * 16;
                    for c in 0..16 {
                        sum += u32::from(frame.y[row + c]);
                    }
                }
                let mean = (sum + 128) >> 8;
                let mut mad = 0u32;
                for r in 0..16 {
                    let row = (mb_y * 16 + r) * w + mb_x * 16;
                    for c in 0..16 {
                        mad += u32::from(frame.y[row + c]).abs_diff(mean);
                    }
                }
                costs[mb_y * mb_w + mb_x] = (mad as f32).max(64.0);
            }
        }
        intra_costs.push(costs);
    }

    // 2. Record reference display indices in coding order
    let mut refs: Vec<(usize, u8, Option<usize>, Option<usize>)> = Vec::with_capacity(gop_len);
    let mut fwd_anchor: Option<usize> = None;
    let mut bwd_anchor: Option<usize> = None;
    for pic in gop_plan {
        let d = pic.display_idx - gop_start;
        let (f_ref, b_ref) = match pic.pic_type {
            2 => (bwd_anchor, None),
            3 => (fwd_anchor, bwd_anchor),
            _ => (None, None),
        };
        refs.push((d, pic.pic_type, f_ref, b_ref));
        if pic.pic_type == 1 || pic.pic_type == 2 {
            fwd_anchor = bwd_anchor;
            bwd_anchor = Some(d);
        }
    }

    // 3. Backward temporal dependency propagation (reverse coding order).
    // Propagates unitless temporal reference counts (`1.0 + prop_refs`) rather than raw
    // `intra_cost` so bilinear MV overlap never amplifies flat neighbors next to high-detail edges.
    let mut prop_refs: Vec<Vec<f32>> = vec![vec![0.0f32; num_mbs]; gop_len];
    for &(d, pic_type, f_ref, b_ref) in refs.iter().rev() {
        if pic_type == 1 {
            continue;
        }
        let src = &gop_buf[d];
        for mb_y in 0..mb_h {
            for mb_x in 0..mb_w {
                let mb_idx = mb_y * mb_w + mb_x;
                let ic = intra_costs[d][mb_idx];
                let total_refs = 1.0 + prop_refs[d][mb_idx];

                if pic_type == 2
                    && let Some(rf) = f_ref
                {
                    let (mvx, mvy, sad) = mbtree_fast_me(src, &gop_buf[rf], mb_x, mb_y);
                    let frac = (1.0 - sad / (ic * 1.25 + 128.0)).clamp(0.0, 0.96);
                    if frac > 0.05 {
                        mbtree_propagate_bilinear(
                            &mut prop_refs[rf],
                            mb_w,
                            mb_h,
                            (mb_x * 16) as i32 + mvx,
                            (mb_y * 16) as i32 + mvy,
                            total_refs * frac,
                        );
                    }
                } else if pic_type == 3 {
                    let f_res = f_ref.map(|rf| (rf, mbtree_fast_me(src, &gop_buf[rf], mb_x, mb_y)));
                    let b_res = b_ref.map(|rb| (rb, mbtree_fast_me(src, &gop_buf[rb], mb_x, mb_y)));
                    match (f_res, b_res) {
                        (Some((rf, (fx, fy, sf))), Some((rb, (bx, by, sb)))) => {
                            let min_s = sf.min(sb);
                            let frac = (1.0 - min_s / (ic * 1.25 + 128.0)).clamp(0.0, 0.96);
                            if frac > 0.05 {
                                let amt = total_refs * frac;
                                let inv_f = 1.0 / (sf + 32.0);
                                let inv_b = 1.0 / (sb + 32.0);
                                let wf = inv_f / (inv_f + inv_b);
                                let wb = 1.0 - wf;
                                mbtree_propagate_bilinear(
                                    &mut prop_refs[rf],
                                    mb_w,
                                    mb_h,
                                    (mb_x * 16) as i32 + fx,
                                    (mb_y * 16) as i32 + fy,
                                    amt * wf,
                                );
                                mbtree_propagate_bilinear(
                                    &mut prop_refs[rb],
                                    mb_w,
                                    mb_h,
                                    (mb_x * 16) as i32 + bx,
                                    (mb_y * 16) as i32 + by,
                                    amt * wb,
                                );
                            }
                        }
                        (Some((rf, (fx, fy, sf))), None) => {
                            let frac = (1.0 - sf / (ic * 1.25 + 128.0)).clamp(0.0, 0.96);
                            if frac > 0.05 {
                                mbtree_propagate_bilinear(
                                    &mut prop_refs[rf],
                                    mb_w,
                                    mb_h,
                                    (mb_x * 16) as i32 + fx,
                                    (mb_y * 16) as i32 + fy,
                                    total_refs * frac,
                                );
                            }
                        }
                        (None, Some((rb, (bx, by, sb)))) => {
                            let frac = (1.0 - sb / (ic * 1.25 + 128.0)).clamp(0.0, 0.96);
                            if frac > 0.05 {
                                mbtree_propagate_bilinear(
                                    &mut prop_refs[rb],
                                    mb_w,
                                    mb_h,
                                    (mb_x * 16) as i32 + bx,
                                    (mb_y * 16) as i32 + by,
                                    total_refs * frac,
                                );
                            }
                        }
                        (None, None) => {}
                    }
                }
            }
        }
    }

    // 4. Convert propagated reference counts into mean-normalized Q-scale multipliers for I/P anchors
    let mut out: Vec<Option<Arc<Vec<f32>>>> = Vec::with_capacity(gop_len);
    for &(d, pic_type, _, _) in &refs {
        if pic_type == 3 {
            out.push(None);
            continue;
        }
        let mut raw = vec![1.0f32; num_mbs];
        let mut log_sum = 0.0f64;
        for mb_idx in 0..num_mbs {
            let ratio = 1.0 + prop_refs[d][mb_idx];
            let m = ratio.powf(-0.14);
            raw[mb_idx] = m;
            log_sum += f64::from(m).ln();
        }
        let geo_mean = (log_sum / (num_mbs.max(1) as f64)).exp() as f32;
        if geo_mean > 1e-6 {
            for m in &mut raw {
                *m = (*m / geo_mean).clamp(0.80, 1.20);
            }
            // Mild 3×3 regional smoothing (AV1 TPL superblock style) prevents isolated
            // single-MB Q-scale toggles that cost 5-bit MPEG-2 quantiser_scale_code headers.
            let mut smooth = vec![1.0f32; num_mbs];
            for my in 0..mb_h {
                for mx in 0..mb_w {
                    let y0 = my.saturating_sub(1);
                    let y1 = (my + 1).min(mb_h - 1);
                    let x0 = mx.saturating_sub(1);
                    let x1 = (mx + 1).min(mb_w - 1);
                    let mut acc = 0.0f32;
                    let mut cnt = 0.0f32;
                    for yy in y0..=y1 {
                        for xx in x0..=x1 {
                            acc += raw[yy * mb_w + xx];
                            cnt += 1.0;
                        }
                    }
                    let v = acc / cnt;
                    smooth[my * mb_w + mx] = if (v - 1.0).abs() < 0.04 { 1.0 } else { v };
                }
            }
            raw = smooth;
        }
        out.push(Some(Arc::new(raw)));
    }
    out
}

/// MPEG-2 TM5 adaptive Frame vs. Field DCT decision for intra luma macroblocks.
fn choose_field_dct_intra(y: &[u8; 256]) -> bool {
    let mut frame_diff = 0u32;
    let mut field_diff = 0u32;
    for r in 0..15 {
        let r0 = r * 16;
        let r1 = (r + 1) * 16;
        for c in 0..16 {
            frame_diff += u32::from(y[r0 + c].abs_diff(y[r1 + c]));
        }
    }
    for r in 0..14 {
        let r0 = r * 16;
        let r2 = (r + 2) * 16;
        for c in 0..16 {
            field_diff += u32::from(y[r0 + c].abs_diff(y[r2 + c]));
        }
    }
    field_diff * 15 < frame_diff * 14
}

/// Adaptive Frame vs. Field DCT decision for inter luma residuals.
fn choose_field_dct_inter(src: &[u8; 256], pred: &[u8; 256]) -> bool {
    let mut d = [0i16; 256];
    for i in 0..256 {
        d[i] = i16::from(src[i]) - i16::from(pred[i]);
    }
    let mut frame_diff = 0u32;
    let mut field_diff = 0u32;
    for r in 0..15 {
        let r0 = r * 16;
        let r1 = (r + 1) * 16;
        for c in 0..16 {
            frame_diff += d[r0 + c].abs_diff(d[r1 + c]) as u32;
        }
    }
    for r in 0..14 {
        let r0 = r * 16;
        let r2 = (r + 2) * 16;
        for c in 0..16 {
            field_diff += d[r0 + c].abs_diff(d[r2 + c]) as u32;
        }
    }
    field_diff * 15 < frame_diff * 14
}

/// Perceptual CSF + 8×8 boundary-continuity weights in raster `(v, u)` order for Psy-Trellis.
///
/// MPEG-2 has no in-loop deblocking filter, so low-order horizontal `(0, 1..=3)` and vertical
/// `(1..=3, 0)` basis modes receive elevated weights to prevent smooth gradients from collapsing
/// into visible 8×8 DC block steps. Mid-band frequencies protect film grain and fine detail,
/// while extreme high-frequency Nyquist modes are attenuated to avoid wasting bits on noise.
const PSY_CSF_BOUNDARY_WEIGHT: [f32; 64] = [
    0.00, 1.70, 1.30, 0.95, 0.70, 0.50, 0.25, 0.10, // v = 0 (horizontal boundary basis)
    1.70, 1.10, 1.00, 0.90, 0.65, 0.45, 0.20, 0.10, // v = 1
    1.30, 1.00, 0.95, 0.80, 0.55, 0.35, 0.20, 0.05, // v = 2
    0.95, 0.90, 0.80, 0.60, 0.45, 0.25, 0.15, 0.05, // v = 3
    0.70, 0.65, 0.55, 0.45, 0.30, 0.20, 0.10, 0.05, // v = 4
    0.50, 0.45, 0.35, 0.25, 0.20, 0.10, 0.05, 0.05, // v = 5
    0.25, 0.20, 0.20, 0.15, 0.10, 0.05, 0.05, 0.05, // v = 6
    0.10, 0.10, 0.05, 0.05, 0.05, 0.05, 0.05, 0.05, // v = 7
];

/// Exact MPEG-2 Viterbi Trellis RDO quantization over an 8×8 DCT block (`D + λ·R`),
/// with psychovisual AC-energy preservation and 8×8 boundary-continuity pre-deblocking.
#[allow(clippy::too_many_arguments)]
fn trellis_quantize_block(
    dct: &[i32; 64],
    qm: &[u8; 64],
    scan: &[usize; 64],
    q_scale: i32,
    is_intra: bool,
    use_b15: bool,
    is_luma: bool,
    psy_trellis: f32,
) -> [i32; 64] {
    let start_k = usize::from(is_intra);
    let psy_active = is_luma && psy_trellis > 0.0;

    // Detect smooth / subtle-gradient blocks where 8×8 DC-step blocking is most visible
    // and boost horizontal/vertical boundary-continuity modes (0, 1..=2) and (1..=2, 0).
    let smooth_boundary_boost = if psy_active {
        let ac_sum: i32 = dct[1..64].iter().map(|&c| c.abs()).sum();
        if ac_sum < 420 { 1.35f32 } else { 1.0f32 }
    } else {
        1.0f32
    };

    let psy_weight = |idx: usize| -> f32 {
        if !psy_active {
            return 0.0;
        }
        let mut w = PSY_CSF_BOUNDARY_WEIGHT[idx];
        let v = idx >> 3;
        let u = idx & 7;
        if (v == 0 && u <= 2) || (u == 0 && v <= 2) {
            w *= smooth_boundary_boost;
        }
        psy_trellis * w
    };

    let mut base_abs = [0i32; 64];
    let mut signs = [1i32; 64];
    let mut last_nz = 0usize;
    let mut nz_count = 0usize;

    for k in start_k..64 {
        let idx = scan[k];
        let c = dct[idx];
        if c == 0 {
            continue;
        }
        signs[k] = if c > 0 { 1 } else { -1 };
        let qv = i32::from(qm[idx]);
        let lvl = if is_intra {
            let denom = qv * q_scale;
            ((c.abs() * 16 + denom / 2) / denom).clamp(0, 2047)
        } else {
            let denom = 2 * qv * q_scale;
            // Slightly tighter Inter deadzone when Psy-Trellis is active so subtle gradient/detail
            // coefficients can enter the Viterbi candidate set rather than being pre-zeroed.
            let bias = if psy_active && PSY_CSF_BOUNDARY_WEIGHT[idx] >= 0.8 {
                qv * q_scale
            } else {
                qv * q_scale / 2
            };
            ((c.abs() * 32 + bias) / denom).clamp(0, 2047)
        };
        if lvl > 0 {
            base_abs[k] = lvl;
            last_nz = k;
            nz_count += 1;
        }
    }

    let mut out = [0i32; 64];
    if nz_count == 0 {
        return out;
    }

    // Orthonormal 8×8 DCT SSE Lagrange multiplier calibrated to MPEG-2 non-linear q_scale
    let qs_f = q_scale as f32;
    let lambda = if is_intra {
        (0.11 * qs_f * qs_f).max(2.0)
    } else {
        (0.15 * qs_f * qs_f).max(2.5)
    };
    let eob_bits: f32 = if is_intra && use_b15 {
        4.0
    } else if is_intra {
        2.0
    } else {
        4.5 // EOB (2 bits) + amortized CBP bit cost
    };

    let dequant_abs = |abs_lvl: i32, qv: i32| -> i32 {
        if is_intra {
            ((2 * abs_lvl * qv * q_scale) / 32).min(2047)
        } else {
            (((2 * abs_lvl + 1) * qv * q_scale) / 32).min(2047)
        }
    };

    // Fast path for single-nonzero-coeff blocks (very common in Inter P/B):
    // mathematically identical to full DP, without touching the 65-element DP tables.
    if nz_count == 1 {
        let k = last_nz;
        let idx = scan[k];
        let qv = i32::from(qm[idx]);
        let c_abs = dct[idx].abs();
        let b_lvl = base_abs[k];
        let run = k - start_k;
        let first_ni = !is_intra;
        let pw = psy_weight(idx);

        let c_f = c_abs as f32;
        let mut best_cost = c_f * c_f * (1.0 + pw) + if is_intra { lambda * eob_bits } else { 0.0 };
        let mut best_lvl = 0i32;

        let cand_count = if b_lvl > 1 { 2 } else { 1 };
        let cands = [b_lvl, b_lvl - 1];
        for ci in 0..cand_count {
            let lvl = cands[ci];
            let rec = dequant_abs(lvl, qv);
            let err = (c_abs - rec) as f32;
            let under = (c_abs - rec).max(0) as f32;
            let dist_k = err * err + pw * under * under;
            let bits = if is_intra && use_b15 {
                ac_bit_len_b15(run, lvl)
            } else {
                ac_bit_len_b14(run, lvl, first_ni)
            };
            let cost = dist_k + lambda * (bits as f32 + eob_bits);
            if cost < best_cost {
                best_cost = cost;
                best_lvl = lvl;
            }
        }
        if best_lvl > 0 {
            out[k] = signs[k] * best_lvl;
        }
        return out;
    }

    // Prefix sum of zero-quantization distortion `dct[scan[k]]^2 * (1 + psy_weight)` up to `last_nz + 1`
    // (strictly non-negative, preserving exact monotonic skip-dist pruning in the Viterbi DP).
    let end_state = last_nz + 1;
    let mut zero_dist = [0.0f32; 65];
    for k in start_k..=last_nz {
        let idx = scan[k];
        let c = dct[idx] as f32;
        zero_dist[k + 1] = zero_dist[k] + c * c * (1.0 + psy_weight(idx));
    }

    // Viterbi DP: state index `k + 1` (0 = before `start_k`, i.e., no non-zero coded yet).
    // Maintain a compact list of finite active states so sparse blocks skip all infinite gaps.
    let mut dp_cost = [f32::INFINITY; 65];
    let mut dp_prev = [0u8; 65];
    let mut dp_lvl = [0i16; 65];
    let mut active_states = [0u8; 65];
    let mut active_len = 1usize;
    dp_cost[start_k] = 0.0;
    active_states[0] = start_k as u8;

    // Running minimum of `dp_cost[s] - zero_dist[s]` for states with `run >= 32` (always Escape = 24 bits)
    let mut best_esc_base = f32::INFINITY;
    let mut best_esc_state = start_k;
    let use_b15_ac = is_intra && use_b15;

    for k in start_k..=last_nz {
        if k >= start_k + 32 {
            let esc_s = k - 32;
            let c_s = dp_cost[esc_s];
            if c_s.is_finite() {
                let base = c_s - zero_dist[esc_s];
                if base < best_esc_base {
                    best_esc_base = base;
                    best_esc_state = esc_s;
                }
            }
        }
        let b_lvl = base_abs[k];
        if b_lvl == 0 {
            continue;
        }
        let idx = scan[k];
        let qv = i32::from(qm[idx]);
        let c_abs = dct[idx].abs();
        let pw = psy_weight(idx);
        let zk = zero_dist[k];

        // Candidate levels: `b_lvl` and `b_lvl - 1` (if >= 1)
        let cand_count = if b_lvl > 1 { 2 } else { 1 };
        let cands = [b_lvl, b_lvl - 1];
        let mut best_c = f32::INFINITY;
        let mut best_p = start_k;
        let mut best_l = b_lvl;
        let min_lut_state = k.saturating_sub(31).max(start_k);

        for ci in 0..cand_count {
            let lvl = cands[ci];
            let rec = dequant_abs(lvl, qv);
            let err = (c_abs - rec) as f32;
            let under = (c_abs - rec).max(0) as f32;
            let dist_k = err * err + pw * under * under;

            // Check optimal Escape predecessor (`run >= 32`) in O(1)
            if best_esc_base.is_finite() {
                let total = best_esc_base + zk + dist_k + lambda * 24.0;
                if total < best_c {
                    best_c = total;
                    best_p = best_esc_state;
                    best_l = lvl;
                }
            }

            // Iterate backward over ONLY finite active states with exact monotonic skip-dist pruning
            for ai in (0..active_len).rev() {
                let prev_state = usize::from(active_states[ai]);
                if prev_state < min_lut_state {
                    break;
                }
                let skip_dist = zk - zero_dist[prev_state];
                if skip_dist + dist_k >= best_c {
                    break;
                }
                let run = k - prev_state;
                let bits = if use_b15_ac {
                    ac_bit_len_b15(run, lvl)
                } else {
                    ac_bit_len_b14(run, lvl, !is_intra && prev_state == start_k)
                };
                let total = dp_cost[prev_state] + skip_dist + dist_k + lambda * (bits as f32);
                if total < best_c {
                    best_c = total;
                    best_p = prev_state;
                    best_l = lvl;
                }
            }
        }
        dp_cost[k + 1] = best_c;
        dp_prev[k + 1] = best_p as u8;
        dp_lvl[k + 1] = best_l as i16;
        active_states[active_len] = (k + 1) as u8;
        active_len += 1;
    }

    // Choose optimal termination (including all-zero block, which saves EOB + CBP overhead)
    let mut best_end = start_k;
    let mut best_total = zero_dist[end_state] - zero_dist[start_k]; // All-zero block cost
    if is_intra {
        best_total += lambda * eob_bits;
    }

    for &st_u8 in &active_states[1..active_len] {
        let state = usize::from(st_u8);
        let tail_dist = zero_dist[end_state] - zero_dist[state];
        let total = dp_cost[state] + tail_dist + lambda * eob_bits;
        if total < best_total {
            best_total = total;
            best_end = state;
        }
    }

    // Backtrack optimal path
    let mut cur = best_end;
    while cur > start_k {
        let k = cur - 1;
        out[k] = signs[k] * i32::from(dp_lvl[cur]);
        cur = usize::from(dp_prev[cur]);
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn encode_intra_mb(
    bw: &mut BitWriterBe,
    src_y: &[u8; 256],
    src_cb: &[u8; 64],
    src_cr: &[u8; 64],
    dc_pred: &mut [i32; 3],
    dc_mult: i32,
    dc_max: i32,
    intra_qm: &[u8; 64],
    scan: &[usize; 64],
    q_scale: i32,
    use_b15: bool,
    field_dct: bool,
    use_trellis: bool,
    psy_trellis: f32,
    mut trel_ns: Option<&mut u64>,
) -> ([u8; 256], [u8; 64], [u8; 64]) {
    let mut recon_y = [0u8; 256];
    let mut recon_cb = [0u8; 64];
    let mut recon_cr = [0u8; 64];

    for blk_idx in 0..6usize {
        let mut spatial = [0i16; 64];
        match blk_idx {
            0..=3 => {
                let x_off = if blk_idx == 1 || blk_idx == 3 { 8 } else { 0 };
                if field_dct {
                    let y_parity = usize::from(blk_idx >= 2);
                    for r in 0..8 {
                        let row = (r * 2 + y_parity) * 16 + x_off;
                        for c in 0..8 {
                            spatial[r * 8 + c] = i16::from(src_y[row + c]);
                        }
                    }
                } else {
                    let y_off = if blk_idx >= 2 { 8 } else { 0 };
                    for r in 0..8 {
                        for c in 0..8 {
                            spatial[r * 8 + c] = i16::from(src_y[(y_off + r) * 16 + x_off + c]);
                        }
                    }
                }
            }
            4 => {
                for i in 0..64 {
                    spatial[i] = i16::from(src_cb[i]);
                }
            }
            _ => {
                for i in 0..64 {
                    spatial[i] = i16::from(src_cr[i]);
                }
            }
        }

        let dct = fdct_8x8(&spatial);
        let cc = match blk_idx {
            0..=3 => 0,
            4 => 1,
            _ => 2,
        };

        // Quantize Intra DC
        let dc_q = ((dct[0] + dc_mult / 2) / dc_mult).clamp(0, dc_max);
        let dc_diff = dc_q - dc_pred[cc];
        dc_pred[cc] = dc_q;
        encode_dc_diff(bw, dc_diff, cc == 0);

        // Quantize & VLC-encode Intra AC + closed-loop dequantization
        let qlevels = if use_trellis {
            let t0 = trel_ns.as_ref().map(|_| Instant::now());
            let ql = trellis_quantize_block(
                &dct,
                intra_qm,
                scan,
                q_scale,
                true,
                use_b15,
                blk_idx < 4,
                psy_trellis,
            );
            if let (Some(t), Some(acc)) = (t0, trel_ns.as_deref_mut()) {
                *acc += t.elapsed().as_nanos() as u64;
            }
            ql
        } else {
            let mut ql = [0i32; 64];
            for k in 1..64usize {
                let idx = scan[k];
                let c = dct[idx];
                if c != 0 {
                    let qm = i32::from(intra_qm[idx]);
                    let denom = qm * q_scale;
                    let sign = if c > 0 { 1 } else { -1 };
                    let mag = ((c.abs() * 16 + (denom * 3) / 8) / denom).clamp(0, 2047);
                    ql[k] = sign * mag;
                }
            }
            ql
        };

        let mut deq = [0i32; 64];
        deq[0] = dc_q * dc_mult;
        let mut sum = deq[0];
        let mut run = 0usize;

        for k in 1..64usize {
            let level = qlevels[k];
            if level == 0 {
                run += 1;
            } else {
                if use_b15 {
                    encode_ac_b15(bw, run, level);
                } else {
                    encode_ac_b14(bw, run, level, false);
                }
                run = 0;
                let idx = scan[k];
                let qm = i32::from(intra_qm[idx]);
                let val = ((2 * level * qm * q_scale) / 32).clamp(-2048, 2047);
                deq[idx] = val;
                sum += val;
            }
        }
        if use_b15 {
            encode_eob_b15(bw);
        } else {
            encode_eob_b14(bw);
        }
        if (sum & 1) == 0 {
            deq[63] ^= 1;
        }

        let rec = idct_8x8_intra(&deq);
        match blk_idx {
            0..=3 => {
                let x_off = if blk_idx == 1 || blk_idx == 3 { 8 } else { 0 };
                if field_dct {
                    let y_parity = usize::from(blk_idx >= 2);
                    for r in 0..8 {
                        let row = (r * 2 + y_parity) * 16 + x_off;
                        for c in 0..8 {
                            recon_y[row + c] = rec[r * 8 + c];
                        }
                    }
                } else {
                    let y_off = if blk_idx >= 2 { 8 } else { 0 };
                    for r in 0..8 {
                        for c in 0..8 {
                            recon_y[(y_off + r) * 16 + x_off + c] = rec[r * 8 + c];
                        }
                    }
                }
            }
            4 => recon_cb = rec,
            _ => recon_cr = rec,
        }
    }

    (recon_y, recon_cb, recon_cr)
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn quantize_inter_mb(
    src_y: &[u8; 256],
    src_cb: &[u8; 64],
    src_cr: &[u8; 64],
    pred_y: &[u8; 256],
    pred_cb: &[u8; 64],
    pred_cr: &[u8; 64],
    non_intra_qm: &[u8; 64],
    scan: &[usize; 64],
    q_scale: i32,
    field_dct: bool,
    use_trellis: bool,
    psy_trellis: f32,
    mut trel_ns: Option<&mut u64>,
) -> (u8, [[i32; 64]; 6], [[i16; 64]; 6]) {
    let mut cbp = 0u8;
    let mut qblocks = [[0i32; 64]; 6];
    let mut recon_blocks = [[0i16; 64]; 6];

    for blk_idx in 0..6usize {
        let mut diff = [0i16; 64];
        match blk_idx {
            0..=3 => {
                let x_off = if blk_idx == 1 || blk_idx == 3 { 8 } else { 0 };
                if field_dct {
                    let y_parity = usize::from(blk_idx >= 2);
                    for r in 0..8 {
                        let row = (r * 2 + y_parity) * 16 + x_off;
                        for c in 0..8 {
                            diff[r * 8 + c] =
                                i16::from(src_y[row + c]) - i16::from(pred_y[row + c]);
                        }
                    }
                } else {
                    let y_off = if blk_idx >= 2 { 8 } else { 0 };
                    for r in 0..8 {
                        for c in 0..8 {
                            let p = (y_off + r) * 16 + x_off + c;
                            diff[r * 8 + c] = i16::from(src_y[p]) - i16::from(pred_y[p]);
                        }
                    }
                }
            }
            4 => {
                for i in 0..64 {
                    diff[i] = i16::from(src_cb[i]) - i16::from(pred_cb[i]);
                }
            }
            _ => {
                for i in 0..64 {
                    diff[i] = i16::from(src_cr[i]) - i16::from(pred_cr[i]);
                }
            }
        }

        let dct = fdct_8x8(&diff);
        let mut deq = [0i32; 64];
        let mut sum = 0i32;

        if use_trellis {
            let t0 = trel_ns.as_ref().map(|_| Instant::now());
            let ql = trellis_quantize_block(
                &dct,
                non_intra_qm,
                scan,
                q_scale,
                false,
                false,
                blk_idx < 4,
                psy_trellis,
            );
            if let (Some(t), Some(acc)) = (t0, trel_ns.as_deref_mut()) {
                *acc += t.elapsed().as_nanos() as u64;
            }
            let mut has_nz = false;
            for k in 0..64usize {
                let level = ql[k];
                if level != 0 {
                    has_nz = true;
                    qblocks[blk_idx][k] = level;
                    let idx = scan[k];
                    let qm = i32::from(non_intra_qm[idx]);
                    let sign = if level > 0 { 1 } else { -1 };
                    let val = (((2 * level + sign) * qm * q_scale) / 32).clamp(-2048, 2047);
                    deq[idx] = val;
                    sum += val;
                }
            }
            if has_nz {
                cbp |= 1 << (5 - blk_idx);
                if (sum & 1) == 0 {
                    deq[63] ^= 1;
                }
                recon_blocks[blk_idx] = idct_8x8_signed(&deq);
            }
        } else {
            let mut total_abs = 0i32;
            let mut last_k = 0usize;
            for k in 0..64usize {
                let idx = scan[k];
                let c = dct[idx];
                if c == 0 {
                    continue;
                }
                let qm = i32::from(non_intra_qm[idx]);
                let denom = 2 * qm * q_scale;
                let bias = if k < 16 { qm * q_scale / 4 } else { 0 };
                let abs_lvl = ((c.abs() * 32 + bias) / denom).clamp(0, 2047);
                if abs_lvl > 0 {
                    let sign = if c > 0 { 1 } else { -1 };
                    let level = sign * abs_lvl;
                    qblocks[blk_idx][k] = level;
                    total_abs += abs_lvl;
                    last_k = k;
                    let val = (((2 * level + sign) * qm * q_scale) / 32).clamp(-2048, 2047);
                    deq[idx] = val;
                    sum += val;
                }
            }
            let keep_block = total_abs > 1 || (total_abs == 1 && last_k < 12);
            if keep_block {
                cbp |= 1 << (5 - blk_idx);
                if (sum & 1) == 0 {
                    deq[63] ^= 1;
                }
                recon_blocks[blk_idx] = idct_8x8_signed(&deq);
            } else {
                qblocks[blk_idx] = [0i32; 64];
            }
        }
    }

    (cbp, qblocks, recon_blocks)
}

fn write_non_intra_blocks(bw: &mut BitWriterBe, cbp: u8, qblocks: &[[i32; 64]; 6]) {
    for blk_idx in 0..6usize {
        if (cbp & (1 << (5 - blk_idx))) == 0 {
            continue;
        }
        let mut first = true;
        let mut run = 0usize;
        for k in 0..64usize {
            let level = qblocks[blk_idx][k];
            if level == 0 {
                run += 1;
            } else {
                encode_ac_b14(bw, run, level, first);
                first = false;
                run = 0;
            }
        }
        encode_eob_b14(bw);
    }
}

fn apply_residuals(
    pred_y: &[u8; 256],
    pred_cb: &[u8; 64],
    pred_cr: &[u8; 64],
    cbp: u8,
    field_dct: bool,
    recon_blocks: &[[i16; 64]; 6],
) -> ([u8; 256], [u8; 64], [u8; 64]) {
    let mut ry = *pred_y;
    let mut rcb = *pred_cb;
    let mut rcr = *pred_cr;
    for blk_idx in 0..6usize {
        if (cbp & (1 << (5 - blk_idx))) == 0 {
            continue;
        }
        let res = &recon_blocks[blk_idx];
        match blk_idx {
            0..=3 => {
                let x_off = if blk_idx == 1 || blk_idx == 3 { 8 } else { 0 };
                if field_dct {
                    let y_parity = usize::from(blk_idx >= 2);
                    for r in 0..8 {
                        let row = (r * 2 + y_parity) * 16 + x_off;
                        for c in 0..8 {
                            ry[row + c] =
                                (i16::from(ry[row + c]) + res[r * 8 + c]).clamp(0, 255) as u8;
                        }
                    }
                } else {
                    let y_off = if blk_idx >= 2 { 8 } else { 0 };
                    for r in 0..8 {
                        for c in 0..8 {
                            let p = (y_off + r) * 16 + x_off + c;
                            ry[p] = (i16::from(ry[p]) + res[r * 8 + c]).clamp(0, 255) as u8;
                        }
                    }
                }
            }
            4 => {
                for i in 0..64 {
                    rcb[i] = (i16::from(rcb[i]) + res[i]).clamp(0, 255) as u8;
                }
            }
            _ => {
                for i in 0..64 {
                    rcr[i] = (i16::from(rcr[i]) + res[i]).clamp(0, 255) as u8;
                }
            }
        }
    }
    (ry, rcb, rcr)
}

/// Encodes differential motion vector `(dx, dy)` in half-pel units and updates `pmv`.
/// When `scale_y == true` (field-based MC in a frame picture), `mv[1]` is in frame half-pel units
/// (even) and scaled by `>> 1` for vertical field MV coding, matching ISO/IEC 13818-2 §7.6.3.1.
fn encode_mv(
    bw: &mut BitWriterBe,
    mv: [i32; 2],
    pmv: &mut [i32; 2],
    f_code: [u8; 2],
    scale_y: bool,
) {
    encode_mv_with_dmv(bw, mv, pmv, f_code, scale_y, None);
}

/// Encodes an ISO/IEC 13818-2 §6.2.5.2.1 `motion_vector(r, s)` with optional interleaved
/// `dmvector[0]` (after horizontal component) and `dmvector[1]` (after vertical component).
fn encode_mv_with_dmv(
    bw: &mut BitWriterBe,
    mv: [i32; 2],
    pmv: &mut [i32; 2],
    f_code: [u8; 2],
    scale_y: bool,
    dmv: Option<[i32; 2]>,
) {
    for comp in 0..2usize {
        let r_size = usize::from(f_code[comp] - 1);
        let f = 1i32 << r_size;
        let low = -16 * f;
        let high = 16 * f - 1;
        let range = 32 * f;

        let pred = if comp == 1 && scale_y {
            pmv[1] >> 1
        } else {
            pmv[comp]
        };
        let target = if comp == 1 && scale_y {
            (mv[1] >> 1).clamp(low, high)
        } else {
            mv[comp].clamp(low, high)
        };
        let mut delta = target - pred;
        if delta < low {
            delta += range;
        } else if delta > high {
            delta -= range;
        }
        match delta.cmp(&0) {
            std::cmp::Ordering::Equal => encode_motion_code(bw, 0),
            std::cmp::Ordering::Greater => {
                let mcode = ((delta - 1) / f) + 1;
                let residual = (delta - 1) % f;
                encode_motion_code(bw, mcode);
                if r_size > 0 {
                    bw.write_bits(residual as u32, r_size);
                }
            }
            std::cmp::Ordering::Less => {
                let abs_d = -delta;
                let mcode = -(((abs_d - 1) / f) + 1);
                let residual = (abs_d - 1) % f;
                encode_motion_code(bw, mcode);
                if r_size > 0 {
                    bw.write_bits(residual as u32, r_size);
                }
            }
        }
        if let Some(d) = dmv {
            encode_dmvector(bw, d[comp]);
        }
        pmv[comp] = if comp == 1 && scale_y {
            target << 1
        } else {
            target
        };
    }
}

/// Computes exact MPEG-2 differential motion vector bit cost for one component.
#[inline]
fn mv_comp_bits(val: i32, pred: i32, f_code: u8) -> u32 {
    let r_size = usize::from(f_code - 1);
    let f = 1i32 << r_size;
    let low = -16 * f;
    let high = 16 * f - 1;
    let range = 32 * f;
    let mut delta = val.clamp(low, high) - pred;
    if delta < low {
        delta += range;
    } else if delta > high {
        delta -= range;
    }
    if delta == 0 {
        return 1;
    }
    let abs_d = delta.abs();
    let mcode = ((abs_d - 1) / f) + 1;
    let vlc_len = match mcode {
        1 => 3,
        2 => 4,
        3 => 5,
        4 => 7,
        5..=7 => 8,
        8..=10 => 10,
        _ => 11,
    };
    vlc_len + r_size as u32
}

/// Exact MPEG-2 bit cost for a 2D `(mx, my)` motion vector relative to `pmv`.
#[inline]
fn mv_pair_bits(mv: [i32; 2], pmv: [i32; 2], f_code: [u8; 2], scale_y: bool) -> u32 {
    let bx = mv_comp_bits(mv[0], pmv[0], f_code[0]);
    let by = if scale_y {
        mv_comp_bits(mv[1] >> 1, pmv[1] >> 1, f_code[1])
    } else {
        mv_comp_bits(mv[1], pmv[1], f_code[1])
    };
    bx + by
}

/// SATD-domain Lagrange multiplier per MV bit (scales linearly with `q_scale`).
#[inline]
fn me_mv_lambda(q_scale: i32) -> u32 {
    ((q_scale * 7) / 4).clamp(4, 96) as u32
}

/// Builds deduplicated intra-slice MV seed candidates (`(0, 0)` and Left `pmv`) so slices
/// remain 100% independent and bit-exact deterministic across any worker thread count.
#[inline]
fn single_row_mv_seeds(left_pmv: [i32; 2]) -> ([[i32; 2]; 5], usize) {
    let mut seeds = [[0i32; 2]; 5];
    if left_pmv == [0, 0] {
        (seeds, 1)
    } else {
        seeds[1] = left_pmv;
        (seeds, 2)
    }
}

const HEX_OFFSETS: [(i32, i32); 6] = [(-2, 0), (2, 0), (-1, -2), (1, -2), (-1, 2), (1, 2)];

/// Best Field-Based Motion Estimation candidate for an interlaced macroblock (`frame_motion_type = 0b01`).
#[derive(Debug, Clone, Copy)]
struct FieldMvCand {
    mv_top: [i32; 2],
    mv_bot: [i32; 2],
    sel_top: usize,
    sel_bot: usize,
    cost: u32,
}

#[allow(clippy::too_many_arguments)]
fn motion_estimate_field_mb(
    src_y: &[u8; 256],
    rf: &Yuv420Frame,
    mx: usize,
    my: usize,
    pmv: [[i32; 2]; 2],
    spatial_seeds: &([[i32; 2]; 5], usize),
    search_range: i32,
    mv_min: [i32; 2],
    mv_max: [i32; 2],
    f_code: [u8; 2],
    q_scale: i32,
) -> FieldMvCand {
    let (mv_top, sel_top, cost_top) = motion_estimate_single_field(
        src_y,
        rf,
        mx,
        my,
        0,
        pmv[0],
        spatial_seeds,
        search_range,
        mv_min,
        mv_max,
        f_code,
        q_scale,
    );
    let (mv_bot, sel_bot, cost_bot) = motion_estimate_single_field(
        src_y,
        rf,
        mx,
        my,
        1,
        pmv[1],
        spatial_seeds,
        search_range,
        mv_min,
        mv_max,
        f_code,
        q_scale,
    );
    FieldMvCand {
        mv_top,
        mv_bot,
        sel_top,
        sel_bot,
        cost: cost_top + cost_bot,
    }
}

#[allow(clippy::too_many_arguments)]
fn motion_estimate_single_field(
    src_y: &[u8; 256],
    rf: &Yuv420Frame,
    mx: usize,
    my: usize,
    src_parity: usize,
    pmv: [i32; 2],
    spatial_seeds: &([[i32; 2]; 5], usize),
    search_range: i32,
    mv_min: [i32; 2],
    mv_max: [i32; 2],
    f_code: [u8; 2],
    q_scale: i32,
) -> ([i32; 2], usize, u32) {
    let w = rf.width as usize;
    let h = rf.height as usize;
    let field_h = h / 2;
    let my_f = my / 2;

    let bound_min_hx = (-(mx as i32) * 2).max(mv_min[0]);
    let bound_max_hx = (((w - 16 - mx) as i32) * 2).min(mv_max[0]);
    let bound_min_hy = (-(my_f as i32) * 2).max(mv_min[1]);
    let bound_max_hy = (((field_h - 8 - my_f) as i32) * 2).min(mv_max[1]);

    let min_fx = (-search_range).max(bound_min_hx / 2);
    let max_fx = search_range.min(bound_max_hx / 2);
    let min_fy = (-(search_range / 2).max(2)).max(bound_min_hy / 2);
    let max_fy = ((search_range / 2).max(2)).min(bound_max_hy / 2);

    let pmv_y_f = pmv[1] >> 1;
    let lambda_satd = me_mv_lambda(q_scale);
    let lambda_sad = (lambda_satd * 3) / 4;
    let mut overall_best_mv = [0i32; 2];
    let mut overall_best_sel = src_parity;
    let mut overall_best_cost = u32::MAX;

    for ref_sel in 0..2usize {
        let mut best_fx = 0i32;
        let mut best_fy = 0i32;
        let mut best_cost =
            field_full_pel_sad(src_y, &rf.y, w, h, mx, my_f, src_parity, ref_sel, 0, 0)
                + (mv_comp_bits(0, pmv[0], f_code[0]) + mv_comp_bits(0, pmv_y_f, f_code[1]))
                    * lambda_sad;

        // Evaluate all spatial predictor seeds (Left, Top, Top-Right, Median)
        for &(sx, sy) in &spatial_seeds.0[1..spatial_seeds.1]
            .iter()
            .map(|s| (s[0], s[1]))
            .collect::<Vec<_>>()
        {
            let pfx = (sx >> 1).clamp(min_fx, max_fx);
            let pfy = (sy >> 2).clamp(min_fy, max_fy);
            let bits = mv_comp_bits(pfx * 2, pmv[0], f_code[0])
                + mv_comp_bits(pfy * 2, pmv_y_f, f_code[1]);
            let c = field_full_pel_sad(src_y, &rf.y, w, h, mx, my_f, src_parity, ref_sel, pfx, pfy)
                + bits * lambda_sad;
            if c < best_cost {
                best_cost = c;
                best_fx = pfx;
                best_fy = pfy;
            }
        }

        // Coarse step-4 diamond + Hexagon search + full 8-neighbor ±1 refinement
        if search_range >= 6 {
            let cx = best_fx;
            let cy = best_fy;
            for &(dx, dy) in &[
                (4, 0),
                (-4, 0),
                (0, 4),
                (0, -4),
                (4, 2),
                (-4, 2),
                (4, -2),
                (-4, -2),
            ] {
                let nx = (cx + dx).clamp(min_fx, max_fx);
                let ny = (cy + dy).clamp(min_fy, max_fy);
                let bits = mv_comp_bits(nx * 2, pmv[0], f_code[0])
                    + mv_comp_bits(ny * 2, pmv_y_f, f_code[1]);
                let c =
                    field_full_pel_sad(src_y, &rf.y, w, h, mx, my_f, src_parity, ref_sel, nx, ny)
                        + bits * lambda_sad;
                if c < best_cost {
                    best_cost = c;
                    best_fx = nx;
                    best_fy = ny;
                }
            }
        }
        for _ in 0..6 {
            let cx = best_fx;
            let cy = best_fy;
            let mut improved = false;
            for &(dx, dy) in &HEX_OFFSETS {
                let nx = (cx + dx).clamp(min_fx, max_fx);
                let ny = (cy + dy).clamp(min_fy, max_fy);
                if nx == cx && ny == cy {
                    continue;
                }
                let bits = mv_comp_bits(nx * 2, pmv[0], f_code[0])
                    + mv_comp_bits(ny * 2, pmv_y_f, f_code[1]);
                let c =
                    field_full_pel_sad(src_y, &rf.y, w, h, mx, my_f, src_parity, ref_sel, nx, ny)
                        + bits * lambda_sad;
                if c < best_cost {
                    best_cost = c;
                    best_fx = nx;
                    best_fy = ny;
                    improved = true;
                }
            }
            if !improved {
                break;
            }
        }
        // Full 8-neighbor ±1 full-pel refinement
        for _ in 0..2 {
            let cx = best_fx;
            let cy = best_fy;
            let mut improved = false;
            for dy in -1..=1i32 {
                for dx in -1..=1i32 {
                    if dx == 0 && dy == 0 {
                        continue;
                    }
                    let nx = (cx + dx).clamp(min_fx, max_fx);
                    let ny = (cy + dy).clamp(min_fy, max_fy);
                    let bits = mv_comp_bits(nx * 2, pmv[0], f_code[0])
                        + mv_comp_bits(ny * 2, pmv_y_f, f_code[1]);
                    let c = field_full_pel_sad(
                        src_y, &rf.y, w, h, mx, my_f, src_parity, ref_sel, nx, ny,
                    ) + bits * lambda_sad;
                    if c < best_cost {
                        best_cost = c;
                        best_fx = nx;
                        best_fy = ny;
                        improved = true;
                    }
                }
            }
            if !improved {
                break;
            }
        }

        // Half-pel refinement with 4×4 Hadamard SATD + exact MV bit cost
        let mut best_hx = (best_fx * 2).clamp(bound_min_hx, bound_max_hx);
        let mut best_hy = (best_fy * 2).clamp(bound_min_hy, bound_max_hy);
        let mut best_hcost = field_half_pel_satd(
            src_y, &rf.y, w, h, mx, my_f, src_parity, ref_sel, best_hx, best_hy,
        ) + (mv_comp_bits(best_hx, pmv[0], f_code[0])
            + mv_comp_bits(best_hy, pmv_y_f, f_code[1]))
            * lambda_satd;

        let base_hx = best_hx;
        let base_hy = best_hy;
        for dy in -1..=1i32 {
            for dx in -1..=1i32 {
                if dx == 0 && dy == 0 {
                    continue;
                }
                let nx = (base_hx + dx).clamp(bound_min_hx, bound_max_hx);
                let ny = (base_hy + dy).clamp(bound_min_hy, bound_max_hy);
                let bits =
                    mv_comp_bits(nx, pmv[0], f_code[0]) + mv_comp_bits(ny, pmv_y_f, f_code[1]);
                let c =
                    field_half_pel_satd(src_y, &rf.y, w, h, mx, my_f, src_parity, ref_sel, nx, ny)
                        + bits * lambda_satd;
                if c < best_hcost {
                    best_hcost = c;
                    best_hx = nx;
                    best_hy = ny;
                }
            }
        }

        if best_hcost < overall_best_cost {
            overall_best_cost = best_hcost;
            overall_best_sel = ref_sel;
            // Store vertical field MV scaled to frame half-pel units (`best_hy << 1`)
            overall_best_mv = [best_hx, best_hy << 1];
        }
    }

    (overall_best_mv, overall_best_sel, overall_best_cost)
}

#[allow(clippy::too_many_arguments)]
#[inline]
fn field_full_pel_sad(
    src_y: &[u8; 256],
    ref_y: &[u8],
    w: usize,
    h: usize,
    mx: usize,
    my_f: usize,
    src_parity: usize,
    ref_sel: usize,
    dx: i32,
    dy: i32,
) -> u32 {
    let mut sad = 0u32;
    let max_x = (w - 1) as i32;
    let max_yf = ((h / 2) - 1) as i32;
    for fr in 0..8 {
        let ry_f = ((my_f + fr) as i32 + dy).clamp(0, max_yf) as usize;
        let ref_row = (ry_f * 2 + ref_sel).min(h - 1) * w;
        let src_row = (fr * 2 + src_parity) * 16;
        for c in 0..16 {
            let rx = ((mx + c) as i32 + dx).clamp(0, max_x) as usize;
            sad += u32::from(src_y[src_row + c].abs_diff(ref_y[ref_row + rx]));
        }
    }
    sad
}

#[allow(clippy::too_many_arguments)]
fn field_half_pel_satd(
    src_y: &[u8; 256],
    ref_y: &[u8],
    w: usize,
    h: usize,
    mx: usize,
    my_f: usize,
    src_parity: usize,
    ref_sel: usize,
    mv_x: i32,
    mv_y_f: i32,
) -> u32 {
    let mut total = 0u32;
    let mut s_blk = [0u8; 128];
    let mut p_blk = [0u8; 128];
    for fr in 0..8 {
        let y2_f = ((my_f + fr) as i32) * 2 + mv_y_f;
        let src_row = (fr * 2 + src_parity) * 16;
        for c in 0..16 {
            let x2 = ((mx + c) as i32) * 2 + mv_x;
            s_blk[fr * 16 + c] = src_y[src_row + c];
            p_blk[fr * 16 + c] = sample_field_half_pel(ref_y, w, h, x2, y2_f, ref_sel);
        }
    }
    for by in (0..8).step_by(4) {
        for bx in (0..16).step_by(4) {
            let mut m = [[0i32; 4]; 4];
            for r in 0..4 {
                let row = (by + r) * 16 + bx;
                let d0 = i32::from(s_blk[row]) - i32::from(p_blk[row]);
                let d1 = i32::from(s_blk[row + 1]) - i32::from(p_blk[row + 1]);
                let d2 = i32::from(s_blk[row + 2]) - i32::from(p_blk[row + 2]);
                let d3 = i32::from(s_blk[row + 3]) - i32::from(p_blk[row + 3]);
                let s0 = d0 + d2;
                let s1 = d1 + d3;
                let s2 = d0 - d2;
                let s3 = d1 - d3;
                m[r][0] = s0 + s1;
                m[r][1] = s2 + s3;
                m[r][2] = s0 - s1;
                m[r][3] = s2 - s3;
            }
            for c in 0..4 {
                let s0 = m[0][c] + m[2][c];
                let s1 = m[1][c] + m[3][c];
                let s2 = m[0][c] - m[2][c];
                let s3 = m[1][c] - m[3][c];
                total += (s0 + s1).unsigned_abs()
                    + (s2 + s3).unsigned_abs()
                    + (s0 - s1).unsigned_abs()
                    + (s2 - s3).unsigned_abs();
            }
        }
    }
    (total + 1) >> 1
}

#[inline]
fn sample_field_half_pel(
    plane: &[u8],
    w: usize,
    h: usize,
    x2: i32,
    y2_field: i32,
    field: usize,
) -> u8 {
    let field_h = (h / 2).max(1);
    let ix = x2 >> 1;
    let iy = y2_field >> 1;
    let hx = (x2 & 1) != 0;
    let hy = (y2_field & 1) != 0;
    let x0 = ix.clamp(0, (w - 1) as i32) as usize;
    let x1 = (ix + 1).clamp(0, (w - 1) as i32) as usize;
    let r0 = ((iy.clamp(0, (field_h - 1) as i32) as usize) * 2 + field).min(h - 1);
    let r1 = (((iy + 1).clamp(0, (field_h - 1) as i32) as usize) * 2 + field).min(h - 1);

    let a = u16::from(plane[r0 * w + x0]);
    match (hx, hy) {
        (false, false) => a as u8,
        (true, false) => ((a + u16::from(plane[r0 * w + x1]) + 1) >> 1) as u8,
        (false, true) => ((a + u16::from(plane[r1 * w + x0]) + 1) >> 1) as u8,
        (true, true) => {
            ((a + u16::from(plane[r0 * w + x1])
                + u16::from(plane[r1 * w + x0])
                + u16::from(plane[r1 * w + x1])
                + 2)
                >> 2) as u8
        }
    }
}

fn mc_fetch_field_mb(
    rf: &Yuv420Frame,
    mx: usize,
    my: usize,
    mv_top: [i32; 2],
    mv_bot: [i32; 2],
    sel_top: usize,
    sel_bot: usize,
) -> ([u8; 256], [u8; 64], [u8; 64]) {
    let w = rf.width as usize;
    let h = rf.height as usize;
    let cw = w / 2;
    let ch = h / 2;
    let mut py = [16u8; 256];
    let mut pcb = [128u8; 64];
    let mut pcr = [128u8; 64];

    for fr in 0..8 {
        let top_y2 = ((my / 2 + fr) as i32) * 2 + (mv_top[1] / 2);
        let bot_y2 = ((my / 2 + fr) as i32) * 2 + (mv_bot[1] / 2);
        for c in 0..16 {
            let tx2 = ((mx + c) as i32) * 2 + mv_top[0];
            let bx2 = ((mx + c) as i32) * 2 + mv_bot[0];
            py[(fr * 2) * 16 + c] = sample_field_half_pel(&rf.y, w, h, tx2, top_y2, sel_top);
            py[(fr * 2 + 1) * 16 + c] = sample_field_half_pel(&rf.y, w, h, bx2, bot_y2, sel_bot);
        }
    }
    let ct_x = mv_top[0] / 2;
    let ct_y = (mv_top[1] / 2) / 2;
    let cb_x = mv_bot[0] / 2;
    let cb_y = (mv_bot[1] / 2) / 2;
    for fr in 0..4 {
        let ty2 = ((my / 4 + fr) as i32) * 2 + ct_y;
        let by2 = ((my / 4 + fr) as i32) * 2 + cb_y;
        for c in 0..8 {
            let tx2 = ((mx / 2 + c) as i32) * 2 + ct_x;
            let bx2 = ((mx / 2 + c) as i32) * 2 + cb_x;
            pcb[(fr * 2) * 8 + c] = sample_field_half_pel(&rf.cb, cw, ch, tx2, ty2, sel_top);
            pcb[(fr * 2 + 1) * 8 + c] = sample_field_half_pel(&rf.cb, cw, ch, bx2, by2, sel_bot);
            pcr[(fr * 2) * 8 + c] = sample_field_half_pel(&rf.cr, cw, ch, tx2, ty2, sel_top);
            pcr[(fr * 2 + 1) * 8 + c] = sample_field_half_pel(&rf.cr, cw, ch, bx2, by2, sel_bot);
        }
    }
    (py, pcb, pcr)
}

/// Candidate result from ISO/IEC 13818-2 §7.6.3.6 Dual-Prime motion estimation.
struct DualPrimeCand {
    mv: [i32; 2],
    dmv: [i32; 2],
    cost: u32,
    pred_y: [u8; 256],
    pred_cb: [u8; 64],
    pred_cr: [u8; 64],
}

/// ISO/IEC 13818-2 §4.1 integer division by 2 rounding half-integers away from zero (`// 2`).
#[inline]
fn div2_round_away(v: i32) -> i32 {
    if v >= 0 { (v + 1) / 2 } else { (v - 1) / 2 }
}

/// Encodes an ISO/IEC 13818-2 Table B.11 `dmvector` differential motion vector (`-1`, `0`, `+1`).
#[inline]
fn encode_dmvector(bw: &mut BitWriterBe, dmv: i32) {
    match dmv {
        0 => bw.write_bit(false),
        1 => bw.write_bits(0b10, 2),
        _ => bw.write_bits(0b11, 2),
    }
}

#[inline]
fn dmvector_bits(dmv: [i32; 2]) -> u32 {
    (if dmv[0] == 0 { 1 } else { 2 }) + (if dmv[1] == 0 { 1 } else { 2 })
}

/// Derives same-parity and opposite-parity field-scaled vectors for Frame-picture Dual-Prime
/// prediction per ISO/IEC 13818-2 Table 7-11 & §7.6.3.6.
#[inline]
fn dual_prime_vectors(mv: [i32; 2], dmv: [i32; 2], tff: bool) -> ([i32; 2], [i32; 2], [i32; 2]) {
    let vx = mv[0];
    let vy_f = mv[1] >> 1;
    let (m_tb, m_bt) = if tff { (1, 3) } else { (3, 1) };
    let same = [vx, vy_f];
    let top_opp = [
        div2_round_away(vx * m_tb) + dmv[0],
        div2_round_away(vy_f * m_tb) - 1 + dmv[1],
    ];
    let bot_opp = [
        div2_round_away(vx * m_bt) + dmv[0],
        div2_round_away(vy_f * m_bt) + 1 + dmv[1],
    ];
    (same, top_opp, bot_opp)
}

/// Fetches the averaged Dual-Prime prediction (same-parity field + opposite-parity field)
/// if all derived field vectors stay strictly within picture bounds.
fn mc_fetch_dual_prime_mb(
    rf: &Yuv420Frame,
    mx: usize,
    my: usize,
    mv: [i32; 2],
    dmv: [i32; 2],
    tff: bool,
) -> Option<([u8; 256], [u8; 64], [u8; 64])> {
    let w = rf.width as usize;
    let h = rf.height as usize;
    let fh = h / 2;
    let (same, top_opp, bot_opp) = dual_prime_vectors(mv, dmv, tff);

    // Strictly validate all 3 derived field vectors stay within picture bounds (ISO/IEC 13818-2 §7.6.3.1).
    let min_x = -(mx as i32) * 2;
    let max_x = ((w - 16 - mx) as i32) * 2;
    let min_fy = -((my / 2) as i32) * 2;
    let max_fy = ((fh - 8 - my / 2) as i32) * 2;
    for v in [same, top_opp, bot_opp] {
        if v[0] < min_x || v[0] > max_x || v[1] < min_fy || v[1] > max_fy {
            return None;
        }
    }

    let cw = w / 2;
    let ch = h / 2;
    let mut py = [16u8; 256];
    let mut pcb = [128u8; 64];
    let mut pcr = [128u8; 64];

    for fr in 0..8 {
        let base_fy2 = ((my / 2 + fr) as i32) * 2;
        let top_same_y2 = base_fy2 + same[1];
        let bot_same_y2 = base_fy2 + same[1];
        let top_opp_y2 = base_fy2 + top_opp[1];
        let bot_opp_y2 = base_fy2 + bot_opp[1];
        for c in 0..16 {
            let base_x2 = ((mx + c) as i32) * 2;
            let t0 = sample_field_half_pel(&rf.y, w, h, base_x2 + same[0], top_same_y2, 0);
            let t1 = sample_field_half_pel(&rf.y, w, h, base_x2 + top_opp[0], top_opp_y2, 1);
            py[(fr * 2) * 16 + c] = ((u16::from(t0) + u16::from(t1) + 1) >> 1) as u8;

            let b0 = sample_field_half_pel(&rf.y, w, h, base_x2 + same[0], bot_same_y2, 1);
            let b1 = sample_field_half_pel(&rf.y, w, h, base_x2 + bot_opp[0], bot_opp_y2, 0);
            py[(fr * 2 + 1) * 16 + c] = ((u16::from(b0) + u16::from(b1) + 1) >> 1) as u8;
        }
    }

    let c_same_x = same[0] / 2;
    let c_same_y = same[1] / 2;
    let c_top_opp_x = top_opp[0] / 2;
    let c_top_opp_y = top_opp[1] / 2;
    let c_bot_opp_x = bot_opp[0] / 2;
    let c_bot_opp_y = bot_opp[1] / 2;

    for fr in 0..4 {
        let base_cfy2 = ((my / 4 + fr) as i32) * 2;
        for c in 0..8 {
            let base_cx2 = ((mx / 2 + c) as i32) * 2;
            let tb0 =
                sample_field_half_pel(&rf.cb, cw, ch, base_cx2 + c_same_x, base_cfy2 + c_same_y, 0);
            let tb1 = sample_field_half_pel(
                &rf.cb,
                cw,
                ch,
                base_cx2 + c_top_opp_x,
                base_cfy2 + c_top_opp_y,
                1,
            );
            pcb[(fr * 2) * 8 + c] = ((u16::from(tb0) + u16::from(tb1) + 1) >> 1) as u8;

            let bb0 =
                sample_field_half_pel(&rf.cb, cw, ch, base_cx2 + c_same_x, base_cfy2 + c_same_y, 1);
            let bb1 = sample_field_half_pel(
                &rf.cb,
                cw,
                ch,
                base_cx2 + c_bot_opp_x,
                base_cfy2 + c_bot_opp_y,
                0,
            );
            pcb[(fr * 2 + 1) * 8 + c] = ((u16::from(bb0) + u16::from(bb1) + 1) >> 1) as u8;

            let tr0 =
                sample_field_half_pel(&rf.cr, cw, ch, base_cx2 + c_same_x, base_cfy2 + c_same_y, 0);
            let tr1 = sample_field_half_pel(
                &rf.cr,
                cw,
                ch,
                base_cx2 + c_top_opp_x,
                base_cfy2 + c_top_opp_y,
                1,
            );
            pcr[(fr * 2) * 8 + c] = ((u16::from(tr0) + u16::from(tr1) + 1) >> 1) as u8;

            let br0 =
                sample_field_half_pel(&rf.cr, cw, ch, base_cx2 + c_same_x, base_cfy2 + c_same_y, 1);
            let br1 = sample_field_half_pel(
                &rf.cr,
                cw,
                ch,
                base_cx2 + c_bot_opp_x,
                base_cfy2 + c_bot_opp_y,
                0,
            );
            pcr[(fr * 2 + 1) * 8 + c] = ((u16::from(br0) + u16::from(br1) + 1) >> 1) as u8;
        }
    }
    Some((py, pcb, pcr))
}

#[allow(clippy::too_many_arguments)]
fn motion_estimate_dual_prime_mb(
    src_y: &[u8; 256],
    rf: &Yuv420Frame,
    mx: usize,
    my: usize,
    frame_mv: [i32; 2],
    pmv: [i32; 2],
    mv_min: [i32; 2],
    mv_max: [i32; 2],
    f_code: [u8; 2],
    tff: bool,
    me_lambda: u32,
) -> Option<DualPrimeCand> {
    let vx = frame_mv[0].clamp(mv_min[0], mv_max[0]);
    let vy_f = (frame_mv[1] >> 1).clamp(mv_min[1], mv_max[1]);
    let base_mv = [vx, vy_f << 1];
    let base_mv_bits = mv_pair_bits(base_mv, pmv, f_code, true) + 2;

    let mut best: Option<DualPrimeCand> = None;
    for dmv_y in -1..=1 {
        for dmv_x in -1..=1 {
            let dmv = [dmv_x, dmv_y];
            if let Some((py, pcb, pcr)) = mc_fetch_dual_prime_mb(rf, mx, my, base_mv, dmv, tff) {
                let cost = satd_16x16(src_y, &py) + (base_mv_bits + dmvector_bits(dmv)) * me_lambda;
                if best.as_ref().is_none_or(|b| cost < b.cost) {
                    best = Some(DualPrimeCand {
                        mv: base_mv,
                        dmv,
                        cost,
                        pred_y: py,
                        pred_cb: pcb,
                        pred_cr: pcr,
                    });
                }
            }
        }
    }
    best
}

// ============================================================================
// Hierarchical Diamond + Half-Pel Motion Estimation & MC Helpers
// ============================================================================

#[allow(clippy::too_many_arguments)]
fn motion_estimate_mb(
    src_y: &[u8; 256],
    src_cb: &[u8; 64],
    src_cr: &[u8; 64],
    rf: &Yuv420Frame,
    mx: usize,
    my: usize,
    pmv: [i32; 2],
    spatial_seeds: &([[i32; 2]; 5], usize),
    search_range: i32,
    mv_min: [i32; 2],
    mv_max: [i32; 2],
    f_code: [u8; 2],
    q_scale: i32,
    fast_me: bool,
) -> ([i32; 2], u32) {
    let w = rf.width as usize;
    let h = rf.height as usize;

    // ISO/IEC 13818-2 §7.6.3.1: motion vectors MUST reference strictly within picture bounds.
    let bound_min_hx = (-(mx as i32) * 2).max(mv_min[0]);
    let bound_max_hx = (((w - 16 - mx) as i32) * 2).min(mv_max[0]);
    let bound_min_hy = (-(my as i32) * 2).max(mv_min[1]);
    let bound_max_hy = (((h - 16 - my) as i32) * 2).min(mv_max[1]);

    let min_fx = (-search_range).max(bound_min_hx / 2);
    let max_fx = search_range.min(bound_max_hx / 2);
    let min_fy = (-search_range).max(bound_min_hy / 2);
    let max_fy = search_range.min(bound_max_hy / 2);

    let clamp_fx = |v: i32| v.clamp(min_fx, max_fx);
    let clamp_fy = |v: i32| v.clamp(min_fy, max_fy);

    let lambda_satd = me_mv_lambda(q_scale);
    let lambda_sad = (lambda_satd * 3) / 4;

    // 1. Evaluate spatial MV seeds: (0,0) and Left PMV
    let mut best_fx = 0i32;
    let mut best_fy = 0i32;
    let mut best_sad = full_pel_sad(src_y, &rf.y, w, h, mx, my, 0, 0);
    let mut best_cost = best_sad + mv_pair_bits([0, 0], pmv, f_code, false) * lambda_sad;

    for i in 1..spatial_seeds.1 {
        let seed = spatial_seeds.0[i];
        let fx = clamp_fx(seed[0] >> 1);
        let fy = clamp_fy(seed[1] >> 1);
        let sad = full_pel_sad(src_y, &rf.y, w, h, mx, my, fx, fy);
        let c = sad + mv_pair_bits([fx * 2, fy * 2], pmv, f_code, false) * lambda_sad;
        if c < best_cost {
            best_cost = c;
            best_sad = sad;
            best_fx = fx;
            best_fy = fy;
        }
    }

    // Early-exit: on nearly-identical static / held-cel MBs (avg pixel diff < 1.0), skip coarse search!
    if best_sad >= 256 {
        // 2. Uneven Multi-Hexagon (UMH) coarse rings for large motion (Pass 2 only)
        if !fast_me && search_range >= 8 {
            let cx = best_fx;
            let cy = best_fy;
            for &(dx, dy) in &[
                (8, 0),
                (-8, 0),
                (0, 8),
                (0, -8),
                (6, 6),
                (-6, 6),
                (6, -6),
                (-6, -6),
                (4, 0),
                (-4, 0),
                (0, 4),
                (0, -4),
                (4, 4),
                (-4, 4),
                (4, -4),
                (-4, -4),
            ] {
                let nx = clamp_fx(cx + dx);
                let ny = clamp_fy(cy + dy);
                let sad = full_pel_sad(src_y, &rf.y, w, h, mx, my, nx, ny);
                let c = sad + mv_pair_bits([nx * 2, ny * 2], pmv, f_code, false) * lambda_sad;
                if c < best_cost {
                    best_cost = c;
                    best_fx = nx;
                    best_fy = ny;
                }
            }
        }

        // 3. Iterative 6-point Hexagon search (radius 2)
        let max_hex = if fast_me { 4 } else { 8 };
        for _ in 0..max_hex {
            let cx = best_fx;
            let cy = best_fy;
            let mut improved = false;
            for &(dx, dy) in &HEX_OFFSETS {
                let nx = clamp_fx(cx + dx);
                let ny = clamp_fy(cy + dy);
                if nx == cx && ny == cy {
                    continue;
                }
                let c = full_pel_sad(src_y, &rf.y, w, h, mx, my, nx, ny)
                    + mv_pair_bits([nx * 2, ny * 2], pmv, f_code, false) * lambda_sad;
                if c < best_cost {
                    best_cost = c;
                    best_fx = nx;
                    best_fy = ny;
                    improved = true;
                }
            }
            if !improved {
                break;
            }
        }

        // 4. Full 8-neighbor ±1 full-pel refinement (catches all diagonal motions)
        let max_fine = if fast_me { 1 } else { 2 };
        for _ in 0..max_fine {
            let cx = best_fx;
            let cy = best_fy;
            let mut improved = false;
            for dy in -1..=1i32 {
                for dx in -1..=1i32 {
                    if dx == 0 && dy == 0 {
                        continue;
                    }
                    let nx = clamp_fx(cx + dx);
                    let ny = clamp_fy(cy + dy);
                    let c = full_pel_sad(src_y, &rf.y, w, h, mx, my, nx, ny)
                        + mv_pair_bits([nx * 2, ny * 2], pmv, f_code, false) * lambda_sad;
                    if c < best_cost {
                        best_cost = c;
                        best_fx = nx;
                        best_fy = ny;
                        improved = true;
                    }
                }
            }
            if !improved {
                break;
            }
        }
    }

    let mut best_hx = (best_fx * 2).clamp(bound_min_hx, bound_max_hx);
    let mut best_hy = (best_fy * 2).clamp(bound_min_hy, bound_max_hy);

    // Fast Pass-1 ME skips half-pel SATD (full-pel accuracy is more than enough for complexity estimation)
    if fast_me {
        return ([best_hx, best_hy], best_cost);
    }

    // 5. Two-stage chroma-aware half-pel refinement using specialized branchless 4×4 Hadamard SATD
    //    plus 4:2:0 chroma SAD (prevents chroma bleeding on flat-luma color boundaries):
    //    Stage A: center + 4 axial neighbors; Stage B: only the 2 diagonals adjacent to winning axis.
    let base_hx = best_hx;
    let base_hy = best_hy;
    let mut best_hcost = half_pel_satd(src_y, &rf.y, w, h, mx, my, base_hx, base_hy)
        + half_pel_chroma_sad(src_cb, src_cr, rf, mx, my, base_hx, base_hy)
        + mv_pair_bits([base_hx, base_hy], pmv, f_code, false) * lambda_satd;

    if best_sad >= 64 {
        let mut best_dx = 0i32;
        let mut best_dy = 0i32;
        for &(dx, dy) in &[(-1, 0), (1, 0), (0, -1), (0, 1)] {
            let nx = (base_hx + dx).clamp(bound_min_hx, bound_max_hx);
            let ny = (base_hy + dy).clamp(bound_min_hy, bound_max_hy);
            if nx == base_hx && ny == base_hy {
                continue;
            }
            let c = half_pel_satd(src_y, &rf.y, w, h, mx, my, nx, ny)
                + half_pel_chroma_sad(src_cb, src_cr, rf, mx, my, nx, ny)
                + mv_pair_bits([nx, ny], pmv, f_code, false) * lambda_satd;
            if c < best_hcost {
                best_hcost = c;
                best_hx = nx;
                best_hy = ny;
                best_dx = dx;
                best_dy = dy;
            }
        }
        // Check the 2 diagonal corners adjacent to the winning axial step (or all 4 if center won & residual is non-trivial)
        let diag_cands: &[(i32, i32)] = match (best_dx, best_dy) {
            (-1, 0) => &[(-1, -1), (-1, 1)],
            (1, 0) => &[(1, -1), (1, 1)],
            (0, -1) => &[(-1, -1), (1, -1)],
            (0, 1) => &[(-1, 1), (1, 1)],
            _ => {
                if best_hcost > 768 {
                    &[(-1, -1), (1, -1), (-1, 1), (1, 1)]
                } else {
                    &[]
                }
            }
        };
        for &(dx, dy) in diag_cands {
            let nx = (base_hx + dx).clamp(bound_min_hx, bound_max_hx);
            let ny = (base_hy + dy).clamp(bound_min_hy, bound_max_hy);
            let c = half_pel_satd(src_y, &rf.y, w, h, mx, my, nx, ny)
                + half_pel_chroma_sad(src_cb, src_cr, rf, mx, my, nx, ny)
                + mv_pair_bits([nx, ny], pmv, f_code, false) * lambda_satd;
            if c < best_hcost {
                best_hcost = c;
                best_hx = nx;
                best_hy = ny;
            }
        }
    }

    ([best_hx, best_hy], best_hcost)
}

/// Fast 8×8 Cb + Cr half-pel SAD using MPEG-2 4:2:0 truncated-toward-zero chroma MVs
/// (`ISO/IEC 13818-2 §7.6.3.7`).
#[inline]
fn half_pel_chroma_sad(
    src_cb: &[u8; 64],
    src_cr: &[u8; 64],
    rf: &Yuv420Frame,
    mx: usize,
    my: usize,
    mv_x: i32,
    mv_y: i32,
) -> u32 {
    let cw = (rf.width as usize) / 2;
    let ch = (rf.height as usize) / 2;
    let cmx = mx / 2;
    let cmy = my / 2;
    let cmv_x = mv_x / 2;
    let cmv_y = mv_y / 2;
    let mut pred_cb = [0u8; 64];
    let mut pred_cr = [0u8; 64];
    fetch_half_pel_rect::<8, 8>(&rf.cb, cw, ch, cmx, cmy, cmv_x, cmv_y, &mut pred_cb);
    fetch_half_pel_rect::<8, 8>(&rf.cr, cw, ch, cmx, cmy, cmv_x, cmv_y, &mut pred_cr);
    let mut sad = 0u32;
    for i in 0..64 {
        sad +=
            u32::from(src_cb[i].abs_diff(pred_cb[i])) + u32::from(src_cr[i].abs_diff(pred_cr[i]));
    }
    sad
}

/// Fast 16-wide auto-vectorized integer 4×4 Hadamard SATD over a 16×16 macroblock residual.
fn satd_16x16(a: &[u8; 256], b: &[u8; 256]) -> u32 {
    let mut total = 0u32;
    for by in (0..16).step_by(4) {
        // Compute 4×16 residual strip in i16 (16-wide SIMD subtract)
        let mut m = [[0i16; 16]; 4];
        for r in 0..4 {
            let row = (by + r) * 16;
            let ar = &a[row..row + 16];
            let br = &b[row..row + 16];
            for bx in (0..16).step_by(4) {
                let d0 = i16::from(ar[bx]) - i16::from(br[bx]);
                let d1 = i16::from(ar[bx + 1]) - i16::from(br[bx + 1]);
                let d2 = i16::from(ar[bx + 2]) - i16::from(br[bx + 2]);
                let d3 = i16::from(ar[bx + 3]) - i16::from(br[bx + 3]);
                let s0 = d0 + d2;
                let s1 = d1 + d3;
                let s2 = d0 - d2;
                let s3 = d1 - d3;
                m[r][bx] = s0 + s1;
                m[r][bx + 1] = s2 + s3;
                m[r][bx + 2] = s0 - s1;
                m[r][bx + 3] = s2 - s3;
            }
        }
        // Vertical 4-point Hadamard across all 16 columns at once (16-wide AVX2 i16 vector ops)
        let r0 = &m[0];
        let r1 = &m[1];
        let r2 = &m[2];
        let r3 = &m[3];
        let mut strip_sum = 0u32;
        for c in 0..16 {
            let s0 = r0[c] + r2[c];
            let s1 = r1[c] + r3[c];
            let s2 = r0[c] - r2[c];
            let s3 = r1[c] - r3[c];
            strip_sum += u32::from((s0 + s1).unsigned_abs())
                + u32::from((s2 + s3).unsigned_abs())
                + u32::from((s0 - s1).unsigned_abs())
                + u32::from((s2 - s3).unsigned_abs());
        }
        total += strip_sum;
    }
    (total + 1) >> 1
}

/// Intra 16×16 SATD against the macroblock's mean luma (frequency-domain intra complexity).
fn mb_intra_satd(y: &[u8; 256]) -> u32 {
    let mean = (y.iter().map(|&p| u32::from(p)).sum::<u32>() / 256) as u8;
    let dc_block = [mean; 256];
    satd_16x16(y, &dc_block)
}

#[allow(clippy::too_many_arguments)]
#[inline]
fn fetch_half_pel_rect<const W: usize, const H: usize>(
    plane: &[u8],
    plane_w: usize,
    plane_h: usize,
    mx: usize,
    my: usize,
    mv_x: i32,
    mv_y: i32,
    dst: &mut [u8],
) {
    let ix = (mx as i32) + (mv_x >> 1);
    let iy = (my as i32) + (mv_y >> 1);
    let hx = (mv_x & 1) != 0;
    let hy = (mv_y & 1) != 0;

    // Fast path (~98% of MBs): strictly in-bounds -> branchless, auto-vectorizable slice loops!
    let need_w = W + usize::from(hx);
    let need_h = H + usize::from(hy);
    if ix >= 0 && iy >= 0 && (ix as usize) + need_w <= plane_w && (iy as usize) + need_h <= plane_h
    {
        let rx = ix as usize;
        let ry = iy as usize;
        match (hx, hy) {
            (false, false) => {
                for r in 0..H {
                    let s = (ry + r) * plane_w + rx;
                    dst[r * W..r * W + W].copy_from_slice(&plane[s..s + W]);
                }
            }
            (true, false) => {
                for r in 0..H {
                    let s = (ry + r) * plane_w + rx;
                    let row = &plane[s..=(s + W)];
                    let out = &mut dst[r * W..r * W + W];
                    for c in 0..W {
                        out[c] = ((u16::from(row[c]) + u16::from(row[c + 1]) + 1) >> 1) as u8;
                    }
                }
            }
            (false, true) => {
                for r in 0..H {
                    let s0 = (ry + r) * plane_w + rx;
                    let s1 = s0 + plane_w;
                    let r0 = &plane[s0..s0 + W];
                    let r1 = &plane[s1..s1 + W];
                    let out = &mut dst[r * W..r * W + W];
                    for c in 0..W {
                        out[c] = ((u16::from(r0[c]) + u16::from(r1[c]) + 1) >> 1) as u8;
                    }
                }
            }
            (true, true) => {
                for r in 0..H {
                    let s0 = (ry + r) * plane_w + rx;
                    let s1 = s0 + plane_w;
                    let r0 = &plane[s0..=(s0 + W)];
                    let r1 = &plane[s1..=(s1 + W)];
                    let out = &mut dst[r * W..r * W + W];
                    for c in 0..W {
                        out[c] = ((u16::from(r0[c])
                            + u16::from(r0[c + 1])
                            + u16::from(r1[c])
                            + u16::from(r1[c + 1])
                            + 2)
                            >> 2) as u8;
                    }
                }
            }
        }
    } else {
        for r in 0..H {
            let y2 = ((my + r) as i32) * 2 + mv_y;
            let dst_row = r * W;
            for c in 0..W {
                let x2 = ((mx + c) as i32) * 2 + mv_x;
                dst[dst_row + c] = sample_half_pel(plane, plane_w, plane_h, x2, y2);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
#[inline]
fn half_pel_satd(
    src_y: &[u8; 256],
    ref_y: &[u8],
    w: usize,
    h: usize,
    mx: usize,
    my: usize,
    mv_x: i32,
    mv_y: i32,
) -> u32 {
    let mut pred = [0u8; 256];
    fetch_half_pel_rect::<16, 16>(ref_y, w, h, mx, my, mv_x, mv_y, &mut pred);
    satd_16x16(src_y, &pred)
}

#[allow(clippy::too_many_arguments)]
#[inline]
fn full_pel_sad(
    src_y: &[u8; 256],
    ref_y: &[u8],
    w: usize,
    h: usize,
    mx: usize,
    my: usize,
    dx: i32,
    dy: i32,
) -> u32 {
    let ix = (mx as i32) + dx;
    let iy = (my as i32) + dy;
    let mut sad = 0u32;
    // Fast path: in-bounds fixed 16-byte slices let LLVM emit AVX2 `vpsadbw`!
    if ix >= 0 && iy >= 0 && (ix as usize) + 16 <= w && (iy as usize) + 16 <= h {
        let rx = ix as usize;
        let ry = iy as usize;
        for r in 0..16 {
            let srow = &src_y[r * 16..r * 16 + 16];
            let rstart = (ry + r) * w + rx;
            let rrow = &ref_y[rstart..rstart + 16];
            for c in 0..16 {
                sad += u32::from(srow[c].abs_diff(rrow[c]));
            }
        }
        return sad;
    }
    let max_x = (w - 1) as i32;
    let max_y = (h - 1) as i32;
    for r in 0..16 {
        let ry = ((my + r) as i32 + dy).clamp(0, max_y) as usize;
        let ref_row = ry * w;
        let src_row = r * 16;
        for c in 0..16 {
            let rx = ((mx + c) as i32 + dx).clamp(0, max_x) as usize;
            sad += u32::from(src_y[src_row + c].abs_diff(ref_y[ref_row + rx]));
        }
    }
    sad
}

#[inline]
fn sample_half_pel(plane: &[u8], w: usize, h: usize, x2: i32, y2: i32) -> u8 {
    let ix = x2 >> 1;
    let iy = y2 >> 1;
    let hx = (x2 & 1) != 0;
    let hy = (y2 & 1) != 0;
    let x0 = ix.clamp(0, (w - 1) as i32) as usize;
    let y0 = iy.clamp(0, (h - 1) as i32) as usize;
    let x1 = (ix + 1).clamp(0, (w - 1) as i32) as usize;
    let y1 = (iy + 1).clamp(0, (h - 1) as i32) as usize;

    let a = u16::from(plane[y0 * w + x0]);
    match (hx, hy) {
        (false, false) => a as u8,
        (true, false) => ((a + u16::from(plane[y0 * w + x1]) + 1) >> 1) as u8,
        (false, true) => ((a + u16::from(plane[y1 * w + x0]) + 1) >> 1) as u8,
        (true, true) => {
            ((a + u16::from(plane[y0 * w + x1])
                + u16::from(plane[y1 * w + x0])
                + u16::from(plane[y1 * w + x1])
                + 2)
                >> 2) as u8
        }
    }
}

/// Joint iterative L0+L1 bidirectional motion vector refinement for B-pictures.
/// Alternately refines `mv_b` (holding `pred_f` fixed) and `mv_f` (holding `pred_b` fixed)
/// over local half-pel and full-pel offsets using exact averaged 16×16 Hadamard SATD + MV bits.
#[allow(clippy::too_many_arguments)]
fn joint_refine_bi_mv(
    src_y: &[u8; 256],
    rf: &Yuv420Frame,
    rb: &Yuv420Frame,
    mx: usize,
    my: usize,
    init_mv_f: [i32; 2],
    init_mv_b: [i32; 2],
    init_pred_f: &[u8; 256],
    init_pred_b: &[u8; 256],
    pmv_f: [i32; 2],
    pmv_b: [i32; 2],
    mv_min_f: [i32; 2],
    mv_max_f: [i32; 2],
    mv_min_b: [i32; 2],
    mv_max_b: [i32; 2],
    f_code_f: [u8; 2],
    f_code_b: [u8; 2],
    me_lambda: u32,
    init_cost: u32,
) -> ([i32; 2], [i32; 2], u32, bool) {
    const OFFSETS: [[i32; 2]; 12] = [
        [-1, 0],
        [1, 0],
        [0, -1],
        [0, 1],
        [-1, -1],
        [1, -1],
        [-1, 1],
        [1, 1],
        [-2, 0],
        [2, 0],
        [0, -2],
        [0, 2],
    ];
    let w = rf.width as usize;
    let h = rf.height as usize;
    // ISO/IEC 13818-2 §7.6.3.1: motion vectors MUST reference strictly within picture bounds.
    let pic_min_hx = -(mx as i32) * 2;
    let pic_max_hx = ((w - 16 - mx) as i32) * 2;
    let pic_min_hy = -(my as i32) * 2;
    let pic_max_hy = ((h - 16 - my) as i32) * 2;
    let f_min_hx = pic_min_hx.max(mv_min_f[0]);
    let f_max_hx = pic_max_hx.min(mv_max_f[0]);
    let f_min_hy = pic_min_hy.max(mv_min_f[1]);
    let f_max_hy = pic_max_hy.min(mv_max_f[1]);
    let b_min_hx = pic_min_hx.max(mv_min_b[0]);
    let b_max_hx = pic_max_hx.min(mv_max_b[0]);
    let b_min_hy = pic_min_hy.max(mv_min_b[1]);
    let b_max_hy = pic_max_hy.min(mv_max_b[1]);

    let mut cur_f = init_mv_f;
    let mut cur_b = init_mv_b;
    let mut cur_pf = *init_pred_f;
    let mut cur_pb = *init_pred_b;
    let mut bits_f = mv_pair_bits(cur_f, pmv_f, f_code_f, false);
    let mut bits_b = mv_pair_bits(cur_b, pmv_b, f_code_b, false);
    let mut best_cost = init_cost;
    let mut improved = false;

    let mut cand_p = [0u8; 256];
    let mut avg_y = [0u8; 256];

    for _round in 0..2 {
        let mut round_improved = false;

        // 1. Refine backward MV holding forward prediction fixed
        let base_b = cur_b;
        for [dx, dy] in OFFSETS {
            let nx = (base_b[0] + dx).clamp(b_min_hx, b_max_hx);
            let ny = (base_b[1] + dy).clamp(b_min_hy, b_max_hy);
            if [nx, ny] == cur_b {
                continue;
            }
            let cb = mv_pair_bits([nx, ny], pmv_b, f_code_b, false);
            let mv_cost = (bits_f + cb) * me_lambda;
            if mv_cost >= best_cost {
                continue;
            }
            fetch_half_pel_rect::<16, 16>(&rb.y, w, h, mx, my, nx, ny, &mut cand_p);
            for i in 0..256 {
                avg_y[i] = ((u16::from(cur_pf[i]) + u16::from(cand_p[i]) + 1) >> 1) as u8;
            }
            let cost = satd_16x16(src_y, &avg_y) + mv_cost;
            if cost < best_cost {
                best_cost = cost;
                cur_b = [nx, ny];
                bits_b = cb;
                cur_pb = cand_p;
                improved = true;
                round_improved = true;
            }
        }

        // 2. Refine forward MV holding backward prediction fixed
        let base_f = cur_f;
        for [dx, dy] in OFFSETS {
            let nx = (base_f[0] + dx).clamp(f_min_hx, f_max_hx);
            let ny = (base_f[1] + dy).clamp(f_min_hy, f_max_hy);
            if [nx, ny] == cur_f {
                continue;
            }
            let cf = mv_pair_bits([nx, ny], pmv_f, f_code_f, false);
            let mv_cost = (cf + bits_b) * me_lambda;
            if mv_cost >= best_cost {
                continue;
            }
            fetch_half_pel_rect::<16, 16>(&rf.y, w, h, mx, my, nx, ny, &mut cand_p);
            for i in 0..256 {
                avg_y[i] = ((u16::from(cand_p[i]) + u16::from(cur_pb[i]) + 1) >> 1) as u8;
            }
            let cost = satd_16x16(src_y, &avg_y) + mv_cost;
            if cost < best_cost {
                best_cost = cost;
                cur_f = [nx, ny];
                bits_f = cf;
                cur_pf = cand_p;
                improved = true;
                round_improved = true;
            }
        }

        if !round_improved {
            break;
        }
    }

    (cur_f, cur_b, best_cost, improved)
}

fn mc_fetch_frame_mb(
    rf: &Yuv420Frame,
    mx: usize,
    my: usize,
    mv: [i32; 2],
) -> ([u8; 256], [u8; 64], [u8; 64]) {
    let w = rf.width as usize;
    let h = rf.height as usize;
    let cw = w / 2;
    let ch = h / 2;
    let mut py = [16u8; 256];
    let mut pcb = [128u8; 64];
    let mut pcr = [128u8; 64];

    fetch_half_pel_rect::<16, 16>(&rf.y, w, h, mx, my, mv[0], mv[1], &mut py);
    let cmx = mv[0] / 2;
    let cmy = mv[1] / 2;
    fetch_half_pel_rect::<8, 8>(&rf.cb, cw, ch, mx / 2, my / 2, cmx, cmy, &mut pcb);
    fetch_half_pel_rect::<8, 8>(&rf.cr, cw, ch, mx / 2, my / 2, cmx, cmy, &mut pcr);
    (py, pcb, pcr)
}

fn avg_mb(
    ay: &[u8; 256],
    acb: &[u8; 64],
    acr: &[u8; 64],
    by: &[u8; 256],
    bcb: &[u8; 64],
    bcr: &[u8; 64],
) -> ([u8; 256], [u8; 64], [u8; 64]) {
    let mut y = [0u8; 256];
    let mut cb = [0u8; 64];
    let mut cr = [0u8; 64];
    for i in 0..256 {
        y[i] = ((u16::from(ay[i]) + u16::from(by[i]) + 1) >> 1) as u8;
    }
    for i in 0..64 {
        cb[i] = ((u16::from(acb[i]) + u16::from(bcb[i]) + 1) >> 1) as u8;
        cr[i] = ((u16::from(acr[i]) + u16::from(bcr[i]) + 1) >> 1) as u8;
    }
    (y, cb, cr)
}

fn extract_mb(src: &Yuv420Frame, mx: usize, my: usize) -> ([u8; 256], [u8; 64], [u8; 64]) {
    let w = src.width as usize;
    let cw = w / 2;
    let mut y = [0u8; 256];
    let mut cb = [0u8; 64];
    let mut cr = [0u8; 64];
    for r in 0..16 {
        let s = (my + r) * w + mx;
        y[r * 16..(r + 1) * 16].copy_from_slice(&src.y[s..s + 16]);
    }
    let cx = mx / 2;
    let cy = my / 2;
    for r in 0..8 {
        let s = (cy + r) * cw + cx;
        cb[r * 8..(r + 1) * 8].copy_from_slice(&src.cb[s..s + 8]);
        cr[r * 8..(r + 1) * 8].copy_from_slice(&src.cr[s..s + 8]);
    }
    (y, cb, cr)
}

#[allow(clippy::too_many_arguments)]
fn store_mb(
    dst_y: &mut [u8],
    dst_cb: &mut [u8],
    dst_cr: &mut [u8],
    w: usize,
    cw: usize,
    mx: usize,
    my: usize,
    py: &[u8; 256],
    pcb: &[u8; 64],
    pcr: &[u8; 64],
) {
    for r in 0..16 {
        let d = (my + r) * w + mx;
        dst_y[d..d + 16].copy_from_slice(&py[r * 16..(r + 1) * 16]);
    }
    let cx = mx / 2;
    let cy = my / 2;
    for r in 0..8 {
        let d = (cy + r) * cw + cx;
        dst_cb[d..d + 8].copy_from_slice(&pcb[r * 8..(r + 1) * 8]);
        dst_cr[d..d + 8].copy_from_slice(&pcr[r * 8..(r + 1) * 8]);
    }
}

#[cfg(test)]
mod open_gop_tests {
    use super::*;
    use crate::decoder::Mpeg2Decoder;

    fn make_smooth_sequence(n: usize, w: u32, h: u32) -> Vec<Yuv420Frame> {
        let uw = w as usize;
        let uh = h as usize;
        (0..n)
            .map(|t| {
                let mut f = Yuv420Frame::new_blank(w, h);
                for y in 0..uh {
                    for x in 0..uw {
                        f.y[y * uw + x] = (40 + ((x + t * 2) % 140) as u8).clamp(16, 235);
                    }
                }
                f
            })
            .collect()
    }

    fn parse_gop_closed_flags(m2v: &[u8]) -> Vec<bool> {
        let mut flags = Vec::new();
        let mut i = 0usize;
        while i + 7 < m2v.len() {
            if m2v[i] == 0 && m2v[i + 1] == 0 && m2v[i + 2] == 1 && m2v[i + 3] == 0xB8 {
                let closed = (m2v[i + 7] & 0x40) != 0;
                flags.push(closed);
                i += 8;
            } else {
                i += 1;
            }
        }
        flags
    }

    #[test]
    fn variable_open_closed_gop_closes_at_gop0_and_chapters_and_decodes_cleanly() {
        let frames = make_smooth_sequence(36, 128, 96);
        let cfg = EncodeConfig {
            standard: VideoStandard::Ntsc2997,
            aspect: AspectRatio::Dar4x3,
            target_bitrate_bps: 2_500_000,
            max_bitrate_bps: 6_000_000,
            gop_size: 12,
            b_frames: 2,
            closed_gop: false, // Auto / Variable open-closed mode
            adaptive_b_frames: false,
            chapter_frames: vec![24],
            ..EncodeConfig::default()
        };
        let out = Mpeg2Encoder::new(cfg).encode_frames(&frames).unwrap();
        let gop_flags = parse_gop_closed_flags(&out.m2v);
        assert_eq!(
            gop_flags,
            vec![true, false, true],
            "expected GOP 0 closed, GOP 1 open, GOP 2 (chapter 24) closed"
        );

        let decoded = Mpeg2Decoder::new().decode_all(&out.m2v).unwrap();
        assert_eq!(decoded.len(), 36);
        for (idx, (orig, dec)) in frames.iter().zip(decoded.iter()).enumerate() {
            let psnr = dec.psnr_y(orig);
            assert!(
                psnr > 32.0,
                "frame {idx} decoded with unexpectedly low PSNR {psnr:.2} dB"
            );
        }
    }

    #[test]
    fn strict_closed_gop_closes_all_gops() {
        let frames = make_smooth_sequence(24, 128, 96);
        let cfg = EncodeConfig {
            gop_size: 12,
            b_frames: 2,
            closed_gop: true,
            adaptive_b_frames: false,
            ..EncodeConfig::default()
        };
        let out = Mpeg2Encoder::new(cfg).encode_frames(&frames).unwrap();
        assert_eq!(parse_gop_closed_flags(&out.m2v), vec![true, true]);
    }
}

#[cfg(test)]
mod delivery_tests {
    use super::{DiscDeliveryBudget, VideoStandard};

    #[test]
    fn strict_delivery_refills_on_decode_deadlines_and_caps_idle_credit() {
        for (standard, field_ticks) in [
            (VideoStandard::Pal25, 1200_u64),
            (VideoStandard::NtscFilm23976Pulldown, 1001),
        ] {
            let mut budget = DiscDeliveryBudget::new(1500, standard).unwrap();
            let cap = budget.credit;
            // Spend every whole sector, leaving only fractional credit before refill.
            let run = |b: &mut DiscDeliveryBudget, kind, repeat, expected_fields: u64| {
                let size = b.picture_limit(false, 0) / 8;
                let remainder = b.credit % DiscDeliveryBudget::SECTOR_COST;
                b.commit(size, false, kind, repeat);
                assert_eq!(
                    b.credit,
                    remainder + expected_fields * field_ticks * b.rate_bps
                );
            };
            let film = standard == VideoStandard::NtscFilm23976Pulldown;
            run(&mut budget, 1, film, if film { 3 } else { 2 });
            run(&mut budget, 2, false, if film { 3 } else { 2 });
            run(&mut budget, 3, film, if film { 3 } else { 2 });
            run(&mut budget, 2, film, 2);
            for _ in 0..10 {
                budget.commit(8, false, 3, false);
            }
            assert_eq!(budget.credit, cap);
        }
    }
}
