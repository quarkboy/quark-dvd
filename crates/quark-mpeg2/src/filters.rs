//! Classic AviSynth-inspired pure-Rust video restoration & cleanup filter pipeline.
//!
//! Operates as a streaming, constant-memory (`<= 3` frames buffered) `FrameSource` wrapper so
//! every filter works identically on `.y4m`, `.mp4`, `.mkv`, `.mov`, `.vpy`, and `.avs` inputs
//! with zero external dependencies and `unsafe_code = "forbid"`.
//!
//! Pipeline order follows classic Doom9 DVD mastering best practices:
//! 1. **Stab** (`DePan` / `Stab`-inspired): global translation gate-weave / micro-jitter stabilizer
//! 2. **DeSpot** (`DeSpot`-inspired): single-frame impulse dust / dirt / dropout cleaner
//! 3. **MDegrain** (`MVTools2 MDegrain1`-inspired): motion-compensated 3-frame temporal degrainer
//! 4. **LSF Sharpen** (`LSFmod`-inspired): local-extrema-clamped halo-free luma sharpener
//! 5. **Deband** (`f3kdb` / `GradFun3`-inspired): gradient debanding with subtle dither grain
//! 6. **Levels / Tweak / Limiter / ChromaShift**: 256-entry LUT broadcast color & chroma cleanup

#![allow(
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::many_single_char_names,
    clippy::needless_range_loop
)]

use crate::encoder::FrameSource;
use crate::{Mpeg2Result, Yuv420Frame};

/// Configuration for the optional AviSynth-inspired video cleanup pipeline.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FilterConfig {
    /// Enable `Stab`/`DePan`-inspired micro-jitter & gate-weave stabilization.
    pub stab_enabled: bool,
    /// Maximum pixel shift for stabilization (`1..=16`, default `4`).
    pub stab_max_shift: i32,

    /// Enable `DeSpot`-inspired single-frame impulse dust & dropout removal.
    pub despot_enabled: bool,
    /// Minimum luma deviation from both temporal neighbors to classify as an impulse speck (`4..=80`, default `18`).
    pub despot_threshold: u8,

    /// Enable `MVTools2 MDegrain1`-inspired motion-compensated temporal degraining.
    pub degrain_enabled: bool,
    /// Block SAD threshold (`50..=1000`, default `300`, matching AviSynth `MDegrain` `thSAD` scale).
    pub degrain_th_sad: u32,

    /// `LSFmod`-inspired halo-free limited luma sharpening strength (`0.0` = off, `0.0..=2.0`).
    pub sharpen_strength: f32,
    /// Maximum allowed overshoot past local 3×3 neighborhood extrema (`0..=16`, default `1`).
    pub sharpen_overshoot: u8,

    /// Enable `f3kdb`/`GradFun3`-inspired gradient debanding.
    pub deband_enabled: bool,
    /// Maximum luma/chroma difference to consider a pixel part of a smooth gradient (`2..=48`, default `12`).
    pub deband_threshold: u8,
    /// Sampling radius in luma pixels (`4..=32`, default `12`).
    pub deband_range: usize,
    /// Subtle dither grain amplitude added inside debanded areas (`0..=16`, default `4`).
    pub deband_grain: u8,

    /// Luma brightness offset (`-64..=64`, default `0`).
    pub brightness: i32,
    /// Luma contrast multiplier around mid-grey (`0.5..=2.0`, default `1.0`).
    pub contrast: f32,
    /// Luma gamma exponent (`0.5..=2.0`, default `1.0`).
    pub gamma: f32,
    /// Chroma saturation multiplier (`0.0..=2.0`, default `1.0`).
    pub saturation: f32,
    /// ITU-R BT.601 broadcast-safe limiter (`Y: 16..=235`, `Cb/Cr: 16..=240`).
    pub broadcast_limiter: bool,
    /// Horizontal chroma plane shift in chroma pixels (`-8..=8`, default `0`, fixes VHS chroma bleed).
    pub chroma_shift_x: i32,
    /// Vertical chroma plane shift in chroma pixels (`-8..=8`, default `0`).
    pub chroma_shift_y: i32,
}

impl Default for FilterConfig {
    fn default() -> Self {
        Self {
            stab_enabled: false,
            stab_max_shift: 4,
            despot_enabled: false,
            despot_threshold: 18,
            degrain_enabled: false,
            degrain_th_sad: 300,
            sharpen_strength: 0.0,
            sharpen_overshoot: 1,
            deband_enabled: false,
            deband_threshold: 12,
            deband_range: 12,
            deband_grain: 4,
            brightness: 0,
            contrast: 1.0,
            gamma: 1.0,
            saturation: 1.0,
            broadcast_limiter: false,
            chroma_shift_x: 0,
            chroma_shift_y: 0,
        }
    }
}

