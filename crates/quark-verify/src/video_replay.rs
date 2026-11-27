//! Map physical video PES payload ranges onto MPEG picture decode times before
//! replaying them. A timestamp names the first picture start in the PES, even
//! when the first bytes in that PES finish the preceding picture.

use super::pes_decode_time;
use quark_spec::vob::NavPack;
use std::io;

#[derive(Debug, Clone, Copy)]
pub(super) struct Portion {
    pub bytes: usize,
    pub deadline: Option<u64>,
}

#[derive(Default)]
struct Clock {
    cell: Option<(u16, u8)>,
    rate: u8,
    previous_dts: Option<u64>,
    next_eighths: Option<u64>,
    anchor_duration: Option<u64>,
    progressive: bool,
    low_delay: bool,
}

struct Picture {
    start: usize, // Includes any sequence and GOP headers preceding this picture.
    code: usize,
    reordered_reference: bool,
    duration: Option<u64>, // eighths of a 90 kHz tick
    dts: Option<u64>,
}

struct Packet {
    sector: usize,
    start: usize,
    end: usize,
    stamp: Option<u64>,
}

impl Clock {
    fn pictures(&mut self, es: &[u8]) -> Vec<Picture> {
        let mut pictures: Vec<Picture> = Vec::new();
        let mut prefix = None;
        let mut i = 0;
        while i + 4 <= es.len() {
            if es[i + 2] > 1 {
                i += 3;
                continue;
            }
            if es[i..i + 3] != [0, 0, 1] {
                i += 1;
                continue;
            }
            let header = &es[i + 4..];
            match es[i + 3] {
                0xb3 => {
                    prefix.get_or_insert(i);
                    self.rate = header.get(3).map_or(0, |b| b & 15);
                    self.progressive = false;
                    self.low_delay = false;
                }
                0xb8 => {
                    prefix.get_or_insert(i);
                }
                0 if header.len() >= 2 => {
                    let kind = (header[1] >> 3) & 7;
                    if (1..=3).contains(&kind) {
                        pictures.push(Picture {
                            start: prefix.take().unwrap_or(i),
                            code: i,
                            reordered_reference: kind != 3 && !self.low_delay,
                            duration: quark_es::mpeg2::field_duration_eighths(self.rate)
                                .map(|d| u64::from(d) * 2),
                            dts: None,
                        });
                    }
                }
                0xb5 if header.len() >= 6 && header[0] >> 4 == 1 => {
                    self.progressive = header[1] & 8 != 0;
                    self.low_delay = header[5] & 0x80 != 0;
                    // Non-unit extensions change the nominal cadence. Only explicit
                    // timestamps are authoritative until the next supported sequence.
                    if (header[5] >> 5) & 3 != header[5] & 31 {
                        self.rate = 0;
                    }
                }
                0xb5 if header.len() >= 4 && header[0] >> 4 == 8 => {
                    if let Some(pic) = pictures.last_mut() {
                        let fields = match header[2] & 3 {
                            1 | 2 => 1,
                            3 if header[3] & 2 == 0 => 2,
                            3 if !self.progressive => 3,
                            3 if header[3] & 0x80 == 0 => 4,
                            3 => 6,
                            _ => 0,
                        };
                        pic.duration = quark_es::mpeg2::field_duration_eighths(self.rate)
                            .map(u64::from)
                            .filter(|_| fields != 0)
                            .map(|v| v * fields);
                    }
                }
                _ => {}
            }
            i += 4;
        }
        pictures
    }

