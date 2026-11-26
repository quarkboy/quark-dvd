//! Full ISO/IEC 13818-2 MP@ML software MPEG-2 video decoder (I, P, and B pictures).
//!
//! Supports frame & field prediction, half-pel bilinear motion compensation, skipped
//! macroblocks, custom intra & non-intra quantization matrices, Table B.14 & B.15 VLC,
//! linear & non-linear `q_scale`, zig-zag & alternate scan, and display-order frame reordering.

#![allow(
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::needless_range_loop
)]

use crate::bitstream::BitReaderBe;
use crate::dct::{idct_8x8_intra, idct_8x8_signed};
use crate::tables::{
    AcToken, DEFAULT_INTRA_QM, DEFAULT_NON_INTRA_QM, MbType, SCAN_ALTERNATE, SCAN_ZIGZAG,
    decode_ac_b14, decode_ac_b15, decode_cbp, decode_dc_size_chrom, decode_dc_size_lum,
    decode_mb_addr_inc, decode_mb_type, decode_motion_code, quant_scale,
};
use crate::{Mpeg2Error, Mpeg2Result, Yuv420Frame};

/// Extracts MPEG-2 video elementary stream (`0xE0`) from a `.VOB` stream,
/// or returns a copy of the input slice if already an elementary `.m2v`/`.m1v` stream.
pub fn extract_video_es_if_vob(data: &[u8]) -> Vec<u8> {
    if data.len() >= 4 && &data[0..4] == b"\x00\x00\x01\xBA" {
        let mut es = Vec::new();
        for sector in data.chunks(2048) {
            if sector.len() < 20 || &sector[0..4] != b"\x00\x00\x01\xBA" {
                continue;
            }
            let stuffing = usize::from(sector[13] & 0x07);
            let mut pos = 14 + stuffing;
            while pos + 6 <= sector.len() {
                if &sector[pos..pos + 3] != b"\x00\x00\x01" {
                    break;
                }
                let stream_id = sector[pos + 3];
                let pes_len = usize::from(u16::from_be_bytes([sector[pos + 4], sector[pos + 5]]));
                let pes_end = (pos + 6 + pes_len).min(sector.len());
                if stream_id == 0xE0 && pos + 9 <= pes_end {
                    let hdr_len = usize::from(sector[pos + 8]);
                    let pay_start = pos + 9 + hdr_len;
                    if pay_start < pes_end {
                        es.extend_from_slice(&sector[pay_start..pes_end]);
                    }
                }
                if pes_len == 0 {
                    break;
                }
                pos = pes_end;
            }
        }
        es
    } else {
        data.to_vec()
    }
}

/// Stateful ISO/IEC 13818-2 MP@ML MPEG-2 video decoder.
#[derive(Debug, Clone)]
pub struct Mpeg2Decoder {
    width: usize,
    height: usize,
    is_mpeg2: bool,
    frame_rate: (u32, u32),
    aspect_code: u8,
    progressive: bool,
    intra_qm: [u8; 64],
    non_intra_qm: [u8; 64],
    /// Older anchor frame (forward reference for P and B pictures).
    fwd_ref: Option<Yuv420Frame>,
    /// Newer anchor frame (backward reference for B pictures, next forward reference for P).
    bwd_ref: Option<Yuv420Frame>,
}

impl Default for Mpeg2Decoder {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, Copy)]
struct PicParams {
    temporal_ref: u16,
    pic_type: u8,
    f_code: [[u8; 2]; 2],
    intra_dc_precision: u8,
    picture_structure: u8,
    top_field_first: bool,
    frame_pred_frame_dct: bool,
    concealment_mvs: bool,
    q_scale_type: bool,
    intra_vlc_format: bool,
    alternate_scan: bool,
    repeat_first_field: bool,
}

impl Default for PicParams {
    fn default() -> Self {
        Self {
            temporal_ref: 0,
            pic_type: 1,
            f_code: [[15, 15], [15, 15]],
            intra_dc_precision: 0,
            picture_structure: 3,
            top_field_first: true,
            frame_pred_frame_dct: true,
            concealment_mvs: false,
            q_scale_type: false,
            intra_vlc_format: false,
            alternate_scan: false,
            repeat_first_field: false,
        }
    }
}

impl Mpeg2Decoder {
    pub fn new() -> Self {
        Self {
            width: 0,
            height: 0,
            is_mpeg2: false,
            frame_rate: (0, 1),
            aspect_code: 0,
            progressive: true,
            intra_qm: DEFAULT_INTRA_QM,
            non_intra_qm: DEFAULT_NON_INTRA_QM,
            fwd_ref: None,
            bwd_ref: None,
        }
    }

    /// Decodes all pictures (I, P, and B) from an MPEG-1/2 elementary stream or `.VOB`
    /// and returns them in exact **display order**.
    pub fn decode_all(&mut self, data: &[u8]) -> Mpeg2Result<Vec<Yuv420Frame>> {
        self.decode_up_to(data, usize::MAX)
    }

