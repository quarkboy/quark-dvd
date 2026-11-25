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
                && (&s[1..6] == b"NSR02" || &s[1..6] == b"NSR03")
            {
                has_nsr02 = true;
                break;
            }
        }
        let has_udf_avdp =
            read_sector_raw(&mut file, 256).is_ok_and(|s| u16::from_le_bytes([s[0], s[1]]) == 2);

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

    pub fn find_file(&self, name: &str) -> Option<&IsoEntry> {
        self.video_ts_files
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case(name))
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
