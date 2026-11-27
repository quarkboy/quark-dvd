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
        demux_sector(sector, &mut out, &mut spu_pending, false, None)?;
    }

    Ok(out)
}

/// Streaming menu-proof reader. Retains only subpictures while traversing a PGC.
#[derive(Debug, Default)]
pub struct SubpictureDemuxer {
    streams: DemuxedStreams,
    pending: BTreeMap<u8, PendingSpu>,
}
impl SubpictureDemuxer {
    pub fn feed(&mut self, sector: &[u8; SECTOR_SIZE], origin: u32, elapsed: u64) -> MuxResult<()> {
        demux_sector(
            sector,
            &mut self.streams,
            &mut self.pending,
            true,
            Some((origin, elapsed)),
        )
    }
    pub fn finish(self) -> BTreeMap<u8, Vec<SupEvent>> {
        self.streams.spu_tracks
    }
}

fn demux_sector(
    sector: &[u8; SECTOR_SIZE],
    out: &mut DemuxedStreams,
    spu_pending: &mut BTreeMap<u8, PendingSpu>,
    subpicture_only: bool,
    clock: Option<(u32, u64)>,
) -> MuxResult<()> {
    if NavPack::is_nav_pack(sector) {
        out.nav_pack_count += 1;
        return Ok(());
    }
    if sector[0..4] != [0x00, 0x00, 0x01, 0xBA] {
        return Ok(());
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
        check_pes_scrambling(stream_id, sector[pos + 6])
            .map_err(|err| MuxError::InvalidInput(err.to_string()))?;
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

        if subpicture_only && stream_id != 0xbd {
            pos = pes_end;
            continue;
        }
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
            0xBD if !payload.is_empty()
                && (!subpicture_only || (0x20..=0x3f).contains(&payload[0])) =>
            {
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
                            let source = pts.unwrap_or(0);
                            entry.pts = clock.map_or(source, |(origin, elapsed)| {
                                elapsed.saturating_add_signed(i64::from(
                                    (source as u32).wrapping_sub(origin).cast_signed(),
                                ))
                            });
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
    Ok(())
}

// Only media PES packets carry this header. System and padding packets do not.
fn check_pes_scrambling(stream_id: u8, flags: u8) -> std::io::Result<()> {
    if matches!(stream_id, 0xbd | 0xc0..=0xef) && flags & 0x30 != 0 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "scrambled DVD media in PES stream 0x{stream_id:02X}. Import an unscrambled disc image or VIDEO_TS directory."
            ),
        ));
    }
    Ok(())
}

fn parse_pts_5bytes(b: &[u8]) -> u64 {
    (u64::from((b[0] >> 1) & 0x07) << 30)
        | (u64::from(b[1]) << 22)
        | (u64::from((b[2] >> 1) & 0x7F) << 15)
        | (u64::from(b[3]) << 7)
        | u64::from((b[4] >> 1) & 0x7F)
}