impl FilterConfig {
    /// Returns `true` if any cleanup filter is enabled or has non-identity parameters.
    pub fn is_active(&self) -> bool {
        self.stab_enabled
            || self.despot_enabled
            || self.degrain_enabled
            || self.sharpen_strength > 0.001
            || self.deband_enabled
            || self.levels_active()
            || self.chroma_shift_x != 0
            || self.chroma_shift_y != 0
    }

    /// Returns `true` if any Levels / Tweak / Broadcast Limiter adjustment is active.
    pub fn levels_active(&self) -> bool {
        self.brightness != 0
            || (self.contrast - 1.0).abs() > 0.001
            || (self.gamma - 1.0).abs() > 0.001
            || (self.saturation - 1.0).abs() > 0.001
            || self.broadcast_limiter
    }

    /// Returns `true` if any temporal filter requiring `[prev, cur, next]` is enabled.
    fn needs_temporal_window(&self) -> bool {
        self.despot_enabled || self.degrain_enabled
    }

    fn sanitized(&self) -> Self {
        Self {
            stab_enabled: self.stab_enabled,
            stab_max_shift: self.stab_max_shift.clamp(1, 16),
            despot_enabled: self.despot_enabled,
            despot_threshold: self.despot_threshold.clamp(4, 80),
            degrain_enabled: self.degrain_enabled,
            degrain_th_sad: self.degrain_th_sad.clamp(50, 1000),
            sharpen_strength: self.sharpen_strength.clamp(0.0, 2.0),
            sharpen_overshoot: self.sharpen_overshoot.min(16),
            deband_enabled: self.deband_enabled,
            deband_threshold: self.deband_threshold.clamp(2, 48),
            deband_range: self.deband_range.clamp(4, 32),
            deband_grain: self.deband_grain.min(16),
            brightness: self.brightness.clamp(-64, 64),
            contrast: self.contrast.clamp(0.5, 2.0),
            gamma: self.gamma.clamp(0.5, 2.0),
            saturation: self.saturation.clamp(0.0, 2.0),
            broadcast_limiter: self.broadcast_limiter,
            chroma_shift_x: self.chroma_shift_x.clamp(-8, 8),
            chroma_shift_y: self.chroma_shift_y.clamp(-8, 8),
        }
    }
}

/// Streaming `FrameSource` wrapper that applies enabled AviSynth-inspired cleanup filters
/// on-the-fly with constant memory (at most 3 frames in flight).
#[derive(Debug)]
pub struct FilteredFrameSource<S: FrameSource> {
    inner: S,
    cfg: FilterConfig,
    y_lut: [u8; 256],
    c_lut: [u8; 256],
    // Stabilizer state
    stab_prev_raw: Option<Yuv420Frame>,
    stab_acc_x: f32,
    stab_acc_y: f32,
    // 3-frame temporal window (post-stabilization) for DeSpot / MDegrain
    win_prev: Option<Yuv420Frame>,
    win_cur: Option<Yuv420Frame>,
    win_next: Option<Yuv420Frame>,
    primed: bool,
    frame_idx: usize,
}

impl<S: FrameSource> FilteredFrameSource<S> {
    pub fn new(inner: S, cfg: FilterConfig) -> Self {
        let cfg = cfg.sanitized();
        let (y_lut, c_lut) = build_levels_luts(&cfg);
        Self {
            inner,
            cfg,
            y_lut,
            c_lut,
            stab_prev_raw: None,
            stab_acc_x: 0.0,
            stab_acc_y: 0.0,
            win_prev: None,
            win_cur: None,
            win_next: None,
            primed: false,
            frame_idx: 0,
        }
    }

    /// Reads the next raw frame from `inner` and applies `Stab` if enabled.
    fn pull_stabilized(&mut self) -> Mpeg2Result<Option<Yuv420Frame>> {
        let Some(raw) = self.inner.next_frame()? else {
            return Ok(None);
        };
        if !self.cfg.stab_enabled {
            return Ok(Some(raw));
        }
        let max_s = self.cfg.stab_max_shift;
        if let Some(prev) = &self.stab_prev_raw {
            let (dx, dy) = estimate_global_shift(prev, &raw, max_s);
            // High-pass jitter cancellation: damp slow drift/pans while canceling sudden frame jitter
            self.stab_acc_x =
                (self.stab_acc_x * 0.65 - (dx as f32)).clamp(-(max_s as f32), max_s as f32);
            self.stab_acc_y =
                (self.stab_acc_y * 0.65 - (dy as f32)).clamp(-(max_s as f32), max_s as f32);
            let sx = self.stab_acc_x.round() as i32;
            let sy = self.stab_acc_y.round() as i32;
            let shifted = if sx == 0 && sy == 0 {
                raw.clone()
            } else {
                shift_frame_mirror(&raw, sx, sy)
            };
            self.stab_prev_raw = Some(raw);
            Ok(Some(shifted))
        } else {
            self.stab_acc_x = 0.0;
            self.stab_acc_y = 0.0;
            self.stab_prev_raw = Some(raw.clone());
            Ok(Some(raw))
        }
    }

