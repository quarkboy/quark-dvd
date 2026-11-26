//! Program System Target Decoder (P-STD) buffer model and drift-free 27 MHz SCR clock.

use std::collections::VecDeque;

use quark_spec::SECTOR_SIZE;
use quark_spec::vob::DVD_MUX_RATE;

/// DVD-Video P-STD Video buffer size (232 KiB = 237,568 bytes).
pub const PSTD_VIDEO_BUFFER_BYTES: usize = 232 * 1024;

/// DVD-Video P-STD Audio buffer size (4 KiB = 4,096 bytes).
pub const PSTD_AUDIO_BUFFER_BYTES: usize = 4 * 1024;

/// DVD-Video P-STD Subpicture buffer size (53,220 bytes).
pub const PSTD_SPU_BUFFER_BYTES: usize = 53_220;

/// Exact drift-free 27 MHz System Clock Reference (SCR) generator for 2048-byte DVD packs.
#[derive(Debug, Clone)]
pub struct ScrClock {
    /// Whole 27 MHz ticks.
    ticks_27mhz: u64,
    /// Rational remainder (modulo `mux_bytes_per_sec`) to eliminate long-movie drift.
    rem: u64,
    mux_bytes_per_sec: u64,
}

impl ScrClock {
    pub fn new(initial_90khz: u64, mux_rate_units: u32) -> Self {
        Self {
            ticks_27mhz: initial_90khz.saturating_mul(300),
            rem: 0,
            mux_bytes_per_sec: u64::from(mux_rate_units) * 50,
        }
    }

    pub fn default_dvd() -> Self {
        Self::new(0, DVD_MUX_RATE)
    }

    /// Current 33-bit SCR base (90 kHz) and 9-bit SCR extension (`0..=299`).
    pub fn scr(&self) -> (u64, u16) {
        let base = (self.ticks_27mhz / 300) & 0x1_FFFF_FFFF;
        let ext = (self.ticks_27mhz % 300) as u16;
        (base, ext)
    }

    /// Advances the SCR clock by one 2048-byte DVD pack duration.
    pub fn advance_pack(&mut self) {
        let num = (SECTOR_SIZE as u64) * 27_000_000 + self.rem;
        self.ticks_27mhz += num / self.mux_bytes_per_sec;
        self.rem = num % self.mux_bytes_per_sec;
    }

    /// Jumps the SCR clock forward if `target_90khz` is ahead of the current SCR
    /// (models idle channel time when instantaneous bitrate < 10.08 Mbps).
    pub fn advance_to_at_least(&mut self, target_90khz: u64) {
        let target_27 = target_90khz.saturating_mul(300);
        if target_27 > self.ticks_27mhz {
            self.ticks_27mhz = target_27;
            self.rem = 0;
        }
    }
}

#[derive(Debug, Clone)]
struct BufferChannel {
    capacity: usize,
    occupancy: usize,
    peak: usize,
    queue: VecDeque<(u64, usize)>,
}

impl BufferChannel {
    fn new(capacity: usize) -> Self {
        Self {
            capacity,
            occupancy: 0,
            peak: 0,
            queue: VecDeque::new(),
        }
    }

    fn drain_until(&mut self, scr_90khz: u64) {
        while let Some(&(dts, sz)) = self.queue.front() {
            if dts <= scr_90khz {
                self.queue.pop_front();
                self.occupancy = self.occupancy.saturating_sub(sz);
            } else {
                break;
            }
        }
    }

    fn earliest_drain_pts(&self) -> Option<u64> {
        self.queue.front().map(|&(dts, _)| dts)
    }

    fn space_available(&mut self, scr_90khz: u64) -> usize {
        self.drain_until(scr_90khz);
        self.capacity.saturating_sub(self.occupancy)
    }

    fn push(&mut self, scr_90khz: u64, dts_90khz: u64, bytes: usize) -> (bool, bool) {
        self.drain_until(scr_90khz);
        let underflow = scr_90khz > dts_90khz;
        self.occupancy += bytes;
        if self.occupancy > self.peak {
            self.peak = self.occupancy;
        }
        let overflow = self.occupancy > self.capacity;
        self.queue.push_back((dts_90khz, bytes));
        (underflow, overflow)
    }
}