/// Result of streaming a `.VOB` sequence directly to elementary stream files on disk.
#[derive(Debug, Default, Clone)]
pub struct StreamedDemuxManifest {
    pub video_path: Option<std::path::PathBuf>,
    /// `(stream_or_substream_id, codec_ext, file_path)`
    pub audio_paths: Vec<(u8, &'static str, std::path::PathBuf)>,
    /// `(substream_id, file_path)`
    pub spu_paths: Vec<(u8, std::path::PathBuf)>,
    pub nav_pack_count: usize,
}

/// Constant-memory streaming `.VOB` demuxer writing `.m2v`, `.ac3`/`.dts`/`.lpcm`/`.mp2`,
/// and `.sup` elementary streams directly to disk one 2048-byte sector at a time.
#[derive(Debug)]
pub struct StreamingVobDemuxer {
    video_dir: std::path::PathBuf,
    audio_dir: std::path::PathBuf,
    subp_dir: std::path::PathBuf,
    prefix: String,
    video_file: Option<(std::path::PathBuf, std::io::BufWriter<std::fs::File>)>,
    audio_files: BTreeMap<
        u8,
        (
            &'static str,
            std::path::PathBuf,
            std::io::BufWriter<std::fs::File>,
        ),
    >,
    spu_pending: BTreeMap<u8, PendingSpu>,
    spu_files: BTreeMap<u8, (std::path::PathBuf, std::io::BufWriter<std::fs::File>)>,
    lpcm_state: BTreeMap<u8, (quark_es::lpcm::LpcmFormat, Vec<u8>)>,
    nav_pack_count: usize,
    gop_count: usize,
    start_code: u32,
    // Current NAV's source PTM and elapsed title time, for project-relative subtitles.
    project_clock: Option<(u32, u64)>,
}

impl StreamingVobDemuxer {
    pub fn new(
        video_dir: impl Into<std::path::PathBuf>,
        audio_dir: impl Into<std::path::PathBuf>,
        subp_dir: impl Into<std::path::PathBuf>,
        prefix: impl Into<String>,
    ) -> Self {
        Self {
            video_dir: video_dir.into(),
            audio_dir: audio_dir.into(),
            subp_dir: subp_dir.into(),
            prefix: prefix.into(),
            video_file: None,
            audio_files: BTreeMap::new(),
            spu_pending: BTreeMap::new(),
            spu_files: BTreeMap::new(),
            lpcm_state: BTreeMap::new(),
            nav_pack_count: 0,
            gop_count: 0,
            start_code: u32::MAX,
            project_clock: None,
        }
    }

    pub fn gop_count(&self) -> usize {
        self.gop_count
    }

    pub fn set_project_clock(&mut self, source_ptm: u32, elapsed_ticks: u64) {
        self.project_clock = Some((source_ptm, elapsed_ticks));
    }