    /// Applies spatial post-filters (`LSF`, `Deband`, `Levels/Limiter`, `ChromaShift`) to `frame`.
    fn apply_spatial_filters(&self, frame: &mut Yuv420Frame, frame_idx: usize) {
        if self.cfg.sharpen_strength > 0.001 {
            apply_limited_sharpen(frame, self.cfg.sharpen_strength, self.cfg.sharpen_overshoot);
        }
        if self.cfg.deband_enabled {
            apply_deband(
                frame,
                self.cfg.deband_threshold,
                self.cfg.deband_range,
                self.cfg.deband_grain,
                frame_idx,
            );
        }
        if self.cfg.levels_active() {
            for v in &mut frame.y {
                *v = self.y_lut[usize::from(*v)];
            }
            for v in &mut frame.cb {
                *v = self.c_lut[usize::from(*v)];
            }
            for v in &mut frame.cr {
                *v = self.c_lut[usize::from(*v)];
            }
        }
        if self.cfg.chroma_shift_x != 0 || self.cfg.chroma_shift_y != 0 {
            apply_chroma_shift(frame, self.cfg.chroma_shift_x, self.cfg.chroma_shift_y);
        }
    }
}

impl<S: FrameSource> FrameSource for FilteredFrameSource<S> {
    fn width(&self) -> u32 {
        self.inner.width()
    }

    fn height(&self) -> u32 {
        self.inner.height()
    }

    fn rewind(&mut self) -> Mpeg2Result<()> {
        self.inner.rewind()?;
        self.stab_prev_raw = None;
        self.stab_acc_x = 0.0;
        self.stab_acc_y = 0.0;
        self.win_prev = None;
        self.win_cur = None;
        self.win_next = None;
        self.primed = false;
        self.frame_idx = 0;
        Ok(())
    }

    fn next_frame(&mut self) -> Mpeg2Result<Option<Yuv420Frame>> {
        if !self.cfg.needs_temporal_window() {
            let Some(mut f) = self.pull_stabilized()? else {
                return Ok(None);
            };
            let idx = self.frame_idx;
            self.frame_idx += 1;
            self.apply_spatial_filters(&mut f, idx);
            return Ok(Some(f));
        }

        // Prime the 3-frame sliding window on the first call
        if !self.primed {
            self.primed = true;
            self.win_cur = self.pull_stabilized()?;
            if self.win_cur.is_some() {
                self.win_next = self.pull_stabilized()?;
            }
        }

        let Some(mut cur) = self.win_cur.take() else {
            return Ok(None);
        };
        let prev_ref = self.win_prev.as_ref();
        let next_ref = self.win_next.as_ref();

        // Preserve un-modified stabilized frame as `win_prev` for the next step
        let cur_clean_copy = cur.clone();

        // Stage 2: DeSpot (single-frame impulse speck removal)
        if self.cfg.despot_enabled
            && let (Some(p), Some(n)) = (prev_ref, next_ref)
        {
            apply_despot(&mut cur, p, n, self.cfg.despot_threshold);
        }

        // Stage 3: MDegrain (motion-compensated temporal degraining)
        if self.cfg.degrain_enabled && (prev_ref.is_some() || next_ref.is_some()) {
            cur = apply_mdegrain1(&cur, prev_ref, next_ref, self.cfg.degrain_th_sad);
        }

        // Stages 4–6: Spatial filters
        let idx = self.frame_idx;
        self.frame_idx += 1;
        self.apply_spatial_filters(&mut cur, idx);

        // Advance sliding window
        self.win_prev = Some(cur_clean_copy);
        self.win_cur = self.win_next.take();
        if self.win_cur.is_some() {
            self.win_next = self.pull_stabilized()?;
        }

        Ok(Some(cur))
    }
}

// ============================================================================
// 1. Stab / DePan-Inspired Global Micro-Jitter Stabilizer
// ============================================================================

#[inline]
fn sad_16x16_inbounds(
    a: &[u8],
    b: &[u8],
    w: usize,
    ax: usize,
    ay: usize,
    bx: usize,
    by: usize,
) -> u32 {
    let mut sad = 0u32;
    for r in 0..16 {
        let ra = &a[(ay + r) * w + ax..(ay + r) * w + ax + 16];
        let rb = &b[(by + r) * w + bx..(by + r) * w + bx + 16];
        for c in 0..16 {
            sad += u32::from(ra[c].abs_diff(rb[c]));
        }
    }
    sad
}