    /// Decodes up to `max_frames` pictures in display order.
    pub fn decode_up_to(
        &mut self,
        data: &[u8],
        max_frames: usize,
    ) -> Mpeg2Result<Vec<Yuv420Frame>> {
        let es = extract_video_es_if_vob(data);
        let start_codes = find_start_codes(&es);
        let mut output = Vec::new();
        let mut sc_idx = 0usize;

        while sc_idx < start_codes.len() && output.len() < max_frames {
            let (pos, code) = start_codes[sc_idx];
            let next_pos = start_codes.get(sc_idx + 1).map_or(es.len(), |&(p, _)| p);
            let payload = &es[pos + 4..next_pos];

            match code {
                0xB3 if payload.len() >= 8 => {
                    self.parse_sequence_header(payload);
                    sc_idx += 1;
                }
                0xB5 if !payload.is_empty() => {
                    self.parse_sequence_or_quant_ext(payload);
                    sc_idx += 1;
                }
                0x00 if payload.len() >= 4 => {
                    let mut params = parse_picture_header(payload);
                    let mut cur = sc_idx + 1;
                    // Consume any picture coding / quant matrix extensions before slices
                    let slice_start = loop {
                        if cur >= start_codes.len() {
                            break cur;
                        }
                        let (epos, ecode) = start_codes[cur];
                        let enext = start_codes.get(cur + 1).map_or(es.len(), |&(p, _)| p);
                        let epay = &es[epos + 4..enext];
                        if ecode == 0xB5 && !epay.is_empty() {
                            let ext_id = epay[0] >> 4;
                            if ext_id == 8 && epay.len() >= 5 {
                                parse_picture_coding_ext(epay, &mut params);
                            } else if ext_id == 3 {
                                self.parse_sequence_or_quant_ext(epay);
                            }
                            cur += 1;
                        } else if ecode == 0xB2 {
                            // User data
                            cur += 1;
                        } else {
                            break cur;
                        }
                    };

                    // Collect all slices belonging to this picture
                    let mut slice_end = slice_start;
                    while slice_end < start_codes.len() {
                        let (_, sc) = start_codes[slice_end];
                        if (0x01..=0xAF).contains(&sc) {
                            slice_end += 1;
                        } else {
                            break;
                        }
                    }

                    if self.width > 0 && self.height > 0 && slice_end > slice_start {
                        // Before decoding an I or P anchor, rotate `bwd_ref` -> `fwd_ref` and emit it in display order
                        if (params.pic_type == 1 || params.pic_type == 2)
                            && let Some(old_bwd) = self.bwd_ref.take()
                        {
                            output.push(old_bwd.clone());
                            self.fwd_ref = Some(old_bwd);
                        }

                        let pic_end = start_codes.get(slice_end).map_or(es.len(), |&(p, _)| p);
                        let frame = self.decode_picture(
                            &es,
                            &start_codes[slice_start..slice_end],
                            pic_end,
                            params,
                        )?;

                        if params.pic_type == 1 || params.pic_type == 2 {
                            self.bwd_ref = Some(frame);
                        } else {
                            // B-frame is immediately in display order!
                            output.push(frame);
                        }
                    }
                    sc_idx = slice_end;
                }
                _ => {
                    sc_idx += 1;
                }
            }
        }

        // Flush final anchor frame in display order
        if output.len() < max_frames
            && let Some(f) = self.bwd_ref.take()
        {
            output.push(f);
        }

        Ok(output)
    }

    /// Fast random-access decode of the `target_iframe_index`-th (0-based) I-frame only.
    pub fn decode_iframe(data: &[u8], target_iframe_index: usize) -> Mpeg2Result<Yuv420Frame> {
        let es = extract_video_es_if_vob(data);
        let start_codes = find_start_codes(&es);
        let mut dec = Self::new();
        let mut iframes_seen = 0usize;
        let mut sc_idx = 0usize;

        while sc_idx < start_codes.len() {
            let (pos, code) = start_codes[sc_idx];
            let next_pos = start_codes.get(sc_idx + 1).map_or(es.len(), |&(p, _)| p);
            let payload = &es[pos + 4..next_pos];

            match code {
                0xB3 if payload.len() >= 8 => {
                    dec.parse_sequence_header(payload);
                    sc_idx += 1;
                }
                0xB5 if !payload.is_empty() => {
                    dec.parse_sequence_or_quant_ext(payload);
                    sc_idx += 1;
                }
                0x00 if payload.len() >= 4 => {
                    let mut params = parse_picture_header(payload);
                    let mut cur = sc_idx + 1;
                    let slice_start = loop {
                        if cur >= start_codes.len() {
                            break cur;
                        }
                        let (epos, ecode) = start_codes[cur];
                        let enext = start_codes.get(cur + 1).map_or(es.len(), |&(p, _)| p);
                        let epay = &es[epos + 4..enext];
                        if ecode == 0xB5 && !epay.is_empty() {
                            let ext_id = epay[0] >> 4;
                            if ext_id == 8 && epay.len() >= 5 {
                                parse_picture_coding_ext(epay, &mut params);
                            } else if ext_id == 3 {
                                dec.parse_sequence_or_quant_ext(epay);
                            }
                            cur += 1;
                        } else if ecode == 0xB2 {
                            cur += 1;
                        } else {
                            break cur;
                        }
                    };
                    let mut slice_end = slice_start;
                    while slice_end < start_codes.len() {
                        let (_, sc) = start_codes[slice_end];
                        if (0x01..=0xAF).contains(&sc) {
                            slice_end += 1;
                        } else {
                            break;
                        }
                    }

                    if params.pic_type == 1 {
                        if iframes_seen == target_iframe_index {
                            let pic_end = start_codes.get(slice_end).map_or(es.len(), |&(p, _)| p);
                            return dec.decode_picture(
                                &es,
                                &start_codes[slice_start..slice_end],
                                pic_end,
                                params,
                            );
                        }
                        iframes_seen += 1;
                    }
                    sc_idx = slice_end;
                }
                _ => sc_idx += 1,
            }
        }

        Err(Mpeg2Error::InvalidBitstream(format!(
            "I-frame #{target_iframe_index} not found (saw {iframes_seen})"
        )))
    }

