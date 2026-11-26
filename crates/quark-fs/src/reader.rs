//! Streaming, random-access ISO 9660 / UDF 1.02 DVD-Video `.iso` reader.
//!
//! Reads only the exact 2048-byte sectors needed (PVD, directories, IFO/BUPs, and
//! individual `NV_PCK` sectors) so even 8.5 GB DVD-9 images can be inspected and
//! verified in milliseconds without loading the image into RAM.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use quark_spec::SECTOR_SIZE;

/// A file or directory entry inside an ISO 9660 image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IsoEntry {
    pub name: String,
    pub lba: u32,
    pub size: u32,
    pub is_dir: bool,
}

/// Random-access DVD-Video `.iso` reader.
#[derive(Debug)]
pub struct IsoReader {
    file: File,
    pub volume_id: String,
    pub total_sectors: u32,
    pub has_udf_vrs: bool,
    pub has_udf_avdp: bool,
    pub video_ts_files: Vec<IsoEntry>,
}

impl IsoReader {
    /// Opens an `.iso` file, parses its ISO 9660 PVD & `VIDEO_TS` directory, and checks UDF 1.02 markers.
    pub fn open(path: &Path) -> io::Result<Self> {
        let mut file = File::open(path)?;
        let pvd = read_sector_raw(&mut file, 16)?;
        if pvd[0] != 1 || &pvd[1..6] != b"CD001" {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Sector 16 is not an ISO 9660 Primary Volume Descriptor (CD001)",
            ));
        }
        let volume_id = String::from_utf8_lossy(&pvd[40..72]).trim().to_string();
        let total_sectors = u32::from_le_bytes([pvd[80], pvd[81], pvd[82], pvd[83]]);

        let root_lba = u32::from_le_bytes([pvd[158], pvd[159], pvd[160], pvd[161]]);
        let root_size = u32::from_le_bytes([pvd[166], pvd[167], pvd[168], pvd[169]]);

        // Check UDF 1.02 Volume Recognition Sequence (BEA01 / NSR02 / TEA01) & Sector 256 AVDP
        let mut has_nsr02 = false;
        for sec in 17..32u32 {
            if let Ok(s) = read_sector_raw(&mut file, sec)
                && &s[1..6] == b"NSR02"
            {
                has_nsr02 = true;
                break;
            }
        }
        let has_udf_avdp = read_sector_raw(&mut file, 256).is_ok_and(|s| valid_tag(&s, 2, 256));

        let root_entries = read_iso_directory(&mut file, root_lba, root_size)?;
        let video_ts_dir = root_entries
            .iter()
            .find(|e| e.is_dir && e.name.eq_ignore_ascii_case("VIDEO_TS"))
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    "VIDEO_TS directory not found in ISO 9660 root",
                )
            })?;

        let video_ts_files = read_iso_directory(&mut file, video_ts_dir.lba, video_ts_dir.size)?
            .into_iter()
            .filter(|e| !e.is_dir)
            .collect();

        Ok(Self {
            file,
            volume_id,
            total_sectors,
            has_udf_vrs: has_nsr02,
            has_udf_avdp,
            video_ts_files,
        })
    }

    /// Checks this writer's UDF 1.02 physical-partition profile against the planned ISO extents.
    pub fn check_mastered_inventory(&mut self, layout: &crate::IsoLayout) -> io::Result<()> {
        let invalid = |msg| io::Error::new(io::ErrorKind::InvalidData, msg);
        if !self.has_udf_vrs
            || !self.has_udf_avdp
            || self.total_sectors != layout.total_sectors
            || self.file.metadata()?.len() != u64::from(layout.total_sectors) * SECTOR_SIZE as u64
        {
            return Err(invalid("invalid mastered volume or image length"));
        }
        let expected: std::collections::BTreeMap<_, _> = layout
            .file_extents
            .iter()
            .map(|(name, lba, size)| (name.clone(), (*lba, *size)))
            .collect();
        let iso: std::collections::BTreeMap<_, _> = self
            .video_ts_files
            .iter()
            .map(|e| (e.name.clone(), (e.lba, e.size)))
            .collect();
        if iso != expected || self.video_ts_files.len() != layout.file_extents.len() {
            return Err(invalid("ISO directory differs from mastering manifest"));
        }
        let anchor = read_sector_raw(&mut self.file, 256)?;
        let vds = le32(&anchor, 20);
        let mut partition = None;
        let mut fsd = None;
        for offset in 0..le32(&anchor, 16) / SECTOR_SIZE as u32 {
            let lba = vds
                .checked_add(offset)
                .ok_or_else(|| invalid("invalid VDS extent"))?;
            let sector = read_sector_raw(&mut self.file, lba)?;
            let tag = u16::from_le_bytes([sector[0], sector[1]]);
            if !valid_tag(&sector, tag, lba) {
                return Err(invalid("invalid volume descriptor tag"));
            }
            match tag {
                5 => partition = Some(le32(&sector, 188)),
                6 if sector[240..242] == [2, 1] => fsd = Some(le32(&sector, 252)),
                8 => break,
                _ => (),
            }
        }
        let part = partition.ok_or_else(|| invalid("missing UDF partition"))?;
        let fsd = fsd.ok_or_else(|| invalid("missing UDF 1.02 logical volume"))?;
        let mut descriptor = |lbn: u32, id| {
            let lba = part
                .checked_add(lbn)
                .ok_or_else(|| invalid("invalid partition address"))?;
            let bytes = read_sector_raw(&mut self.file, lba)?;
            if !valid_tag(&bytes, id, lbn) {
                return Err(invalid("invalid partition descriptor tag"));
            }
            Ok(bytes)
        };
        let fsd = descriptor(fsd, 256)?;
        let root = descriptor(le32(&fsd, 404), 261)?;
        let root_files = mastered_directory(&mut self.file, part, &root, SECTOR_SIZE)?;
        let audio_lbn = root_files
            .get("AUDIO_TS")
            .ok_or_else(|| invalid("missing UDF AUDIO_TS directory"))?;
        let audio = read_partition_fe(&mut self.file, part, *audio_lbn)?;
        if !mastered_directory(&mut self.file, part, &audio, SECTOR_SIZE)?.is_empty() {
            return Err(invalid("unexpected AUDIO_TS entry"));
        }
        let video_lbn = root_files
            .get("VIDEO_TS")
            .ok_or_else(|| invalid("missing UDF VIDEO_TS directory"))?;
        let video = read_partition_fe(&mut self.file, part, *video_lbn)?;
        let max_len = 40
            + layout
                .file_extents
                .iter()
                .map(|(n, _, _)| (39 + n.len()).next_multiple_of(4))
                .sum::<usize>();
        let entries = mastered_directory(&mut self.file, part, &video, max_len)?;
        if entries.len() != expected.len() {
            return Err(invalid("UDF directory differs from mastering manifest"));
        }
        for (name, (lba, len)) in expected {
            let lbn = entries
                .get(&name)
                .ok_or_else(|| invalid("missing file in UDF directory"))?;
            let fe = read_partition_fe(&mut self.file, part, *lbn)?;
            let length = u64::from_le_bytes(fe[56..64].try_into().unwrap());
            let ad_len = le32(&fe, 172) as usize;
            if length != u64::from(len)
                || fe[27] != 5
                || ad_len > SECTOR_SIZE - 176
                || !ad_len.is_multiple_of(8)
            {
                return Err(invalid("invalid UDF file entry"));
            }
            let mut used = 0u32;
            for ad in fe[176..176 + ad_len].as_chunks::<8>().0 {
                let size = le32(ad, 0);
                let start = part.checked_add(le32(ad, 4));
                if size == 0
                    || size >> 30 != 0
                    || !used.is_multiple_of(SECTOR_SIZE as u32)
                    || start != lba.checked_add(used / SECTOR_SIZE as u32)
                    || size > len - used
                {
                    return Err(invalid("UDF file extent differs from mastering manifest"));
                }
                used += size;
            }
            if used != len {
                return Err(invalid("incomplete UDF file allocation"));
            }
        }
        Ok(())
    }

    pub fn find_file(&self, name: &str) -> Option<&IsoEntry> {
        self.video_ts_files
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case(name))
    }

    /// Sequential VOB sectors, seeking only when a new file extent starts.
    pub fn vob_sectors(
        &mut self,
        names: &[String],
    ) -> io::Result<impl Iterator<Item = io::Result<[u8; SECTOR_SIZE]>> + '_> {
        let mut extents = names
            .iter()
            .map(|name| {
                self.find_file(name)
                    .cloned()
                    .ok_or_else(|| io::Error::other(format!("missing {name}")))
            })
            .collect::<io::Result<Vec<_>>>()?
            .into_iter();
        let mut remaining = 0;
        Ok(std::iter::from_fn(move || {
            while remaining == 0 {
                let entry = extents.next()?;
                if !(entry.size as usize).is_multiple_of(SECTOR_SIZE) {
                    return Some(Err(io::Error::other("unaligned VOB extent")));
                }
                if let Err(e) = self.sector_stream(entry.lba) {
                    return Some(Err(e));
                }
                remaining = entry.size as usize / SECTOR_SIZE;
            }
            remaining -= 1;
            let mut sector = [0; SECTOR_SIZE];
            Some(self.file.read_exact(&mut sector).map(|()| sector))
        }))
    }

    pub(crate) fn sector_stream(&mut self, lba: u32) -> io::Result<&mut File> {
        self.file
            .seek(SeekFrom::Start(u64::from(lba) * SECTOR_SIZE as u64))?;
        Ok(&mut self.file)
    }

    /// Reads an entire `VIDEO_TS` file (intended for `.IFO`/`.BUP` or small menu `.VOB`s).
    pub fn read_file(&mut self, name: &str) -> io::Result<Vec<u8>> {
        let entry = self
            .find_file(name)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("{name} not in ISO")))?
            .clone();
        self.file
            .seek(SeekFrom::Start(u64::from(entry.lba) * (SECTOR_SIZE as u64)))?;
        let mut buf = vec![0u8; entry.size as usize];
        self.file.read_exact(&mut buf)?;
        Ok(buf)
    }

    /// Reads a single 2048-byte sector at `rel_sector` across an ordered list of VOB segments
    /// (e.g., `["VTS_01_1.VOB", "VTS_01_2.VOB", ...]`) without reading the full VOBs.
    pub fn read_vob_sector(
        &mut self,
        vob_names: &[String],
        rel_sector: u32,
    ) -> io::Result<[u8; SECTOR_SIZE]> {
        let mut offset = rel_sector;
        for name in vob_names {
            let Some(entry) = self.find_file(name) else {
                continue;
            };
            let sectors = entry.size / (SECTOR_SIZE as u32);
            if offset < sectors {
                let target_lba = entry.lba + offset;
                return read_sector_raw(&mut self.file, target_lba);
            }
            offset -= sectors;
        }
        Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            format!("relative VOB sector {rel_sector} out of bounds"),
        ))
    }
}