/// Estimates global integer translation `(dx, dy)` from `prev` to `cur` via median of a 5×4
/// interior block-matching grid (outlier-resistant to moving foreground objects).
fn estimate_global_shift(prev: &Yuv420Frame, cur: &Yuv420Frame, max_shift: i32) -> (i32, i32) {
    let w = cur.width as usize;
    let h = cur.height as usize;
    let margin = (max_shift as usize) + 16;
    if w <= margin * 2 + 16 || h <= margin * 2 + 16 {
        return (0, 0);
    }

    let mut dxs = Vec::with_capacity(20);
    let mut dys = Vec::with_capacity(20);
    let usable_w = w - margin * 2 - 16;
    let usable_h = h - margin * 2 - 16;

    for gy in 0..4 {
        let by = margin + (gy * usable_h) / 3;
        for gx in 0..5 {
            let bx = margin + (gx * usable_w) / 4;
            let zero_sad = sad_16x16_inbounds(&cur.y, &prev.y, w, bx, by, bx, by);
            let mut best_sad = zero_sad;
            let mut best_dx = 0i32;
            let mut best_dy = 0i32;

            // Coarse 2-pel search followed by ±1 refinement
            let mut dy = -max_shift;
            while dy <= max_shift {
                let mut dx = -max_shift;
                while dx <= max_shift {
                    if dx != 0 || dy != 0 {
                        let px = ((bx as i32) - dx) as usize;
                        let py = ((by as i32) - dy) as usize;
                        let s = sad_16x16_inbounds(&cur.y, &prev.y, w, bx, by, px, py);
                        if s < best_sad {
                            best_sad = s;
                            best_dx = dx;
                            best_dy = dy;
                        }
                    }
                    dx += 2;
                }
                dy += 2;
            }

            let cx = best_dx;
            let cy = best_dy;
            for oy in -1..=1 {
                for ox in -1..=1 {
                    let dx = (cx + ox).clamp(-max_shift, max_shift);
                    let dy = (cy + oy).clamp(-max_shift, max_shift);
                    let px = ((bx as i32) - dx) as usize;
                    let py = ((by as i32) - dy) as usize;
                    let s = sad_16x16_inbounds(&cur.y, &prev.y, w, bx, by, px, py);
                    if s < best_sad {
                        best_sad = s;
                        best_dx = dx;
                        best_dy = dy;
                    }
                }
            }

            // Reject scene cuts / completely mismatched blocks
            if best_sad < 256 * 24 {
                dxs.push(best_dx);
                dys.push(best_dy);
            }
        }
    }

    if dxs.len() < 5 {
        return (0, 0);
    }
    dxs.sort_unstable();
    dys.sort_unstable();
    (dxs[dxs.len() / 2], dys[dys.len() / 2])
}

#[inline]
fn mirror_coord(v: i32, limit: usize) -> usize {
    let lim = limit as i32;
    if v < 0 {
        (-v).min(lim - 1) as usize
    } else if v >= lim {
        (2 * lim - 2 - v).clamp(0, lim - 1) as usize
    } else {
        v as usize
    }
}

fn shift_plane_mirror(src: &[u8], w: usize, h: usize, dx: i32, dy: i32) -> Vec<u8> {
    let mut dst = vec![0u8; w * h];
    for y in 0..h {
        let sy = mirror_coord((y as i32) - dy, h);
        let srow = &src[sy * w..(sy + 1) * w];
        let drow = &mut dst[y * w..(y + 1) * w];
        for x in 0..w {
            let sx = mirror_coord((x as i32) - dx, w);
            drow[x] = srow[sx];
        }
    }
    dst
}

fn shift_frame_mirror(frame: &Yuv420Frame, dx: i32, dy: i32) -> Yuv420Frame {
    let w = frame.width as usize;
    let h = frame.height as usize;
    let cw = w / 2;
    let ch = h / 2;
    let mut out = frame.clone();
    out.y = shift_plane_mirror(&frame.y, w, h, dx, dy);
    out.cb = shift_plane_mirror(&frame.cb, cw, ch, dx / 2, dy / 2);
    out.cr = shift_plane_mirror(&frame.cr, cw, ch, dx / 2, dy / 2);
    out
}

// ============================================================================
// 2. DeSpot-Inspired Single-Frame Impulse Dust / Dropout Cleaner
// ============================================================================

fn despot_plane(cur: &mut [u8], prev: &[u8], next: &[u8], w: usize, h: usize, thr: u8) {
    let nb_tol = (thr / 2).max(4);
    let thr_i = i32::from(thr);
    let mut out = cur.to_vec();

    for y in 1..h.saturating_sub(1) {
        let row = y * w;
        for x in 1..w.saturating_sub(1) {
            let idx = row + x;
            let p = prev[idx];
            let n = next[idx];
            if p.abs_diff(n) > nb_tol {
                continue;
            }
            let c = i32::from(cur[idx]);
            let pi = i32::from(p);
            let ni = i32::from(n);
            let bright_speck = c > pi + thr_i && c > ni + thr_i;
            let dark_speck = c < pi - thr_i && c < ni - thr_i;
            if bright_speck || dark_speck {
                out[idx] = ((u16::from(p) + u16::from(n) + 1) >> 1) as u8;
            }
        }
    }
    cur.copy_from_slice(&out);
}