    /// Frame rate, sample aspect, and progressive-sequence flag from the MPEG headers.
    pub fn display_format(&self) -> ((u32, u32), (u32, u32), bool) {
        // MPEG-1 encodes pixel height/width directly (ISO/IEC 11172-2 Table 2-3).
        const MPEG1_ASPECT: [u32; 16] = [
            0, 10000, 6735, 7031, 7615, 8055, 8437, 8935, 9157, 9815, 10255, 10695, 10950, 11575,
            12015, 0,
        ];
        let (n, d) = if self.is_mpeg2 {
            match self.aspect_code {
                1 => (1, 1),
                2 => (4 * self.height as u32, 3 * self.width as u32),
                3 => (16 * self.height as u32, 9 * self.width as u32),
                4 => (221 * self.height as u32, 100 * self.width as u32),
                _ => (0, 0),
            }
        } else {
            let value = MPEG1_ASPECT[usize::from(self.aspect_code)];
            if value == 0 { (0, 0) } else { (10_000, value) }
        };
        let (mut a, mut b) = (n, d);
        while b != 0 {
            (a, b) = (b, a % b);
        }
        (
            self.frame_rate,
            (n / a.max(1), d / a.max(1)),
            self.progressive,
        )
    }

    fn parse_sequence_header(&mut self, payload: &[u8]) {
        self.width = (usize::from(payload[0]) << 4) | usize::from(payload[1] >> 4);
        self.height = (usize::from(payload[1] & 0x0F) << 8) | usize::from(payload[2]);
        self.is_mpeg2 = false;
        self.progressive = true;
        self.aspect_code = payload[3] >> 4;
        self.frame_rate = match payload[3] & 15 {
            1 => (24_000, 1001),
            2 => (24, 1),
            3 => (25, 1),
            4 => (30_000, 1001),
            5 => (30, 1),
            6 => (50, 1),
            7 => (60_000, 1001),
            8 => (60, 1),
            _ => (0, 1),
        };
        let mut br = BitReaderBe::new(&payload[7..]);
        br.skip_bits(6); // lower 5 bits of vbv_buffer_size_value + constrained_parameters_flag
        if br.read_bit() {
            for z in 0..64 {
                self.intra_qm[SCAN_ZIGZAG[z]] = br.read_bits(8) as u8;
            }
        } else {
            self.intra_qm = DEFAULT_INTRA_QM;
        }
        if br.read_bit() {
            for z in 0..64 {
                self.non_intra_qm[SCAN_ZIGZAG[z]] = br.read_bits(8) as u8;
            }
        } else {
            self.non_intra_qm = DEFAULT_NON_INTRA_QM;
        }
    }

    fn parse_sequence_or_quant_ext(&mut self, payload: &[u8]) {
        let ext_id = payload[0] >> 4;
        if ext_id == 1 && payload.len() >= 6 {
            self.is_mpeg2 = true;
            self.progressive = payload[1] & 8 != 0;
            self.frame_rate.0 *= 1 + u32::from((payload[5] >> 5) & 3);
            self.frame_rate.1 *= 1 + u32::from(payload[5] & 31);
            let w_ext =
                ((usize::from(payload[1] & 0x01) << 1) | usize::from(payload[2] >> 7)) << 12;
            let h_ext = usize::from((payload[2] >> 5) & 0x03) << 12;
            self.width = (self.width & 0x0FFF) | w_ext;
            self.height = (self.height & 0x0FFF) | h_ext;
        } else if ext_id == 3 && payload.len() >= 2 {
            let mut br = BitReaderBe::new(payload);
            br.skip_bits(4);
            if br.read_bit() {
                for z in 0..64 {
                    self.intra_qm[SCAN_ZIGZAG[z]] = br.read_bits(8) as u8;
                }
            }
            if br.read_bit() {
                for z in 0..64 {
                    self.non_intra_qm[SCAN_ZIGZAG[z]] = br.read_bits(8) as u8;
                }
            }
        }
    }

