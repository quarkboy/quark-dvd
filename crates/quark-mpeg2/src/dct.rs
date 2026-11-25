//! Fast, ISO/IEC 13818-2 Annex A / IEEE 1180 accurate integer separable 8×8 FDCT and IDCT.
//!
//! Uses a straight-line even/odd butterfly decomposition in 14-bit fixed-point `i32` arithmetic
//! (`FIX_BITS = 14`, zero floating-point operations, zero `LazyLock` overhead, and DC-only /
//! zero-row fast paths for sparse inter residuals).

#![allow(clippy::needless_range_loop)]

// 14-bit fixed-point cosine constants (`round(cos(k * pi / 16) * 2^14)`), scaled by `sqrt(2)`
// for the even/odd butterfly so 1D output is `2 * sqrt(2) * orthonormal`, and 2D output is
// `8 * orthonormal` (exact right-shift by 3 with half-rounding).
const C1: i32 = 16069; // round(cos(1*pi/16) * 16384)
const C2: i32 = 15137; // round(cos(2*pi/16) * 16384)
const C3: i32 = 13623; // round(cos(3*pi/16) * 16384)
const C4: i32 = 11585; // round(cos(4*pi/16) * 16384) = round(16384 / sqrt(2))
const C5: i32 = 9102; // round(cos(5*pi/16) * 16384)
const C6: i32 = 6270; // round(cos(6*pi/16) * 16384)
const C7: i32 = 3196; // round(cos(7*pi/16) * 16384)

/// Rounded arithmetic right shift for signed `i32` (matches `f64::round` on half-integers).
#[inline]
fn round_shift_i32(v: i32, bits: u32) -> i32 {
    let half = 1i32 << (bits - 1);
    if v >= 0 {
        (v + half) >> bits
    } else {
        -((-v + half) >> bits)
    }
}