fn apply_despot(cur: &mut Yuv420Frame, prev: &Yuv420Frame, next: &Yuv420Frame, thr: u8) {
    let w = cur.width as usize;
    let h = cur.height as usize;
    despot_plane(&mut cur.y, &prev.y, &next.y, w, h, thr);
    despot_plane(&mut cur.cb, &prev.cb, &next.cb, w / 2, h / 2, thr.max(6));
    despot_plane(&mut cur.cr, &prev.cr, &next.cr, w / 2, h / 2, thr.max(6));
}

// ============================================================================
// 3. MVTools2 MDegrain1-Inspired Motion-Compensated Temporal Degrainer
// ============================================================================

fn diamond_me_16x16(
    cur_y: &[u8],
    ref_y: &[u8],
    w: usize,
    h: usize,
    bx: usize,
    by: usize,
    radius: i32,
) -> (i32, i32, u32) {
    let mut best_dx = 0i32;
    let mut best_dy = 0i32;
    let mut best_sad = sad_16x16_inbounds(cur_y, ref_y, w, bx, by, bx, by);
    if best_sad < 256 * 2 {
        return (0, 0, best_sad);
    }

    let max_x = (w - 16) as i32;
    let max_y = (h - 16) as i32;

    for step in [4i32, 2, 1] {
        let mut improved = true;
        while improved {
            improved = false;
            let cx = best_dx;
            let cy = best_dy;
            for &(ox, oy) in &[(step, 0), (-step, 0), (0, step), (0, -step)] {
                let dx = cx + ox;
                let dy = cy + oy;
                if dx.abs() > radius || dy.abs() > radius {
                    continue;
                }
                let rx = (bx as i32) + dx;
                let ry = (by as i32) + dy;
                if rx < 0 || ry < 0 || rx > max_x || ry > max_y {
                    continue;
                }
                let s = sad_16x16_inbounds(cur_y, ref_y, w, bx, by, rx as usize, ry as usize);
                if s < best_sad {
                    best_sad = s;
                    best_dx = dx;
                    best_dy = dy;
                    improved = true;
                }
            }
        }
    }
    (best_dx, best_dy, best_sad)
}

#[inline]
fn mdegrain_weight(sad_16x16: u32, th_sad_16x16: u32) -> u32 {
    if sad_16x16 >= th_sad_16x16 {
        return 0;
    }
    // MVTools2 quadratic SAD weighting scaled to 0..=256
    let th = u64::from(th_sad_16x16);
    let s = u64::from(sad_16x16);
    let num = (th * th).saturating_sub(s * s);
    let den = (th * th) + (s * s);
    ((num * 256) / den.max(1)) as u32
}