    fn decode_picture(
        &self,
        es: &[u8],
        slices: &[(usize, u8)],
        pic_end: usize,
        params: PicParams,
    ) -> Mpeg2Result<Yuv420Frame> {
        let w = self.width;
        let h = self.height;
        if w == 0 || h == 0 || w > 1920 || h > 1088 {
            return Err(Mpeg2Error::InvalidBitstream(format!(
                "invalid MPEG-2 dimensions {w}x{h}"
            )));
        }

        let mb_w = w.div_ceil(16);
        let mb_h = h.div_ceil(16);
        let y_stride = mb_w * 16;
        let c_stride = mb_w * 8;
        let mut y_plane = vec![16u8; y_stride * mb_h * 16];
        let mut cb_plane = vec![128u8; c_stride * mb_h * 8];
        let mut cr_plane = vec![128u8; c_stride * mb_h * 8];

        let dc_reset = 128i32 << params.intra_dc_precision;
        let scan = if params.alternate_scan {
            &SCAN_ALTERNATE
        } else {
            &SCAN_ZIGZAG
        };

        // For P-pictures, forward reference is `bwd_ref` (which was just rotated into `fwd_ref` if a previous anchor existed,
        // or sits in `bwd_ref` for the very first P-frame right after the first I-frame!).
        let fwd_ref = if params.pic_type == 2 {
            self.fwd_ref.as_ref().or(self.bwd_ref.as_ref())
        } else {
            self.fwd_ref.as_ref()
        };
        let bwd_ref = self.bwd_ref.as_ref();

        for (s_i, &(pos, code)) in slices.iter().enumerate() {
            let slice_row = usize::from(code - 1);
            if slice_row >= mb_h {
                continue;
            }
            let next_pos = slices.get(s_i + 1).map_or(pic_end, |&(p, _)| p);
            let slice_end = next_pos.min(pic_end);
            if pos + 4 >= slice_end {
                continue;
            }
            let slice_data = &es[pos + 4..slice_end];
            let mut br = BitReaderBe::new(slice_data);

            let q_code = br.read_bits(5) as usize;
            let mut q_scale = quant_scale(q_code, params.q_scale_type, self.is_mpeg2);

            // Optional extra_bit_slice
            while br.read_bit() {
                let _ = br.read_bits(8);
                if br.eof() {
                    break;
                }
            }

            let mut dc_pred = [dc_reset; 3];
            // PMV[r][s][t]: r=0..2 (vector 0/1), s=0=fwd/1=bwd, t=0=dx/1=dy (in half-pel units)
            let mut pmv = [[[0i32; 2]; 2]; 2];
            let mut last_b_mb_type = MbType {
                motion_forward: true,
                ..MbType::default()
            };
            let mut mb_col: isize = -1;

            while !br.eof() && br.peek_bits(23) != 0 {
                let Some(inc) = decode_mb_addr_inc(&mut br) else {
                    break;
                };

                // Handle skipped macroblocks (inc > 1)
                if inc > 1 && mb_col >= 0 {
                    dc_pred = [dc_reset; 3];
                    if params.pic_type == 2 {
                        // P-picture skipped MB: zero forward MV copy, reset PMV to 0
                        pmv = [[[0i32; 2]; 2]; 2];
                        for skip_i in 1..inc {
                            let sc = (mb_col as usize) + skip_i;
                            if sc >= mb_w {
                                break;
                            }
                            if let Some(rf) = fwd_ref {
                                mc_copy_frame_mb(
                                    rf,
                                    sc * 16,
                                    slice_row * 16,
                                    0,
                                    0,
                                    &mut y_plane,
                                    &mut cb_plane,
                                    &mut cr_plane,
                                    y_stride,
                                    c_stride,
                                );
                            }
                        }
                    } else if params.pic_type == 3 {
                        // B-picture skipped MB: reuse previous B MB's direction & PMV[0]
                        for skip_i in 1..inc {
                            let sc = (mb_col as usize) + skip_i;
                            if sc >= mb_w {
                                break;
                            }
                            let (py, pcb, pcr) = predict_frame_mb(
                                fwd_ref,
                                bwd_ref,
                                sc * 16,
                                slice_row * 16,
                                last_b_mb_type.motion_forward,
                                last_b_mb_type.motion_backward,
                                pmv[0][0],
                                pmv[0][1],
                            );
                            store_mb_planes(
                                sc * 16,
                                slice_row * 16,
                                &py,
                                &pcb,
                                &pcr,
                                &mut y_plane,
                                &mut cb_plane,
                                &mut cr_plane,
                                y_stride,
                                c_stride,
                            );
                        }
                    }
                }

                mb_col += inc as isize;
                if mb_col < 0 || (mb_col as usize) >= mb_w {
                    break;
                }
                let mx = (mb_col as usize) * 16;
                let my = slice_row * 16;

                let Some(mb_type) = decode_mb_type(&mut br, params.pic_type) else {
                    break;
                };

                // Frame motion type (2 bits) if MPEG-2 frame picture & !frame_pred_frame_dct & has motion
                let frame_motion_type = if self.is_mpeg2
                    && params.picture_structure == 3
                    && !params.frame_pred_frame_dct
                    && (mb_type.motion_forward || mb_type.motion_backward)
                {
                    br.read_bits(2) as u8
                } else {
                    2 // Frame-based prediction
                };

                // DCT type (1 bit) if MPEG-2 frame picture & !frame_pred_frame_dct & (intra || pattern)
                let field_dct = if self.is_mpeg2
                    && params.picture_structure == 3
                    && !params.frame_pred_frame_dct
                    && (mb_type.intra || mb_type.pattern)
                {
                    br.read_bit()
                } else {
                    false
                };

                if mb_type.quant {
                    let qc = br.read_bits(5) as usize;
                    q_scale = quant_scale(qc, params.q_scale_type, self.is_mpeg2);
                }

                // Motion vectors
                let mut mv_field_sel = [[0u8; 2]; 2];
                if mb_type.intra {
                    if params.concealment_mvs {
                        let _ = decode_mv(&mut br, &mut pmv[0][0], params.f_code[0], false);
                        let _ = br.read_bit(); // marker bit
                        pmv[1][0] = pmv[0][0];
                    } else {
                        pmv = [[[0i32; 2]; 2]; 2];
                    }
                } else {
                    dc_pred = [dc_reset; 3];
                    if params.pic_type == 2 && !mb_type.motion_forward {
                        // P-picture non-intra without forward MV -> zero MV, reset PMV
                        pmv = [[[0i32; 2]; 2]; 2];
                    } else if frame_motion_type == 2 {
                        // Frame-based (1 MV per direction)
                        if mb_type.motion_forward {
                            if !decode_mv(&mut br, &mut pmv[0][0], params.f_code[0], false) {
                                break;
                            }
                            pmv[1][0] = pmv[0][0];
                        }
                        if mb_type.motion_backward {
                            if !decode_mv(&mut br, &mut pmv[0][1], params.f_code[1], false) {
                                break;
                            }
                            pmv[1][1] = pmv[0][1];
                        }
                    } else if frame_motion_type == 1 {
                        // ISO/IEC 13818-2 §6.2.5.1: motion_vectors(0) [fwd 0, fwd 1] precedes motion_vectors(1) [bwd 0, bwd 1]
                        if mb_type.motion_forward {
                            mv_field_sel[0][0] = u8::from(br.read_bit());
                            if !decode_mv(&mut br, &mut pmv[0][0], params.f_code[0], true) {
                                break;
                            }
                            mv_field_sel[1][0] = u8::from(br.read_bit());
                            if !decode_mv(&mut br, &mut pmv[1][0], params.f_code[0], true) {
                                break;
                            }
                        }
                        if mb_type.motion_backward {
                            mv_field_sel[0][1] = u8::from(br.read_bit());
                            if !decode_mv(&mut br, &mut pmv[0][1], params.f_code[1], true) {
                                break;
                            }
                            mv_field_sel[1][1] = u8::from(br.read_bit());
                            if !decode_mv(&mut br, &mut pmv[1][1], params.f_code[1], true) {
                                break;
                            }
                        }
                    } else if frame_motion_type == 3 {
                        // Dual-prime (P-picture only): 1 MV + 2 dmvector codes
                        if mb_type.motion_forward {
                            if !decode_mv(&mut br, &mut pmv[0][0], params.f_code[0], true) {
                                break;
                            }
                            let _ = decode_dmvector(&mut br);
                            let _ = decode_dmvector(&mut br);
                            pmv[1][0] = pmv[0][0];
                        }
                    }
                    if params.pic_type == 3 {
                        last_b_mb_type = mb_type;
                    }
                }

                // Coded Block Pattern (CBP)
                let cbp = if mb_type.intra {
                    0x3F
                } else if mb_type.pattern {
                    let Some(c) = decode_cbp(&mut br) else {
                        break;
                    };
                    c
                } else {
                    0
                };

                // Decode blocks & reconstruct macroblock
                if mb_type.intra {
                    let mut blocks = [[0u8; 64]; 6];
                    let mut ok = true;
                    for blk_idx in 0..6usize {
                        let cc = match blk_idx.cmp(&4) {
                            std::cmp::Ordering::Less => 0,
                            std::cmp::Ordering::Equal => 1,
                            std::cmp::Ordering::Greater => 2,
                        };
                        let Some(coeffs) = decode_intra_block(
                            &mut br,
                            cc,
                            &mut dc_pred,
                            params,
                            self.is_mpeg2,
                            &self.intra_qm,
                            scan,
                            q_scale,
                        ) else {
                            ok = false;
                            break;
                        };
                        blocks[blk_idx] = idct_8x8_intra(&coeffs);
                    }
                    if !ok {
                        break;
                    }
                    place_intra_blocks(
                        mx,
                        my,
                        field_dct,
                        &blocks,
                        &mut y_plane,
                        &mut cb_plane,
                        &mut cr_plane,
                        y_stride,
                        c_stride,
                    );
                } else {
                    // Inter prediction (Frame or Field MC)
                    let (mut pred_y, mut pred_cb, mut pred_cr) = if frame_motion_type == 1 {
                        predict_field_mb(
                            fwd_ref,
                            bwd_ref,
                            mx,
                            my,
                            mb_type.motion_forward || params.pic_type == 2,
                            mb_type.motion_backward,
                            pmv,
                            mv_field_sel,
                        )
                    } else {
                        predict_frame_mb(
                            fwd_ref,
                            bwd_ref,
                            mx,
                            my,
                            mb_type.motion_forward || params.pic_type == 2,
                            mb_type.motion_backward,
                            pmv[0][0],
                            pmv[0][1],
                        )
                    };

                    // Add non-intra IDCT residuals for coded blocks
                    let mut ok = true;
                    for blk_idx in 0..6usize {
                        if (cbp & (1 << (5 - blk_idx))) == 0 {
                            continue;
                        }
                        let Some(coeffs) = decode_non_intra_block(
                            &mut br,
                            self.is_mpeg2,
                            &self.non_intra_qm,
                            scan,
                            q_scale,
                        ) else {
                            ok = false;
                            break;
                        };
                        let res = idct_8x8_signed(&coeffs);
                        add_residual_to_pred(
                            blk_idx,
                            field_dct,
                            &res,
                            &mut pred_y,
                            &mut pred_cb,
                            &mut pred_cr,
                        );
                    }
                    if !ok {
                        break;
                    }
                    store_mb_planes(
                        mx,
                        my,
                        &pred_y,
                        &pred_cb,
                        &pred_cr,
                        &mut y_plane,
                        &mut cb_plane,
                        &mut cr_plane,
                        y_stride,
                        c_stride,
                    );
                }
            }
        }

        // Crop padded macroblock planes to exact `width x height`
        let cw = w / 2;
        let ch = h / 2;
        let mut y_out = vec![0u8; w * h];
        for row in 0..h {
            y_out[row * w..(row + 1) * w]
                .copy_from_slice(&y_plane[row * y_stride..row * y_stride + w]);
        }
        let mut cb_out = vec![0u8; cw * ch];
        let mut cr_out = vec![0u8; cw * ch];
        for row in 0..ch {
            cb_out[row * cw..(row + 1) * cw]
                .copy_from_slice(&cb_plane[row * c_stride..row * c_stride + cw]);
            cr_out[row * cw..(row + 1) * cw]
                .copy_from_slice(&cr_plane[row * c_stride..row * c_stride + cw]);
        }

        Ok(Yuv420Frame {
            width: w as u32,
            height: h as u32,
            y: y_out,
            cb: cb_out,
            cr: cr_out,
            temporal_ref: params.temporal_ref,
            picture_type: params.pic_type,
            top_field_first: params.top_field_first,
            repeat_first_field: params.repeat_first_field,
        })
    }
}