    /// Feeds a single 2048-byte DVD `.VOB` sector into the streaming demuxer.
    pub fn feed_sector(&mut self, sector: &[u8; SECTOR_SIZE]) -> std::io::Result<()> {
        use std::io::Write as _;

        if NavPack::is_nav_pack(sector) {
            self.nav_pack_count += 1;
            return Ok(());
        }
        if sector[0..4] != [0x00, 0x00, 0x01, 0xBA] {
            return Ok(());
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

            if stream_id == 0xBE || stream_id == 0xBF {
                pos = pes_end;
                continue;
            }
            if pos + 9 > pes_end {
                break;
            }
            check_pes_scrambling(stream_id, sector[pos + 6])?;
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
                    if self.video_file.is_none() {
                        std::fs::create_dir_all(&self.video_dir)?;
                        let p = self.video_dir.join(format!("{}.m2v", self.prefix));
                        let f = std::fs::File::create(&p)?;
                        self.video_file =
                            Some((p, std::io::BufWriter::with_capacity(256 * 1024, f)));
                    }
                    if let Some((_, w)) = &mut self.video_file {
                        w.write_all(payload)?;
                        for &byte in payload {
                            self.start_code = (self.start_code << 8) | u32::from(byte);
                            self.gop_count += usize::from(self.start_code == 0x0000_01b8);
                        }
                    }
                }
                0xC0..=0xC7 => {
                    self.write_audio(stream_id, "mp2", payload)?;
                }
                0xBD if !payload.is_empty() => {
                    let sub_id = payload[0];
                    match sub_id {
                        0x80..=0x87 if payload.len() > 4 => {
                            self.write_audio(sub_id, "ac3", &payload[4..])?;
                        }
                        0x88..=0x8F if payload.len() > 4 => {
                            self.write_audio(sub_id, "dts", &payload[4..])?;
                        }
                        0xA0..=0xA7 if payload.len() > 7 => {
                            self.write_lpcm(sub_id, payload[5], &payload[7..])?;
                        }
                        0x20..=0x3F if payload.len() > 1 => {
                            let spu_chunk = &payload[1..];
                            let entry = self.spu_pending.entry(sub_id).or_default();
                            if entry.buf.is_empty() && spu_chunk.len() >= 2 {
                                let source = pts.unwrap_or(0);
                                entry.pts =
                                    self.project_clock.map_or(source, |(origin, elapsed)| {
                                        elapsed.saturating_add_signed(i64::from(
                                            (source as u32).wrapping_sub(origin).cast_signed(),
                                        ))
                                    });
                                entry.expected_len =
                                    usize::from(u16::from_be_bytes([spu_chunk[0], spu_chunk[1]]));
                            }
                            entry.buf.extend_from_slice(spu_chunk);
                            if entry.expected_len >= 4 && entry.buf.len() >= entry.expected_len {
                                let pkt = entry.buf.drain(..entry.expected_len).collect();
                                let event = SupEvent {
                                    pts_90khz: entry.pts,
                                    packet: pkt,
                                };
                                if let std::collections::btree_map::Entry::Vacant(slot) =
                                    self.spu_files.entry(sub_id)
                                {
                                    std::fs::create_dir_all(&self.subp_dir)?;
                                    let path = self.subp_dir.join(format!(
                                        "{}_subp_{:02}.sup",
                                        self.prefix,
                                        sub_id - 0x20 + 1
                                    ));
                                    let file = std::fs::File::create(&path)?;
                                    slot.insert((path, std::io::BufWriter::new(file)));
                                }
                                self.spu_files
                                    .get_mut(&sub_id)
                                    .unwrap()
                                    .1
                                    .write_all(&quark_es::spu::write_sup_stream(&[event]))?;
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
        Ok(())
    }

    fn write_lpcm(&mut self, id: u8, header: u8, bytes: &[u8]) -> std::io::Result<()> {
        let format = quark_es::lpcm::LpcmFormat::from_dvd_header(header)?;
        let first = !self.lpcm_state.contains_key(&id);
        let (previous, pending) = self
            .lpcm_state
            .entry(id)
            .or_insert_with(|| (format, Vec::new()));
        if *previous != format {
            return Err(std::io::Error::other("LPCM format changes within track"));
        }
        pending.extend_from_slice(bytes);
        let size = format.packed_group_bytes();
        let complete = pending.len() / size * size;
        let mut pcm = if first {
            format.wave_header(0)?
        } else {
            Vec::new()
        };
        format.unpack(&pending[..complete], &mut pcm);
        pending.drain(..complete);
        self.write_audio(id, "wav", &pcm)
    }

    fn write_audio(&mut self, id: u8, ext: &'static str, data: &[u8]) -> std::io::Result<()> {
        use std::io::Write as _;

        if let std::collections::btree_map::Entry::Vacant(e) = self.audio_files.entry(id) {
            std::fs::create_dir_all(&self.audio_dir)?;
            let track_num = (id & 0x07) + 1;
            let p = self
                .audio_dir
                .join(format!("{}_audio_{track_num:02}.{ext}", self.prefix));
            let f = std::fs::File::create(&p)?;
            e.insert((ext, p, std::io::BufWriter::with_capacity(128 * 1024, f)));
        }
        if let Some((_, _, w)) = self.audio_files.get_mut(&id) {
            w.write_all(data)?;
        }
        Ok(())
    }

    /// Flushes all open stream files and writes collected `.sup` subtitle tracks.
    pub fn finish(mut self) -> std::io::Result<StreamedDemuxManifest> {
        use std::io::Write as _;

        let mut manifest = StreamedDemuxManifest {
            nav_pack_count: self.nav_pack_count,
            ..StreamedDemuxManifest::default()
        };
        if let Some((path, mut w)) = self.video_file.take() {
            w.flush()?;
            manifest.video_path = Some(path);
        }
        for (id, (ext, path, mut w)) in self.audio_files {
            if let Some((format, tail)) = self.lpcm_state.get(&id) {
                use std::io::{Seek, SeekFrom};
                if !tail.is_empty() {
                    return Err(std::io::Error::other("incomplete DVD LPCM sample group"));
                }
                let length =
                    u32::try_from(w.stream_position()? - 68).map_err(std::io::Error::other)?;
                if length % 2 != 0 {
                    w.write_all(&[0])?;
                }
                w.seek(SeekFrom::Start(0))?;
                w.write_all(&format.wave_header(length)?)?;
            }
            w.flush()?;
            manifest.audio_paths.push((id, ext, path));
        }
        for (id, (path, mut writer)) in self.spu_files {
            writer.flush()?;
            manifest.spu_paths.push((id, path));
        }
        Ok(manifest)
    }
}