fn le32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn valid_tag(bytes: &[u8], id: u16, location: u32) -> bool {
    if bytes.len() < 16 || bytes[..2] != id.to_le_bytes() || le32(bytes, 12) != location {
        return false;
    }
    let len = usize::from(u16::from_le_bytes([bytes[10], bytes[11]]));
    let checksum = bytes[..16]
        .iter()
        .enumerate()
        .filter(|&(i, _)| i != 4)
        .fold(0u8, |sum, (_, &b)| sum.wrapping_add(b));
    bytes[4] == checksum
        && bytes
            .get(16..16 + len)
            .is_some_and(|data| crate::udf_crc16(data).to_le_bytes() == bytes[8..10])
}

fn read_partition_fe(file: &mut File, partition: u32, lbn: u32) -> io::Result<[u8; SECTOR_SIZE]> {
    let lba = partition
        .checked_add(lbn)
        .ok_or_else(|| io::Error::other("invalid file entry address"))?;
    let fe = read_sector_raw(file, lba)?;
    if !valid_tag(&fe, 261, lbn) {
        return Err(io::Error::other("invalid UDF file entry tag"));
    }
    Ok(fe)
}

fn mastered_directory(
    file: &mut File,
    partition: u32,
    fe: &[u8; SECTOR_SIZE],
    limit: usize,
) -> io::Result<std::collections::BTreeMap<String, u32>> {
    let length = u64::from_le_bytes(fe[56..64].try_into().unwrap());
    if fe[27] != 4 || length > limit as u64 || u64::from(le32(fe, 176)) != length {
        return Err(io::Error::other("invalid UDF directory length"));
    }
    let start = le32(fe, 180);
    file.seek(SeekFrom::Start(
        (u64::from(partition) + u64::from(start)) * SECTOR_SIZE as u64,
    ))?;
    let mut buf = vec![0; length as usize];
    file.read_exact(&mut buf)?;
    let mut entries = std::collections::BTreeMap::new();
    let mut pos = 0;
    while pos < buf.len() {
        let fid = &buf[pos..];
        if fid.len() < 38 || !valid_tag(fid, 257, start + (pos / SECTOR_SIZE) as u32) {
            return Err(io::Error::other("invalid UDF directory record"));
        }
        let begin = 38 + usize::from(u16::from_le_bytes([fid[36], fid[37]]));
        let end = begin + usize::from(fid[19]);
        let name = fid
            .get(begin..end)
            .ok_or_else(|| io::Error::other("truncated UDF file identifier"))?;
        if fid[18] & 8 == 0 {
            let data = name
                .strip_prefix(&[8])
                .ok_or_else(|| io::Error::other("invalid mastered filename encoding"))?;
            let name = std::str::from_utf8(data).map_err(io::Error::other)?;
            if entries.insert(name.to_string(), le32(fid, 24)).is_some() {
                return Err(io::Error::other("duplicate UDF filename"));
            }
        }
        pos += end.next_multiple_of(4);
    }
    Ok(entries)
}