fn find_start_codes(es: &[u8]) -> Vec<(usize, u8)> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + 3 < es.len() {
        if es[i] == 0 && es[i + 1] == 0 && es[i + 2] == 1 {
            out.push((i, es[i + 3]));
            i += 4;
        } else {
            i += 1;
        }
    }
    out
}

fn parse_picture_header(payload: &[u8]) -> PicParams {
    let temporal_ref = (u16::from(payload[0]) << 2) | u16::from(payload[1] >> 6);
    let pic_type = (payload[1] >> 3) & 0x07;
    PicParams {
        temporal_ref,
        pic_type,
        ..PicParams::default()
    }
}

fn parse_picture_coding_ext(payload: &[u8], p: &mut PicParams) {
    p.f_code[0][0] = payload[0] & 0x0F;
    p.f_code[0][1] = payload[1] >> 4;
    p.f_code[1][0] = payload[1] & 0x0F;
    p.f_code[1][1] = payload[2] >> 4;
    p.intra_dc_precision = (payload[2] >> 2) & 0x03;
    p.picture_structure = payload[2] & 0x03;
    p.top_field_first = ((payload[3] >> 7) & 1) != 0;
    p.frame_pred_frame_dct = ((payload[3] >> 6) & 1) != 0;
    p.concealment_mvs = ((payload[3] >> 5) & 1) != 0;
    p.q_scale_type = ((payload[3] >> 4) & 1) != 0;
    p.intra_vlc_format = ((payload[3] >> 3) & 1) != 0;
    p.alternate_scan = ((payload[3] >> 2) & 1) != 0;
    p.repeat_first_field = ((payload[3] >> 1) & 1) != 0;
}