/// Summary statistics from the P-STD buffer simulation during muxing.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PstdStats {
    pub peak_video_bytes: usize,
    pub peak_audio_bytes: usize,
    pub peak_spu_bytes: usize,
    pub underflow_count: usize,
    pub overflow_count: usize,
}

/// DVD-Video Program System Target Decoder (P-STD) buffer simulator.
#[derive(Debug, Clone)]
pub struct PstdModel {
    video: BufferChannel,
    audio: [BufferChannel; 8],
    spu: BufferChannel,
    underflow_count: usize,
    overflow_count: usize,
}

impl Default for PstdModel {
    fn default() -> Self {
        Self::new()
    }
}

impl PstdModel {
    pub fn new() -> Self {
        Self {
            video: BufferChannel::new(PSTD_VIDEO_BUFFER_BYTES),
            audio: std::array::from_fn(|_| BufferChannel::new(PSTD_AUDIO_BUFFER_BYTES)),
            spu: BufferChannel::new(PSTD_SPU_BUFFER_BYTES),
            underflow_count: 0,
            overflow_count: 0,
        }
    }

    /// Wake the interleaver when either the blocked video or a buffered audio stream
    /// can make progress. Waiting only for video can skip an audio decode deadline.
    pub fn video_wait_until(&mut self, scr: u64, bytes: usize) -> Option<u64> {
        if self.video.space_available(scr) >= bytes {
            return None;
        }
        let video = self.video.earliest_drain_pts()?;
        Some(
            self.audio
                .iter_mut()
                .filter_map(|ch| {
                    ch.drain_until(scr);
                    ch.earliest_drain_pts()
                })
                .fold(video, u64::min),
        )
    }

    /// Advances `clock` if needed so `bytes` will fit in the 232 KiB video P-STD buffer without overflow.
    pub fn pace_video(&mut self, clock: &mut ScrClock, bytes: usize) {
        while self.video.space_available(clock.scr().0) < bytes {
            if let Some(next_dts) = self.video.earliest_drain_pts() {
                clock.advance_to_at_least(next_dts);
            } else {
                break;
            }
        }
    }

    pub fn push_video(&mut self, scr_90khz: u64, dts_90khz: u64, bytes: usize) {
        let (uf, of) = self.video.push(scr_90khz, dts_90khz, bytes);
        if uf {
            self.underflow_count += 1;
        }
        if of {
            self.overflow_count += 1;
        }
    }

    /// Returns available free bytes in `stream_idx`'s 4 KiB audio P-STD buffer at `scr_90khz`.
    pub fn audio_space_available(&mut self, stream_idx: usize, scr_90khz: u64) -> usize {
        self.audio
            .get_mut(stream_idx)
            .map_or(0, |ch| ch.space_available(scr_90khz))
    }

    /// Advances `clock` if needed so `bytes` will fit in the audio P-STD buffer without overflow.
    pub fn pace_audio(&mut self, stream_idx: usize, clock: &mut ScrClock, bytes: usize) {
        if let Some(ch) = self.audio.get_mut(stream_idx) {
            while ch.space_available(clock.scr().0) < bytes {
                if let Some(next_pts) = ch.earliest_drain_pts() {
                    clock.advance_to_at_least(next_pts);
                } else {
                    break;
                }
            }
        }
    }

    pub fn push_audio(&mut self, stream_idx: usize, scr_90khz: u64, pts_90khz: u64, bytes: usize) {
        if let Some(ch) = self.audio.get_mut(stream_idx) {
            let (uf, of) = ch.push(scr_90khz, pts_90khz, bytes);
            if uf {
                self.underflow_count += 1;
            }
            if of {
                self.overflow_count += 1;
            }
        }
    }

    pub fn push_spu(&mut self, scr_90khz: u64, pts_90khz: u64, bytes: usize) {
        let (uf, of) = self.spu.push(scr_90khz, pts_90khz, bytes);
        if uf {
            self.underflow_count += 1;
        }
        if of {
            self.overflow_count += 1;
        }
    }

    pub fn stats(&self) -> PstdStats {
        let peak_audio_bytes = self.audio.iter().map(|c| c.peak).max().unwrap_or(0);
        PstdStats {
            peak_video_bytes: self.video.peak,
            peak_audio_bytes,
            peak_spu_bytes: self.spu.peak,
            underflow_count: self.underflow_count,
            overflow_count: self.overflow_count,
        }
    }
}
