//! DVD `.VOB` elementary stream demuxer (`.m2v`, `.ac3`, `.dts`, `.lpcm`, `.mp2`, `.sup`).

use std::collections::BTreeMap;

use quark_es::spu::SupEvent;
use quark_spec::SECTOR_SIZE;
use quark_spec::vob::NavPack;

use crate::{MuxError, MuxResult};

/// Elementary streams extracted from a `.VOB` file.
#[derive(Debug, Default, Clone)]
pub struct DemuxedStreams {
    pub video_m2v: Vec<u8>,
    /// Keyed by substream ID (`0x80..=0x87`).
    pub ac3_tracks: BTreeMap<u8, Vec<u8>>,
    /// Keyed by substream ID (`0x88..=0x8F`).
    pub dts_tracks: BTreeMap<u8, Vec<u8>>,
    /// Keyed by substream ID (`0xA0..=0xA7`).
    pub lpcm_tracks: BTreeMap<u8, Vec<u8>>,
    /// Keyed by MPEG audio stream ID (`0xC0..=0xC7`).
    pub mp2_tracks: BTreeMap<u8, Vec<u8>>,
    /// Keyed by subpicture substream ID (`0x20..=0x3F`).
    pub spu_tracks: BTreeMap<u8, Vec<SupEvent>>,
    pub nav_pack_count: usize,
}

#[derive(Debug, Default)]
struct PendingSpu {
    pts: u64,
    expected_len: usize,
    buf: Vec<u8>,
}

/// Demuxes all video, audio (`AC-3`, `DTS`, `LPCM`, `MP2`), and timed subpicture (`.sup`)
/// elementary streams from a 2048-byte-aligned `.VOB` buffer.
pub fn demux_vob(vob_bytes: &[u8]) -> MuxResult<DemuxedStreams> {
    if !vob_bytes.len().is_multiple_of(SECTOR_SIZE) {
        return Err(MuxError::InvalidInput(format!(
            "VOB length {} is not a multiple of {SECTOR_SIZE}",
            vob_bytes.len()
        )));
    }

    let mut out = DemuxedStreams::default();
    let mut spu_pending: BTreeMap<u8, PendingSpu> = BTreeMap::new();

    for sector in vob_bytes.as_chunks::<SECTOR_SIZE>().0 {
        if NavPack::is_nav_pack(sector) {
            out.nav_pack_count += 1;
            continue;
        }
        if sector[0..4] != [0x00, 0x00, 0x01, 0xBA] {
            continue;
        }
        let stuffing = usize::from(sector[13] & 0x07);
        let mut pos = 14 + stuffing;

        while pos + 6 <= SECTOR_SIZE {
            if sector[pos..pos + 3] != [0x00, 0x00, 0x01] {
                break;
            }
            let stream_id = sector[pos + 3];
            let pes_len = usize::from(u16::from_be_bytes([sector[pos + 4], sector[pos + 5]]));
            let pes_end = (pos + 6 + pes_len).min(SECTOR_SIZE);

            // Skip Padding Stream (0xBE) and Private Stream 2 (0xBF)
            if stream_id == 0xBE || stream_id == 0xBF {
                pos = pes_end;
                continue;
            }

            if pos + 9 > pes_end {
                break;
            }
            let pts_dts_flags = (sector[pos + 7] >> 6) & 0x03;
            let hdr_data_len = usize::from(sector[pos + 8]);
            let payload_start = pos + 9 + hdr_data_len;
            if payload_start > pes_end {
                break;
            }

            let pts = if (pts_dts_flags & 0x02) != 0 && hdr_data_len >= 5 {
                Some(parse_pts_5bytes(&sector[pos + 9..pos + 14]))
            } else {
                None
            };
            let payload = &sector[payload_start..pes_end];

            match stream_id {
                0xE0..=0xEF => {
                    out.video_m2v.extend_from_slice(payload);
                }
                0xC0..=0xC7 => {
                    out.mp2_tracks
                        .entry(stream_id)
                        .or_default()
                        .extend_from_slice(payload);
                }
                0xBD if !payload.is_empty() => {
                    let sub_id = payload[0];
                    match sub_id {
                        0x80..=0x87 if payload.len() > 4 => {
                            out.ac3_tracks
                                .entry(sub_id)
                                .or_default()
                                .extend_from_slice(&payload[4..]);
                        }
                        0x88..=0x8F if payload.len() > 4 => {
                            out.dts_tracks
                                .entry(sub_id)
                                .or_default()
                                .extend_from_slice(&payload[4..]);
                        }
                        0xA0..=0xA7 if payload.len() > 7 => {
                            out.lpcm_tracks
                                .entry(sub_id)
                                .or_default()
                                .extend_from_slice(&payload[7..]);
                        }
                        0x20..=0x3F if payload.len() > 1 => {
                            let spu_chunk = &payload[1..];
                            let entry = spu_pending.entry(sub_id).or_default();
                            if entry.buf.is_empty() && spu_chunk.len() >= 2 {
                                entry.pts = pts.unwrap_or(0);
                                entry.expected_len =
                                    usize::from(u16::from_be_bytes([spu_chunk[0], spu_chunk[1]]));
                            }
                            entry.buf.extend_from_slice(spu_chunk);
                            if entry.expected_len >= 4 && entry.buf.len() >= entry.expected_len {
                                let pkt = entry.buf.drain(..entry.expected_len).collect();
                                out.spu_tracks.entry(sub_id).or_default().push(SupEvent {
                                    pts_90khz: entry.pts,
                                    packet: pkt,
                                });
                                entry.expected_len = 0;
                                entry.buf.clear();
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }

            pos = pes_end;
        }
    }

    Ok(out)
}

fn parse_pts_5bytes(b: &[u8]) -> u64 {
    (u64::from((b[0] >> 1) & 0x07) << 30)
        | (u64::from(b[1]) << 22)
        | (u64::from((b[2] >> 1) & 0x7F) << 15)
        | (u64::from(b[3]) << 7)
        | u64::from((b[4] >> 1) & 0x7F)
}