/// Decodes one 2D motion vector `(dx, dy)` in half-pel units and updates `pmv`.
fn decode_mv(br: &mut BitReaderBe<'_>, pmv: &mut [i32; 2], f_code: [u8; 2], scale_y: bool) -> bool {
    for comp in 0..2usize {
        let Some(mcode) = decode_motion_code(br) else {
            return false;
        };
        let fc = f_code[comp].clamp(1, 9);
        let r_size = usize::from(fc - 1);
        let f = 1i32 << r_size;
        let residual = if r_size > 0 && mcode != 0 {
            br.read_bits(r_size) as i32
        } else {
            0
        };
        let delta = match mcode.cmp(&0) {
            std::cmp::Ordering::Equal => 0,
            std::cmp::Ordering::Greater => ((mcode - 1) * f) + residual + 1,
            std::cmp::Ordering::Less => -((-mcode - 1) * f + residual + 1),
        };

        let pred = if comp == 1 && scale_y {
            pmv[1] >> 1
        } else {
            pmv[comp]
        };
        let low = -16 * f;
        let high = 16 * f - 1;
        let range = 32 * f;
        let mut val = pred + delta;
        if val < low {
            val += range;
        } else if val > high {
            val -= range;
        }
        pmv[comp] = if comp == 1 && scale_y { val << 1 } else { val };
    }
    true
}

fn decode_dmvector(br: &mut BitReaderBe<'_>) -> i32 {
    if !br.read_bit() {
        0
    } else if br.read_bit() {
        -1
    } else {
        1
    }
}

#[allow(clippy::too_many_arguments)]
fn decode_intra_block(
    br: &mut BitReaderBe<'_>,
    cc: usize,
    dc_pred: &mut [i32; 3],
    params: PicParams,
    is_mpeg2: bool,
    intra_qm: &[u8; 64],
    scan: &[usize; 64],
    q_scale: i32,
) -> Option<[i32; 64]> {
    let mut coeffs = [0i32; 64];
    let dc_size = if cc == 0 {
        decode_dc_size_lum(br)?
    } else {
        decode_dc_size_chrom(br)?
    };
    let dc_diff = if dc_size == 0 {
        0
    } else {
        let raw = br.read_bits(dc_size) as i32;
        let half = 1i32 << (dc_size - 1);
        if raw < half {
            raw - (2 * half - 1)
        } else {
            raw
        }
    };
    dc_pred[cc] = dc_pred[cc].saturating_add(dc_diff);
    let dc_mult = match params.intra_dc_precision {
        1 => 4,
        2 => 2,
        3 => 1,
        _ => 8,
    };
    coeffs[0] = (dc_pred[cc].saturating_mul(dc_mult)).clamp(-2048, 2047);

    let mut k = 1usize;
    let mut sum = coeffs[0];
    while !br.eof() {
        let tok = if is_mpeg2 && params.intra_vlc_format {
            decode_ac_b15(br)?
        } else {
            decode_ac_b14(br, is_mpeg2, false)?
        };
        match tok {
            AcToken::Eob => break,
            AcToken::Coeff { run, level } => {
                k += run;
                if k >= 64 {
                    return None;
                }
                let idx = scan[k];
                let qm = i32::from(intra_qm[idx]);
                let mut val = (2 * level * qm * q_scale) / 32;
                if !is_mpeg2 && (val & 1) == 0 {
                    if val > 0 {
                        val -= 1;
                    } else if val < 0 {
                        val += 1;
                    }
                }
                val = val.clamp(-2048, 2047);
                coeffs[idx] = val;
                sum += val;
                k += 1;
            }
        }
    }
    if is_mpeg2 && (sum & 1) == 0 {
        coeffs[63] ^= 1;
    }
    Some(coeffs)
}