/// Fast integer separable 2D 8×8 Forward DCT (`spatial[y*8 + x]` -> `coeffs[v*8 + u]`).
pub fn fdct_8x8(spatial: &[i16; 64]) -> [i32; 64] {
    // Pass 1: 1D FDCT across 8 rows (output scaled by `2 * sqrt(2)` -> shifted by 13 bits)
    let mut tmp = [0i32; 64];
    for y in 0..8 {
        let r = y * 8;
        let x0 = i32::from(spatial[r]);
        let x1 = i32::from(spatial[r + 1]);
        let x2 = i32::from(spatial[r + 2]);
        let x3 = i32::from(spatial[r + 3]);
        let x4 = i32::from(spatial[r + 4]);
        let x5 = i32::from(spatial[r + 5]);
        let x6 = i32::from(spatial[r + 6]);
        let x7 = i32::from(spatial[r + 7]);

        let s0 = x0 + x7;
        let s7 = x0 - x7;
        let s1 = x1 + x6;
        let s6 = x1 - x6;
        let s2 = x2 + x5;
        let s5 = x2 - x5;
        let s3 = x3 + x4;
        let s4 = x3 - x4;

        let t0 = s0 + s3;
        let t3 = s0 - s3;
        let t1 = s1 + s2;
        let t2 = s1 - s2;

        // Pass 1: `>> 13` keeps 2 fractional bits (`tmp = 4 * 1D_orthonormal`)
        tmp[r] = round_shift_i32((t0 + t1) * C4, 13);
        tmp[r + 4] = round_shift_i32((t0 - t1) * C4, 13);
        tmp[r + 2] = round_shift_i32(t3 * C2 + t2 * C6, 13);
        tmp[r + 6] = round_shift_i32(t3 * C6 - t2 * C2, 13);

        tmp[r + 1] = round_shift_i32(s7 * C1 + s6 * C3 + s5 * C5 + s4 * C7, 13);
        tmp[r + 3] = round_shift_i32(s7 * C3 - s6 * C7 - s5 * C1 - s4 * C5, 13);
        tmp[r + 5] = round_shift_i32(s7 * C5 - s6 * C1 + s5 * C7 + s4 * C3, 13);
        tmp[r + 7] = round_shift_i32(s7 * C7 - s6 * C5 + s5 * C3 - s4 * C1, 13);
    }

    // Pass 2: 1D FDCT across 8 columns (`>> 17` -> exact 1x 2D orthonormal DCT)
    let mut out = [0i32; 64];
    for u in 0..8 {
        let x0 = tmp[u];
        let x1 = tmp[8 + u];
        let x2 = tmp[16 + u];
        let x3 = tmp[24 + u];
        let x4 = tmp[32 + u];
        let x5 = tmp[40 + u];
        let x6 = tmp[48 + u];
        let x7 = tmp[56 + u];

        let s0 = x0 + x7;
        let s7 = x0 - x7;
        let s1 = x1 + x6;
        let s6 = x1 - x6;
        let s2 = x2 + x5;
        let s5 = x2 - x5;
        let s3 = x3 + x4;
        let s4 = x3 - x4;

        let t0 = s0 + s3;
        let t3 = s0 - s3;
        let t1 = s1 + s2;
        let t2 = s1 - s2;

        out[u] = round_shift_i32((t0 + t1) * C4, 17);
        out[32 + u] = round_shift_i32((t0 - t1) * C4, 17);
        out[16 + u] = round_shift_i32(t3 * C2 + t2 * C6, 17);
        out[48 + u] = round_shift_i32(t3 * C6 - t2 * C2, 17);

        out[8 + u] = round_shift_i32(s7 * C1 + s6 * C3 + s5 * C5 + s4 * C7, 17);
        out[24 + u] = round_shift_i32(s7 * C3 - s6 * C7 - s5 * C1 - s4 * C5, 17);
        out[40 + u] = round_shift_i32(s7 * C5 - s6 * C1 + s5 * C7 + s4 * C3, 17);
        out[56 + u] = round_shift_i32(s7 * C7 - s6 * C5 + s5 * C3 - s4 * C1, 17);
    }
    out
}