fn apply_mdegrain1(
    cur: &Yuv420Frame,
    prev: Option<&Yuv420Frame>,
    next: Option<&Yuv420Frame>,
    th_sad: u32,
) -> Yuv420Frame {
    let w = cur.width as usize;
    let h = cur.height as usize;
    let cw = w / 2;
    let ch = h / 2;
    let mut out = cur.clone();
    // Scale AviSynth 8×8 thSAD (e.g. 300) to 16×16 block area (4×)
    let th_sad_16 = th_sad.saturating_mul(4).max(64);
    let mb_w = w / 16;
    let mb_h = h / 16;

    for mby in 0..mb_h {
        let by = mby * 16;
        for mbx in 0..mb_w {
            let bx = mbx * 16;
            let (pbx, pby, wb) = if let Some(p) = prev {
                let (dx, dy, sad) = diamond_me_16x16(&cur.y, &p.y, w, h, bx, by, 8);
                (
                    ((bx as i32) + dx) as usize,
                    ((by as i32) + dy) as usize,
                    mdegrain_weight(sad, th_sad_16),
                )
            } else {
                (bx, by, 0)
            };

            let (nbx, nby, wf) = if let Some(n) = next {
                let (dx, dy, sad) = diamond_me_16x16(&cur.y, &n.y, w, h, bx, by, 8);
                (
                    ((bx as i32) + dx) as usize,
                    ((by as i32) + dy) as usize,
                    mdegrain_weight(sad, th_sad_16),
                )
            } else {
                (bx, by, 0)
            };

            if wb == 0 && wf == 0 {
                continue;
            }
            let wc = 256u32;
            let wsum = wc + wb + wf;
            let half = wsum / 2;

            // Blend 16×16 luma block
            for r in 0..16 {
                let cy_off = (by + r) * w + bx;
                let py_off = (pby + r) * w + pbx;
                let ny_off = (nby + r) * w + nbx;
                for c in 0..16 {
                    let mut acc = wc * u32::from(cur.y[cy_off + c]);
                    if let Some(p) = prev
                        && wb > 0
                    {
                        acc += wb * u32::from(p.y[py_off + c]);
                    }
                    if let Some(n) = next
                        && wf > 0
                    {
                        acc += wf * u32::from(n.y[ny_off + c]);
                    }
                    out.y[cy_off + c] = ((acc + half) / wsum) as u8;
                }
            }

            // Blend 8×8 chroma blocks with half-resolution motion coordinates
            let cbx = bx / 2;
            let cby = by / 2;
            let pcbx = (pbx / 2).min(cw.saturating_sub(8));
            let pcby = (pby / 2).min(ch.saturating_sub(8));
            let ncbx = (nbx / 2).min(cw.saturating_sub(8));
            let ncby = (nby / 2).min(ch.saturating_sub(8));
            for r in 0..8 {
                let cc_off = (cby + r) * cw + cbx;
                let pc_off = (pcby + r) * cw + pcbx;
                let nc_off = (ncby + r) * cw + ncbx;
                for c in 0..8 {
                    let mut acc_b = wc * u32::from(cur.cb[cc_off + c]);
                    let mut acc_r = wc * u32::from(cur.cr[cc_off + c]);
                    if let Some(p) = prev
                        && wb > 0
                    {
                        acc_b += wb * u32::from(p.cb[pc_off + c]);
                        acc_r += wb * u32::from(p.cr[pc_off + c]);
                    }
                    if let Some(n) = next
                        && wf > 0
                    {
                        acc_b += wf * u32::from(n.cb[nc_off + c]);
                        acc_r += wf * u32::from(n.cr[nc_off + c]);
                    }
                    out.cb[cc_off + c] = ((acc_b + half) / wsum) as u8;
                    out.cr[cc_off + c] = ((acc_r + half) / wsum) as u8;
                }
            }
        }
    }
    out
}

// ============================================================================
// 4. LSFmod-Inspired Halo-Free Limited Luma Sharpening
// ============================================================================

fn apply_limited_sharpen(frame: &mut Yuv420Frame, strength: f32, overshoot: u8) {
    let w = frame.width as usize;
    let h = frame.height as usize;
    if w < 3 || h < 3 {
        return;
    }
    let src = frame.y.clone();
    let str_q8 = (strength * 256.0).round() as i32;
    let over = i32::from(overshoot);

    for y in 1..h - 1 {
        let r0 = (y - 1) * w;
        let r1 = y * w;
        let r2 = (y + 1) * w;
        for x in 1..w - 1 {
            let ul = i32::from(src[r0 + x - 1]);
            let u = i32::from(src[r0 + x]);
            let ur = i32::from(src[r0 + x + 1]);
            let l = i32::from(src[r1 + x - 1]);
            let c = i32::from(src[r1 + x]);
            let r = i32::from(src[r1 + x + 1]);
            let dl = i32::from(src[r2 + x - 1]);
            let d = i32::from(src[r2 + x]);
            let dr = i32::from(src[r2 + x + 1]);

            let blur = (4 * c + 2 * (u + d + l + r) + (ul + ur + dl + dr) + 8) >> 4;
            let sharp = c + (((c - blur) * str_q8) >> 8);

            let min_nb = ul
                .min(u)
                .min(ur)
                .min(l)
                .min(c)
                .min(r)
                .min(dl)
                .min(d)
                .min(dr);
            let max_nb = ul
                .max(u)
                .max(ur)
                .max(l)
                .max(c)
                .max(r)
                .max(dl)
                .max(d)
                .max(dr);
            let lo = (min_nb - over).max(0);
            let hi = (max_nb + over).min(255);
            frame.y[r1 + x] = sharp.clamp(lo, hi) as u8;
        }
    }
}

// ============================================================================
// 5. f3kdb / GradFun3-Inspired Gradient Debanding + Subtle Dither Grain
// ============================================================================

#[inline]
fn hash_u32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^ (x >> 16)
}