fn decode_non_intra_block(
    br: &mut BitReaderBe<'_>,
    is_mpeg2: bool,
    non_intra_qm: &[u8; 64],
    scan: &[usize; 64],
    q_scale: i32,
) -> Option<[i32; 64]> {
    let mut coeffs = [0i32; 64];
    let mut k = 0usize;
    let mut first = true;
    let mut sum = 0i32;

    while !br.eof() {
        let tok = decode_ac_b14(br, is_mpeg2, first)?;
        first = false;
        match tok {
            AcToken::Eob => break,
            AcToken::Coeff { run, level } => {
                k += run;
                if k >= 64 {
                    return None;
                }
                let idx = scan[k];
                let qm = i32::from(non_intra_qm[idx]);
                let sign = if level > 0 { 1 } else { -1 };
                let mut val = ((2 * level + sign) * qm * q_scale) / 32;
                if !is_mpeg2 && (val & 1) == 0 {
                    val -= sign;
                }
                val = val.clamp(-2048, 2047);
                coeffs[idx] = val;
                sum += val;
                k += 1;
            }
        }
    }
    if is_mpeg2 && (sum & 1) == 0 {
        coeffs[63] ^= 1;
    }
    Some(coeffs)
}

/// Bilinear half-pel sample fetch from a plane with edge clamping.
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

/// Bilinear half-pel fetch from a specific parity field (`field = 0` top/even rows, `1` bottom/odd rows).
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

    for r in 0..16 {
        let y2 = ((my + r) as i32) * 2 + mv[1];
        for c in 0..16 {
            let x2 = ((mx + c) as i32) * 2 + mv[0];
            py[r * 16 + c] = sample_half_pel(&rf.y, w, h, x2, y2);
        }
    }
    // MPEG-2 4:2:0 chroma MV scales by 1/2 (truncating toward zero)
    let cmx = mv[0] / 2;
    let cmy = mv[1] / 2;
    for r in 0..8 {
        let y2 = ((my / 2 + r) as i32) * 2 + cmy;
        for c in 0..8 {
            let x2 = ((mx / 2 + c) as i32) * 2 + cmx;
            pcb[r * 8 + c] = sample_half_pel(&rf.cb, cw, ch, x2, y2);
            pcr[r * 8 + c] = sample_half_pel(&rf.cr, cw, ch, x2, y2);
        }
    }
    (py, pcb, pcr)
}