    fn annotate<S: AsRef<[u8]>>(&mut self, window: &mut [(io::Result<S>, Vec<Portion>)]) {
        let mut es = Vec::new();
        let mut packets = Vec::new();
        for (sector, (item, _)) in window.iter().enumerate() {
            let Ok(data) = item else { continue };
            let b = data.as_ref();
            if NavPack::is_nav_pack(b) {
                if let Ok(nav) = NavPack::parse(b) {
                    let cell = (nav.dsi.vobu_vob_idn, nav.dsi.vobu_c_idn);
                    if self.cell != Some(cell) {
                        *self = Self {
                            cell: Some(cell),
                            ..Self::default()
                        };
                    }
                }
                continue;
            }
            if b.len() < 14 || b[..4] != [0, 0, 1, 0xba] {
                continue;
            }
            let p = 14 + usize::from(b[13] & 7);
            if b.get(p..p + 4) != Some(&[0, 0, 1, 0xe0]) || p + 9 > b.len() {
                continue;
            }
            let end = (p + 6 + usize::from(u16::from_be_bytes([b[p + 4], b[p + 5]]))).min(b.len());
            let start = p + 9 + usize::from(b[p + 8]);
            if start >= end {
                continue;
            }
            if b[p + 6] & 0x30 != 0 {
                // Clear and scrambled sectors can be interspersed. Packet timestamps
                // are still readable, but the ES picture boundaries are unavailable.
                self.previous_dts = None;
                self.next_eighths = None;
                self.anchor_duration = None;
                return;
            }
            let offset = es.len();
            es.extend_from_slice(&b[start..end]);
            packets.push(Packet {
                sector,
                start: offset,
                end: es.len(),
                stamp: pes_decode_time(b, p, start),
            });
        }
        let mut pictures = self.pictures(&es);
        // Leave unrecognizable timestamped payloads to the packet-level verifier.
        if pictures.is_empty() && packets.iter().any(|p| p.stamp.is_some()) {
            self.previous_dts = None;
            self.next_eighths = None;
            self.anchor_duration = None;
            return;
        }
        for p in &packets {
            if let Some(stamp) = p.stamp {
                let i = pictures.partition_point(|u| u.code < p.start);
                if let Some(u) = pictures.get_mut(i).filter(|u| u.code < p.end) {
                    u.dts = Some(stamp);
                }
            }
        }
        let mut deadline = self.previous_dts;
        for u in &mut pictures {
            // Decode a reference picture at the presentation time of the previous
            // reference; B pictures decode in display order between the references.
            let step = if u.reordered_reference {
                let step = self.anchor_duration.or(u.duration);
                self.anchor_duration = u.duration;
                step
            } else {
                u.duration
            };
            let time = match (u.dts, self.next_eighths) {
                (Some(stamp), Some(predicted)) if predicted / 8 == stamp => Some(predicted),
                (Some(stamp), _) => Some(stamp * 8),
                (None, predicted) => predicted,
            };
            u.dts = time.map(|v| v / 8);
            self.next_eighths = time.zip(step).map(|(t, dt)| t + dt);
        }
        let mut i = 0;
        for p in packets {
            let parts = &mut window[p.sector].1;
            let mut pos = p.start;
            while pos < p.end {
                while i < pictures.len() && pictures[i].start <= pos {
                    deadline = pictures[i].dts;
                    i += 1;
                }
                let end = pictures.get(i).map_or(p.end, |u| p.end.min(u.start));
                parts.push(Portion {
                    bytes: end - pos,
                    deadline,
                });
                pos = end;
            }
        }
        self.previous_dts = deadline;
    }
}

// NAV-aligned lookahead joins picture start codes split across PES boundaries
// and associates long sequence headers with the picture that follows. Bound
// buffering even for a malformed stream with no NAV packs.
pub(super) fn annotated<S: AsRef<[u8]>>(
    sectors: impl Iterator<Item = io::Result<S>>,
) -> impl Iterator<Item = (io::Result<S>, Vec<Portion>)> {
    let mut sectors = sectors.peekable();
    let mut clock = Clock::default();
    std::iter::from_fn(move || {
        let mut window = vec![(sectors.next()?, Vec::new())];
        while window.len() < 1024
            && sectors
                .peek()
                .is_some_and(|s| s.as_ref().is_ok_and(|b| !NavPack::is_nav_pack(b.as_ref())))
        {
            window.push((sectors.next().unwrap(), Vec::new()));
        }
        clock.annotate(&mut window);
        Some(window)
    })
    .flatten()
}

#[cfg(test)]
mod tests {
    use super::annotated;
    use quark_spec::SECTOR_SIZE;

    fn sector(payload: &[u8], pts: Option<u64>) -> std::io::Result<[u8; SECTOR_SIZE]> {
        let mut b = [0; SECTOR_SIZE];
        b[..4].copy_from_slice(&[0, 0, 1, 0xba]);
        b[14..18].copy_from_slice(&[0, 0, 1, 0xe0]);
        let opt = usize::from(pts.is_some()) * 5;
        b[18..20].copy_from_slice(&((payload.len() + opt + 3) as u16).to_be_bytes());
        b[20] = 0x80;
        b[22] = opt as u8;
        if let Some(t) = pts {
            b[21] = 0x80;
            b[23..28].copy_from_slice(&[
                0x21 | ((t >> 29) as u8 & 14),
                (t >> 22) as u8,
                1 | ((t >> 14) as u8 & 254),
                (t >> 7) as u8,
                1 | ((t << 1) as u8),
            ]);
        }
        b[23 + opt..23 + opt + payload.len()].copy_from_slice(payload);
        Ok(b)
    }

    #[test]
    fn split_picture_code_uses_the_pes_where_its_first_byte_arrived() {
        let input = [
            sector(
                &[0, 0, 1, 0xb3, 0x2d, 1, 0xe0, 0x33, 0, 0, 1, 0, 0, 8],
                Some(8000),
            ),
            sector(&[0x55, 0x55, 0, 0], Some(11600)),
            sector(&[1, 0, 0, 16, 0x55, 0, 0, 1, 0, 0, 24], None),
        ];
        let ranges: Vec<_> = annotated(input.into_iter())
            .map(|(_, parts)| {
                parts
                    .iter()
                    .map(|p| (p.bytes, p.deadline))
                    .collect::<Vec<_>>()
            })
            .collect();
        assert_eq!(ranges[0], [(14, Some(8000))]);
        assert_eq!(ranges[1], [(2, Some(8000)), (2, Some(11600))]);
        assert_eq!(ranges[2], [(5, Some(11600)), (6, Some(15200))]);
    }
}