/// Fast integer separable 2D 8×8 Inverse DCT returning signed spatial values (`-256..=255` for
/// inter residuals, `0..=255` for intra blocks).
pub fn idct_8x8_signed(coeffs: &[i32; 64]) -> [i16; 64] {
    // Fast-path: DC-only block (very common in flat/smooth macroblocks)
    let mut any_ac = false;
    for i in 1..64 {
        if coeffs[i] != 0 {
            any_ac = true;
            break;
        }
    }
    if !any_ac {
        let dc = round_shift_i32(coeffs[0], 3).clamp(-256, 255) as i16;
        return [dc; 64];
    }

    // Pass 1: 1D IDCT across 8 rows (output scaled by 2x orthonormal -> `>> 12`)
    let mut tmp = [0i32; 64];
    for v in 0..8 {
        let r = v * 8;
        let c0 = coeffs[r];
        let c1 = coeffs[r + 1];
        let c2 = coeffs[r + 2];
        let c3 = coeffs[r + 3];
        let c4 = coeffs[r + 4];
        let c5 = coeffs[r + 5];
        let c6 = coeffs[r + 6];
        let c7 = coeffs[r + 7];

        if (c0 | c1 | c2 | c3 | c4 | c5 | c6 | c7) == 0 {
            continue;
        }
        if (c1 | c2 | c3 | c4 | c5 | c6 | c7) == 0 {
            let dc = round_shift_i32(c0 * C4, 13);
            tmp[r..r + 8].fill(dc);
            continue;
        }

        // Even part (c0, c2, c4, c6)
        let e0 = (c0 + c4) * C4;
        let e1 = (c0 - c4) * C4;
        let e2 = c2 * C2 + c6 * C6;
        let e3 = c2 * C6 - c6 * C2;

        let a0 = e0 + e2; // x0 + x7
        let a3 = e0 - e2; // x3 + x4
        let a1 = e1 + e3; // x1 + x6
        let a2 = e1 - e3; // x2 + x5

        // Odd part (c1, c3, c5, c7)
        let b0 = c1 * C1 + c3 * C3 + c5 * C5 + c7 * C7; // x0 - x7
        let b1 = c1 * C3 - c3 * C7 - c5 * C1 - c7 * C5; // x1 - x6
        let b2 = c1 * C5 - c3 * C1 + c5 * C7 + c7 * C3; // x2 - x5
        let b3 = c1 * C7 - c3 * C5 + c5 * C3 - c7 * C1; // x3 - x4

        tmp[r] = round_shift_i32(a0 + b0, 13);
        tmp[r + 7] = round_shift_i32(a0 - b0, 13);
        tmp[r + 1] = round_shift_i32(a1 + b1, 13);
        tmp[r + 6] = round_shift_i32(a1 - b1, 13);
        tmp[r + 2] = round_shift_i32(a2 + b2, 13);
        tmp[r + 5] = round_shift_i32(a2 - b2, 13);
        tmp[r + 3] = round_shift_i32(a3 + b3, 13);
        tmp[r + 4] = round_shift_i32(a3 - b3, 13);
    }

    // Pass 2: 1D IDCT across 8 columns (`>> 17`)
    let mut out = [0i16; 64];
    for x in 0..8 {
        let c0 = tmp[x];
        let c1 = tmp[8 + x];
        let c2 = tmp[16 + x];
        let c3 = tmp[24 + x];
        let c4 = tmp[32 + x];
        let c5 = tmp[40 + x];
        let c6 = tmp[48 + x];
        let c7 = tmp[56 + x];

        let e0 = (c0 + c4) * C4;
        let e1 = (c0 - c4) * C4;
        let e2 = c2 * C2 + c6 * C6;
        let e3 = c2 * C6 - c6 * C2;

        let a0 = e0 + e2;
        let a3 = e0 - e2;
        let a1 = e1 + e3;
        let a2 = e1 - e3;

        let b0 = c1 * C1 + c3 * C3 + c5 * C5 + c7 * C7;
        let b1 = c1 * C3 - c3 * C7 - c5 * C1 - c7 * C5;
        let b2 = c1 * C5 - c3 * C1 + c5 * C7 + c7 * C3;
        let b3 = c1 * C7 - c3 * C5 + c5 * C3 - c7 * C1;

        out[x] = round_shift_i32(a0 + b0, 17).clamp(-256, 255) as i16;
        out[56 + x] = round_shift_i32(a0 - b0, 17).clamp(-256, 255) as i16;
        out[8 + x] = round_shift_i32(a1 + b1, 17).clamp(-256, 255) as i16;
        out[48 + x] = round_shift_i32(a1 - b1, 17).clamp(-256, 255) as i16;
        out[16 + x] = round_shift_i32(a2 + b2, 17).clamp(-256, 255) as i16;
        out[40 + x] = round_shift_i32(a2 - b2, 17).clamp(-256, 255) as i16;
        out[24 + x] = round_shift_i32(a3 + b3, 17).clamp(-256, 255) as i16;
        out[32 + x] = round_shift_i32(a3 - b3, 17).clamp(-256, 255) as i16;
    }
    out
}

/// Fast integer separable 2D 8×8 Inverse DCT clamped to `[0, 255]` for intra-coded blocks.
#[allow(clippy::cast_sign_loss)]
pub fn idct_8x8_intra(coeffs: &[i32; 64]) -> [u8; 64] {
    let s = idct_8x8_signed(coeffs);
    let mut out = [0u8; 64];
    for i in 0..64 {
        out[i] = s[i].clamp(0, 255) as u8;
    }
    out
}

#[cfg(test)]
#[allow(clippy::cast_precision_loss, clippy::unreadable_literal)]
mod tests {
    use super::*;