fn deband_plane(plane: &mut [u8], w: usize, h: usize, thr: u8, range: usize, grain: u8, seed: u32) {
    if w < 4 || h < 4 || range == 0 {
        return;
    }
    let src = plane.to_vec();
    let thr_i = i32::from(thr);
    let grain_i = i32::from(grain);
    let r_mod = range as u32;
    let w_max = (w - 1) as i32;
    let h_max = (h - 1) as i32;

    for y in 0..h {
        let row = y * w;
        let yi = y as i32;
        for x in 0..w {
            let xi = x as i32;
            let hval = hash_u32(((y as u32) << 16) ^ (x as u32) ^ seed);
            let dx = ((hval % r_mod) + 1) as i32;
            let dy = (((hval >> 8) % r_mod) + 1) as i32;

            let p1 = i32::from(
                src[(yi + dy).clamp(0, h_max) as usize * w + (xi + dx).clamp(0, w_max) as usize],
            );
            let p2 = i32::from(
                src[(yi + dy).clamp(0, h_max) as usize * w + (xi - dx).clamp(0, w_max) as usize],
            );
            let p3 = i32::from(
                src[(yi - dy).clamp(0, h_max) as usize * w + (xi + dx).clamp(0, w_max) as usize],
            );
            let p4 = i32::from(
                src[(yi - dy).clamp(0, h_max) as usize * w + (xi - dx).clamp(0, w_max) as usize],
            );
            let c = i32::from(src[row + x]);

            let avg = (p1 + p2 + p3 + p4 + 2) >> 2;
            let max_d = (c - p1)
                .abs()
                .max((c - p2).abs())
                .max((c - p3).abs())
                .max((c - p4).abs());

            if max_d < thr_i && (c - avg).abs() < thr_i {
                let dither = if grain_i > 0 {
                    ((hval >> 16) % ((grain_i as u32) * 2 + 1)) as i32 - grain_i
                } else {
                    0
                };
                plane[row + x] = (avg + dither).clamp(0, 255) as u8;
            }
        }
    }
}

fn apply_deband(frame: &mut Yuv420Frame, thr: u8, range: usize, grain: u8, frame_idx: usize) {
    let w = frame.width as usize;
    let h = frame.height as usize;
    let seed = (frame_idx as u32).wrapping_mul(0x9e37_79b9);
    deband_plane(&mut frame.y, w, h, thr, range, grain, seed);
    let c_range = (range / 2).max(2);
    let c_thr = (thr / 2).max(2);
    deband_plane(
        &mut frame.cb,
        w / 2,
        h / 2,
        c_thr,
        c_range,
        grain / 2,
        seed ^ 0x55aa_55aa,
    );
    deband_plane(
        &mut frame.cr,
        w / 2,
        h / 2,
        c_thr,
        c_range,
        grain / 2,
        seed ^ 0xaa55_aa55,
    );
}

// ============================================================================
// 6. Levels / Tweak / Broadcast Limiter / ChromaShift
// ============================================================================

fn build_levels_luts(cfg: &FilterConfig) -> ([u8; 256], [u8; 256]) {
    let mut y_lut = [0u8; 256];
    let mut c_lut = [0u8; 256];
    let inv_gamma = 1.0 / f64::from(cfg.gamma.max(0.1));
    let contrast = f64::from(cfg.contrast);
    let bright = f64::from(cfg.brightness);
    let sat = f64::from(cfg.saturation);

    for i in 0..256 {
        // Y: apply gamma only inside studio range [16..235] so super-blacks/super-whites pass through
        // untouched unless `broadcast_limiter` is explicitly enabled.
        let y_in = f64::from(i as u32);
        let gam = if (cfg.gamma - 1.0).abs() > 0.001 && (16.0..=235.0).contains(&y_in) {
            let norm = (y_in - 16.0) / 219.0;
            norm.powf(inv_gamma) * 219.0 + 16.0
        } else {
            y_in
        };
        let mut yv = (gam - 126.0) * contrast + 126.0 + bright;
        if cfg.broadcast_limiter {
            yv = yv.clamp(16.0, 235.0);
        } else {
            yv = yv.clamp(0.0, 255.0);
        }
        y_lut[i] = yv.round() as u8;

        // Cb/Cr: saturation scaling around neutral 128
        let mut cv = (f64::from(i as u32) - 128.0) * sat + 128.0;
        if cfg.broadcast_limiter {
            cv = cv.clamp(16.0, 240.0);
        } else {
            cv = cv.clamp(0.0, 255.0);
        }
        c_lut[i] = cv.round() as u8;
    }
    (y_lut, c_lut)
}

fn apply_chroma_shift(frame: &mut Yuv420Frame, dx: i32, dy: i32) {
    let cw = (frame.width / 2) as usize;
    let ch = (frame.height / 2) as usize;
    frame.cb = shift_plane_mirror(&frame.cb, cw, ch, dx, dy);
    frame.cr = shift_plane_mirror(&frame.cr, cw, ch, dx, dy);
}

#[cfg(test)]
mod tests {
    use super::*;

