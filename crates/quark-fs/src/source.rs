//! Unified `DiscSource` abstraction over a `VIDEO_TS` directory or `.iso`/`.img` disc image.
//!
//! Eliminates duplicated ISO-vs-directory branching across the verifier, Studio bridge,
//! CLI, and VM simulator, and supports streaming sector reads for multi-GB DVD-9 VOBs.

use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use quark_spec::SECTOR_SIZE;
use quark_spec::ifo::{VmgIfo, VtsIfo};
use quark_spec::vob::{Hli, NavPack};

use crate::reader::IsoReader;

/// Unified read-only handle to a DVD-Video disc (`VIDEO_TS` directory or `.iso`/`.img`).
#[derive(Debug)]
pub enum DiscSource {
    Directory(PathBuf),
    Iso(IsoReader),
}

impl DiscSource {
    /// Opens a `.iso`/`.img` file, a `VIDEO_TS` directory, or a parent directory containing `VIDEO_TS`.
    pub fn open(path: &Path) -> io::Result<Self> {
        if path.is_file()
            && path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("iso") || e.eq_ignore_ascii_case("img"))
        {
            return Ok(Self::Iso(IsoReader::open(path)?));
        }
        let dir = if path.join("VIDEO_TS.IFO").exists() {
            path.to_path_buf()
        } else if path.join("VIDEO_TS").is_dir() {
            path.join("VIDEO_TS")
        } else if path.is_dir() {
            path.to_path_buf()
        } else {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!(
                    "not a valid VIDEO_TS directory or ISO image: {}",
                    path.display()
                ),
            ));
        };
        Ok(Self::Directory(dir))
    }

    pub fn is_iso(&self) -> bool {
        matches!(self, Self::Iso(_))
    }

    pub fn iso_reader(&self) -> Option<&IsoReader> {
        match self {
            Self::Iso(r) => Some(r),
            Self::Directory(_) => None,
        }
    }

    pub fn video_ts_dir(&self) -> Option<&Path> {
        match self {
            Self::Directory(p) => Some(p.as_path()),
            Self::Iso(_) => None,
        }
    }

    pub fn volume_id(&self) -> Option<&str> {
        match self {
            Self::Iso(r) => Some(&r.volume_id),
            Self::Directory(_) => None,
        }
    }

    pub fn has_file(&self, name: &str) -> bool {
        match self {
            Self::Iso(r) => r.find_file(name).is_some(),
            Self::Directory(dir) => dir.join(name).is_file(),
        }
    }

    pub fn file_size(&self, name: &str) -> Option<u64> {
        match self {
            Self::Iso(r) => r.find_file(name).map(|e| u64::from(e.size)),
            Self::Directory(dir) => fs::metadata(dir.join(name)).ok().map(|m| m.len()),
        }
    }

    /// Lists `(filename, byte_size)` for files in `VIDEO_TS`.
    pub fn list_files(&self) -> Vec<(String, u64)> {
        match self {
            Self::Iso(r) => r
                .video_ts_files
                .iter()
                .map(|e| (e.name.clone(), u64::from(e.size)))
                .collect(),
            Self::Directory(dir) => {
                let mut out = Vec::new();
                if let Ok(entries) = fs::read_dir(dir) {
                    for entry in entries.flatten() {
                        if let Ok(meta) = entry.metadata()
                            && meta.is_file()
                        {
                            out.push((entry.file_name().to_string_lossy().to_string(), meta.len()));
                        }
                    }
                }
                out.sort_by(|a, b| a.0.cmp(&b.0));
                out
            }
        }
    }

    /// Reads an entire `VIDEO_TS` file (suitable for `.IFO`/`.BUP` or small menu `.VOB`s).
    pub fn read_file(&mut self, name: &str) -> io::Result<Vec<u8>> {
        match self {
            Self::Iso(r) => r.read_file(name),
            Self::Directory(dir) => fs::read(dir.join(name)),
        }
    }

    /// Reads a single 2048-byte sector at `rel_sector` across an ordered list of VOB segments
    /// (e.g., `["VTS_01_1.VOB", "VTS_01_2.VOB"]`) without loading full VOBs into memory.
    pub fn read_vob_sector(
        &mut self,
        vob_names: &[String],
        rel_sector: u32,
    ) -> io::Result<[u8; SECTOR_SIZE]> {
        match self {
            Self::Iso(r) => r.read_vob_sector(vob_names, rel_sector),
            Self::Directory(dir) => {
                let mut offset = u64::from(rel_sector);
                for name in vob_names {
                    let path = dir.join(name);
                    let Ok(meta) = fs::metadata(&path) else {
                        continue;
                    };
                    let sectors = meta.len() / (SECTOR_SIZE as u64);
                    if offset < sectors {
                        let mut f = File::open(&path)?;
                        f.seek(SeekFrom::Start(offset * (SECTOR_SIZE as u64)))?;
                        let mut buf = [0u8; SECTOR_SIZE];
                        f.read_exact(&mut buf)?;
                        return Ok(buf);
                    }
                    offset -= sectors;
                }
                Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    format!("sector {rel_sector} out of range across {vob_names:?}"),
                ))
            }
        }
    }

    /// Streams an inclusive cell extent in playback order, seeking once per VOB segment.
    pub fn read_cell(
        &mut self,
        names: &[String],
        first: u32,
        last: u32,
        mut consume: impl FnMut(&[u8; SECTOR_SIZE]) -> io::Result<()>,
    ) -> io::Result<()> {
        if first > last {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "reversed VOB cell extent",
            ));
        }
        let mut base = 0u64;
        for name in names {
            let size = self
                .file_size(name)
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, name.clone()))?;
            let end = base + size / SECTOR_SIZE as u64;
            let start = u64::from(first).max(base);
            let limit = (u64::from(last) + 1).min(end);
            if start < limit {
                let mut segment;
                let stream = match self {
                    Self::Directory(dir) => {
                        segment = File::open(dir.join(name))?;
                        segment.seek(SeekFrom::Start((start - base) * SECTOR_SIZE as u64))?;
                        &mut segment
                    }
                    Self::Iso(reader) => {
                        let extent = reader.find_file(name).unwrap().lba;
                        let lba = extent
                            .checked_add((start - base) as u32)
                            .ok_or_else(|| io::Error::other("invalid VOB extent"))?;
                        reader.sector_stream(lba)?
                    }
                };
                let mut sector = [0; SECTOR_SIZE];
                for _ in start..limit {
                    stream.read_exact(&mut sector)?;
                    consume(&sector)?;
                }
            }
            if end > u64::from(last) {
                return Ok(());
            }
            base = end;
        }
        Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "cell extends past the last VOB segment",
        ))
    }

    /// Streams every 2048-byte sector across `vob_names` in order without allocating the VOB in RAM.
    pub fn for_each_vob_sector(
        &mut self,
        vob_names: &[String],
        mut f: impl FnMut(u32, &[u8; SECTOR_SIZE]),
    ) -> io::Result<()> {
        let mut rel_sector = 0u32;
        match self {
            Self::Directory(dir) => {
                let mut buf = [0u8; SECTOR_SIZE];
                for name in vob_names {
                    let path = dir.join(name);
                    let Ok(mut file) = File::open(&path) else {
                        continue;
                    };
                    let sectors = file.metadata()?.len() / (SECTOR_SIZE as u64);
                    for _ in 0..sectors {
                        file.read_exact(&mut buf)?;
                        f(rel_sector, &buf);
                        rel_sector = rel_sector.saturating_add(1);
                    }
                }
                Ok(())
            }
            Self::Iso(r) => {
                let sector_counts: Vec<(String, u32)> = vob_names
                    .iter()
                    .filter_map(|name| {
                        r.find_file(name)
                            .map(|e| (name.clone(), e.size / (SECTOR_SIZE as u32)))
                    })
                    .collect();
                for (name, count) in sector_counts {
                    let single = [name];
                    for local in 0..count {
                        let buf = r.read_vob_sector(&single, local)?;
                        f(rel_sector, &buf);
                        rel_sector = rel_sector.saturating_add(1);
                    }
                }
                Ok(())
            }
        }
    }

    /// Parses `VIDEO_TS.IFO`.
    pub fn read_vmg_ifo(&mut self) -> Result<VmgIfo, String> {
        let bytes = self
            .read_file("VIDEO_TS.IFO")
            .map_err(|e| format!("read VIDEO_TS.IFO: {e}"))?;
        VmgIfo::parse(&bytes).map_err(|e| format!("parse VIDEO_TS.IFO: {e}"))
    }

    /// Parses `VTS_{vts:02}_0.IFO`.
    pub fn read_vts_ifo(&mut self, vts: u16) -> Result<VtsIfo, String> {
        let name = format!("VTS_{vts:02}_0.IFO");
        let bytes = self
            .read_file(&name)
            .map_err(|e| format!("read {name}: {e}"))?;
        VtsIfo::parse(&bytes).map_err(|e| format!("parse {name}: {e}"))
    }

    /// Scans the first 256 sectors of a menu VOB for the first `NavPack` carrying an active `Hli`.
    pub fn first_hli(&mut self, vob_name: &str) -> Option<Hli> {
        let size = self.file_size(vob_name)?;
        let sectors = (size / (SECTOR_SIZE as u64)).min(256) as u32;
        let names = [vob_name.to_string()];
        for sec in 0..sectors {
            let Ok(buf) = self.read_vob_sector(&names, sec) else {
                break;
            };
            if let Ok(nav) = NavPack::parse(&buf)
                && nav.pci.hli.gi.hli_ss != 0
            {
                return Some(nav.pci.hli);
            }
        }
        None
    }
}