fn read_sector_raw(file: &mut File, lba: u32) -> io::Result<[u8; SECTOR_SIZE]> {
    file.seek(SeekFrom::Start(u64::from(lba) * (SECTOR_SIZE as u64)))?;
    let mut buf = [0u8; SECTOR_SIZE];
    file.read_exact(&mut buf)?;
    Ok(buf)
}

fn read_iso_directory(file: &mut File, lba: u32, size: u32) -> io::Result<Vec<IsoEntry>> {
    let mut raw = vec![0u8; size as usize];
    file.seek(SeekFrom::Start(u64::from(lba) * (SECTOR_SIZE as u64)))?;
    file.read_exact(&mut raw)?;

    let mut entries = Vec::new();
    let mut pos = 0usize;
    while pos < raw.len() {
        let rec_len = usize::from(raw[pos]);
        if rec_len == 0 {
            // Advance to next 2048-byte sector boundary
            pos = ((pos / SECTOR_SIZE) + 1) * SECTOR_SIZE;
            continue;
        }
        if pos + rec_len > raw.len() || rec_len < 34 {
            break;
        }
        let rec = &raw[pos..pos + rec_len];
        let entry_lba = u32::from_le_bytes([rec[2], rec[3], rec[4], rec[5]]);
        let entry_size = u32::from_le_bytes([rec[10], rec[11], rec[12], rec[13]]);
        let is_dir = (rec[25] & 0x02) != 0;
        let name_len = usize::from(rec[32]);
        if 33 + name_len <= rec_len {
            let name_bytes = &rec[33..33 + name_len];
            // Skip "." (0x00) and ".." (0x01)
            if name_bytes != [0x00] && name_bytes != [0x01] {
                let raw_name = String::from_utf8_lossy(name_bytes);
                let clean = raw_name
                    .split(';')
                    .next()
                    .unwrap_or(&raw_name)
                    .to_ascii_uppercase();
                entries.push(IsoEntry {
                    name: clean,
                    lba: entry_lba,
                    size: entry_size,
                    is_dir,
                });
            }
        }
        pos += rec_len;
    }
    Ok(entries)
}