    struct VecSource {
        frames: Vec<Yuv420Frame>,
        pos: usize,
    }
    impl FrameSource for VecSource {
        fn width(&self) -> u32 {
            self.frames[0].width
        }
        fn height(&self) -> u32 {
            self.frames[0].height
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

    fn make_pattern_frame(w: u32, h: u32) -> Yuv420Frame {
        let mut f = Yuv420Frame::new_blank(w, h);
        for y in 0..h as usize {
            for x in 0..w as usize {
                f.y[y * w as usize + x] = (40 + ((x * 2 + y) % 160)) as u8;
            }
        }
        f
    }

    #[test]
    fn despot_removes_single_frame_bright_and_dark_specks() {
        let base = make_pattern_frame(64, 64);
        let mut mid = base.clone();
        mid.y[32 * 64 + 32] = 245; // bright dust speck
        mid.y[20 * 64 + 20] = 16; // dark dropout
        let expected_a = base.y[32 * 64 + 32];
        let expected_b = base.y[20 * 64 + 20];

        let cfg = FilterConfig {
            despot_enabled: true,
            despot_threshold: 18,
            ..FilterConfig::default()
        };
        let mut src = FilteredFrameSource::new(
            VecSource {
                frames: vec![base.clone(), mid, base],
                pos: 0,
            },
            cfg,
        );
        let _f0 = src.next_frame().unwrap().unwrap();
        let f1 = src.next_frame().unwrap().unwrap();
        assert_eq!(f1.y[32 * 64 + 32], expected_a);
        assert_eq!(f1.y[20 * 64 + 20], expected_b);
    }

    #[test]
    fn mdegrain_reduces_temporal_grain_and_preserves_rewind() {
        let base = make_pattern_frame(64, 64);
        let mut f0 = base.clone();
        let mut f1 = base.clone();
        let mut f2 = base.clone();
        for i in 0..f1.y.len() {
            let n0 = ((hash_u32(i as u32 ^ 0x1111) % 9) as i32) - 4;
            let n1 = ((hash_u32(i as u32 ^ 0x2222) % 9) as i32) - 4;
            let n2 = ((hash_u32(i as u32 ^ 0x3333) % 9) as i32) - 4;
            f0.y[i] = (i32::from(base.y[i]) + n0).clamp(16, 235) as u8;
            f1.y[i] = (i32::from(base.y[i]) + n1).clamp(16, 235) as u8;
            f2.y[i] = (i32::from(base.y[i]) + n2).clamp(16, 235) as u8;
        }
        let cfg = FilterConfig {
            degrain_enabled: true,
            degrain_th_sad: 500,
            ..FilterConfig::default()
        };
        let mut src = FilteredFrameSource::new(
            VecSource {
                frames: vec![f0, f1.clone(), f2],
                pos: 0,
            },
            cfg,
        );
        let _ = src.next_frame().unwrap().unwrap();
        let cleaned = src.next_frame().unwrap().unwrap();
        let raw_err: u64 =
            f1.y.iter()
                .zip(&base.y)
                .map(|(&a, &b)| u64::from(a.abs_diff(b)))
                .sum();
        let clean_err: u64 = cleaned
            .y
            .iter()
            .zip(&base.y)
            .map(|(&a, &b)| u64::from(a.abs_diff(b)))
            .sum();
        assert!(
            clean_err * 10 < raw_err * 7,
            "MDegrain should cut grain error >30% (raw={raw_err}, clean={clean_err})"
        );

        // Verify 2-pass rewind produces identical output
        src.rewind().unwrap();
        let _ = src.next_frame().unwrap().unwrap();
        let cleaned_pass2 = src.next_frame().unwrap().unwrap();
        assert_eq!(cleaned.y, cleaned_pass2.y);
    }

    #[test]
    fn limited_sharpen_never_creates_halos_beyond_overshoot() {
        let mut f = Yuv420Frame::new_blank(32, 32);
        for y in 0..32 {
            for x in 0..32 {
                f.y[y * 32 + x] = if x < 16 { 40 } else { 200 };
            }
        }
        apply_limited_sharpen(&mut f, 1.5, 0);
        for &px in &f.y {
            assert!(
                (40..=200).contains(&px),
                "LSF with overshoot=0 must not halo: got {px}"
            );
        }
    }

    #[test]
    fn broadcast_limiter_and_deband_work_cleanly() {
        let mut f = Yuv420Frame::new_blank(64, 64);
        f.y[0] = 0;
        f.y[1] = 255;
        f.cb[0] = 0;
        f.cr[0] = 255;
        let cfg = FilterConfig {
            deband_enabled: true,
            broadcast_limiter: true,
            ..FilterConfig::default()
        };
        let mut src = FilteredFrameSource::new(
            VecSource {
                frames: vec![f],
                pos: 0,
            },
            cfg,
        );
        let out = src.next_frame().unwrap().unwrap();
        assert!(out.y.iter().all(|&v| (16..=235).contains(&v)));
        assert!(out.cb.iter().all(|&v| (16..=240).contains(&v)));
        assert!(out.cr.iter().all(|&v| (16..=240).contains(&v)));
    }
}