    fn ref_fdct_8x8(spatial: &[i16; 64]) -> [i32; 64] {
        let mut c = [[0.0f64; 8]; 8];
        for x in 0..8 {
            for u in 0..8 {
                let alpha = if u == 0 {
                    std::f64::consts::FRAC_1_SQRT_2
                } else {
                    1.0
                };
                c[x][u] =
                    0.5 * alpha * (((2 * x + 1) * u) as f64 * std::f64::consts::PI / 16.0).cos();
            }
        }
        let mut tmp = [0.0f64; 64];
        for y in 0..8 {
            for u in 0..8 {
                let mut sum = 0.0;
                for x in 0..8 {
                    sum += f64::from(spatial[y * 8 + x]) * c[x][u];
                }
                tmp[y * 8 + u] = sum;
            }
        }
        let mut out = [0i32; 64];
        for u in 0..8 {
            for v in 0..8 {
                let mut sum = 0.0;
                for y in 0..8 {
                    sum += tmp[y * 8 + u] * c[y][v];
                }
                out[v * 8 + u] = sum.round() as i32;
            }
        }
        out
    }

    fn ref_idct_8x8(coeffs: &[i32; 64]) -> [i16; 64] {
        let mut c = [[0.0f64; 8]; 8];
        for x in 0..8 {
            for u in 0..8 {
                let alpha = if u == 0 {
                    std::f64::consts::FRAC_1_SQRT_2
                } else {
                    1.0
                };
                c[x][u] =
                    0.5 * alpha * (((2 * x + 1) * u) as f64 * std::f64::consts::PI / 16.0).cos();
            }
        }
        let mut tmp = [0.0f64; 64];
        for v in 0..8 {
            for x in 0..8 {
                let mut sum = 0.0;
                for u in 0..8 {
                    sum += f64::from(coeffs[v * 8 + u]) * c[x][u];
                }
                tmp[v * 8 + x] = sum;
            }
        }
        let mut out = [0i16; 64];
        for x in 0..8 {
            for y in 0..8 {
                let mut sum = 0.0;
                for v in 0..8 {
                    sum += tmp[v * 8 + x] * c[y][v];
                }
                out[y * 8 + x] = sum.round().clamp(-256.0, 255.0) as i16;
            }
        }
        out
    }

    #[test]
    fn fast_integer_fdct_and_idct_match_f64_reference_within_ieee_1180() {
        let mut rng = 0x1234_5678_9ABC_DEF0u64;
        let mut next_u32 = || -> u32 {
            rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
            (rng >> 32) as u32
        };

        let mut max_fdct_err = 0i32;
        let mut max_idct_err = 0i32;

        for trial in 0..500usize {
            let mut blk = [0i16; 64];
            match trial {
                0 => blk.fill(255),
                1 => blk.fill(-255),
                2 => {
                    for i in 0..64 {
                        blk[i] = if ((i / 8) + (i % 8)) % 2 == 0 {
                            235
                        } else {
                            16
                        };
                    }
                }
                _ => {
                    for v in &mut blk {
                        *v = ((next_u32() % 511) as i16) - 255;
                    }
                }
            }
            let got_f = fdct_8x8(&blk);
            let exp_f = ref_fdct_8x8(&blk);
            for i in 0..64 {
                max_fdct_err = max_fdct_err.max((got_f[i] - exp_f[i]).abs());
            }
            let got_i = idct_8x8_signed(&got_f);
            let exp_i = ref_idct_8x8(&got_f);
            for i in 0..64 {
                max_idct_err = max_idct_err.max(i32::from((got_i[i] - exp_i[i]).abs()));
            }
        }

        assert!(max_fdct_err <= 1, "FDCT max error {max_fdct_err} > 1");
        assert!(max_idct_err <= 1, "IDCT max error {max_idct_err} > 1");
    }
}