#[allow(clippy::too_many_arguments)]
fn predict_frame_mb(
    fwd_ref: Option<&Yuv420Frame>,
    bwd_ref: Option<&Yuv420Frame>,
    mx: usize,
    my: usize,
    use_fwd: bool,
    use_bwd: bool,
    mv_fwd: [i32; 2],
    mv_bwd: [i32; 2],
) -> ([u8; 256], [u8; 64], [u8; 64]) {
    let f = if use_fwd {
        fwd_ref.map(|r| mc_fetch_frame_mb(r, mx, my, mv_fwd))
    } else {
        None
    };
    let b = if use_bwd {
        bwd_ref.map(|r| mc_fetch_frame_mb(r, mx, my, mv_bwd))
    } else {
        None
    };
    match (f, b) {
        (Some(p), None) | (None, Some(p)) => p,
        (Some((fy, fcb, fcr)), Some((by, bcb, bcr))) => {
            let mut y = [0u8; 256];
            let mut cb = [0u8; 64];
            let mut cr = [0u8; 64];
            for i in 0..256 {
                y[i] = ((u16::from(fy[i]) + u16::from(by[i]) + 1) >> 1) as u8;
            }
            for i in 0..64 {
                cb[i] = ((u16::from(fcb[i]) + u16::from(bcb[i]) + 1) >> 1) as u8;
                cr[i] = ((u16::from(fcr[i]) + u16::from(bcr[i]) + 1) >> 1) as u8;
            }
            (y, cb, cr)
        }
        (None, None) => ([128u8; 256], [128u8; 64], [128u8; 64]),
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

#[allow(clippy::too_many_arguments)]
fn predict_field_mb(
    fwd_ref: Option<&Yuv420Frame>,
    bwd_ref: Option<&Yuv420Frame>,
    mx: usize,
    my: usize,
    use_fwd: bool,
    use_bwd: bool,
    pmv: [[[i32; 2]; 2]; 2],
    mv_field_sel: [[u8; 2]; 2],
) -> ([u8; 256], [u8; 64], [u8; 64]) {
    let f = if use_fwd {
        fwd_ref.map(|r| {
            mc_fetch_field_mb(
                r,
                mx,
                my,
                pmv[0][0],
                pmv[1][0],
                usize::from(mv_field_sel[0][0]),
                usize::from(mv_field_sel[1][0]),
            )
        })
    } else {
        None
    };
    let b = if use_bwd {
        bwd_ref.map(|r| {
            mc_fetch_field_mb(
                r,
                mx,
                my,
                pmv[0][1],
                pmv[1][1],
                usize::from(mv_field_sel[0][1]),
                usize::from(mv_field_sel[1][1]),
            )
        })
    } else {
        None
    };
    match (f, b) {
        (Some(p), None) | (None, Some(p)) => p,
        (Some((fy, fcb, fcr)), Some((by, bcb, bcr))) => {
            let mut y = [0u8; 256];
            let mut cb = [0u8; 64];
            let mut cr = [0u8; 64];
            for i in 0..256 {
                y[i] = ((u16::from(fy[i]) + u16::from(by[i]) + 1) >> 1) as u8;
            }
            for i in 0..64 {
                cb[i] = ((u16::from(fcb[i]) + u16::from(bcb[i]) + 1) >> 1) as u8;
                cr[i] = ((u16::from(fcr[i]) + u16::from(bcr[i]) + 1) >> 1) as u8;
            }
            (y, cb, cr)
        }
        (None, None) => ([128u8; 256], [128u8; 64], [128u8; 64]),
    }
}

#[allow(clippy::too_many_arguments)]
fn mc_copy_frame_mb(
    rf: &Yuv420Frame,
    mx: usize,
    my: usize,
    dx: i32,
    dy: i32,
    y_plane: &mut [u8],
    cb_plane: &mut [u8],
    cr_plane: &mut [u8],
    y_stride: usize,
    c_stride: usize,
) {
    let (py, pcb, pcr) = mc_fetch_frame_mb(rf, mx, my, [dx, dy]);
    store_mb_planes(
        mx, my, &py, &pcb, &pcr, y_plane, cb_plane, cr_plane, y_stride, c_stride,
    );
}

#[allow(clippy::too_many_arguments)]
fn place_intra_blocks(
    mx: usize,
    my: usize,
    field_dct: bool,
    blocks: &[[u8; 64]; 6],
    y_plane: &mut [u8],
    cb_plane: &mut [u8],
    cr_plane: &mut [u8],
    y_stride: usize,
    c_stride: usize,
) {
    if field_dct {
        for r in 0..8 {
            let y_top = my + r * 2;
            let y_bot = my + r * 2 + 1;
            for c in 0..8 {
                y_plane[y_top * y_stride + mx + c] = blocks[0][r * 8 + c];
                y_plane[y_top * y_stride + mx + 8 + c] = blocks[1][r * 8 + c];
                y_plane[y_bot * y_stride + mx + c] = blocks[2][r * 8 + c];
                y_plane[y_bot * y_stride + mx + 8 + c] = blocks[3][r * 8 + c];
            }
        }
    } else {
        for r in 0..8 {
            for c in 0..8 {
                y_plane[(my + r) * y_stride + mx + c] = blocks[0][r * 8 + c];
                y_plane[(my + r) * y_stride + mx + 8 + c] = blocks[1][r * 8 + c];
                y_plane[(my + 8 + r) * y_stride + mx + c] = blocks[2][r * 8 + c];
                y_plane[(my + 8 + r) * y_stride + mx + 8 + c] = blocks[3][r * 8 + c];
            }
        }
    }
    let cx = mx / 2;
    let cy = my / 2;
    for r in 0..8 {
        for c in 0..8 {
            cb_plane[(cy + r) * c_stride + cx + c] = blocks[4][r * 8 + c];
            cr_plane[(cy + r) * c_stride + cx + c] = blocks[5][r * 8 + c];
        }
    }
}

fn add_residual_to_pred(
    blk_idx: usize,
    field_dct: bool,
    res: &[i16; 64],
    pred_y: &mut [u8; 256],
    pred_cb: &mut [u8; 64],
    pred_cr: &mut [u8; 64],
) {
    match blk_idx {
        0..=3 => {
            if field_dct {
                let x_off = if blk_idx == 1 || blk_idx == 3 { 8 } else { 0 };
                let y_parity = usize::from(blk_idx >= 2);
                for r in 0..8 {
                    let row = (r * 2 + y_parity) * 16 + x_off;
                    for c in 0..8 {
                        let v = i16::from(pred_y[row + c]) + res[r * 8 + c];
                        pred_y[row + c] = v.clamp(0, 255) as u8;
                    }
                }
            } else {
                let x_off = if blk_idx == 1 || blk_idx == 3 { 8 } else { 0 };
                let y_off = if blk_idx >= 2 { 8 } else { 0 };
                for r in 0..8 {
                    let row = (y_off + r) * 16 + x_off;
                    for c in 0..8 {
                        let v = i16::from(pred_y[row + c]) + res[r * 8 + c];
                        pred_y[row + c] = v.clamp(0, 255) as u8;
                    }
                }
            }
        }
        4 => {
            for i in 0..64 {
                pred_cb[i] = (i16::from(pred_cb[i]) + res[i]).clamp(0, 255) as u8;
            }
        }
        _ => {
            for i in 0..64 {
                pred_cr[i] = (i16::from(pred_cr[i]) + res[i]).clamp(0, 255) as u8;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn store_mb_planes(
    mx: usize,
    my: usize,
    py: &[u8; 256],
    pcb: &[u8; 64],
    pcr: &[u8; 64],
    y_plane: &mut [u8],
    cb_plane: &mut [u8],
    cr_plane: &mut [u8],
    y_stride: usize,
    c_stride: usize,
) {
    for r in 0..16 {
        let dst = (my + r) * y_stride + mx;
        y_plane[dst..dst + 16].copy_from_slice(&py[r * 16..(r + 1) * 16]);
    }
    let cx = mx / 2;
    let cy = my / 2;
    for r in 0..8 {
        let dst = (cy + r) * c_stride + cx;
        cb_plane[dst..dst + 8].copy_from_slice(&pcb[r * 8..(r + 1) * 8]);
        cr_plane[dst..dst + 8].copy_from_slice(&pcr[r * 8..(r + 1) * 8]);
    }
}
