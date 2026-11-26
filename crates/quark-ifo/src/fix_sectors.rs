//! Sector layout planning for directory mastering and in-place IFO pointer repair.
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use quark_spec::ifo::{VmgIfo, VtsIfo};
use quark_spec::{ECC_BLOCK_SECTORS, SECTOR_SIZE};

#[derive(Debug, Default, Clone)]
pub struct FixSectorsReport {
    pub changes: Vec<String>,
    pub files_updated: usize,
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

struct Domain {
    base: String,
    ifo: Vec<u8>,
    vobs: Vec<(String, u32)>,
    gap: u32,
    sectors: u32,
    changed: bool,
}

fn sector_count(size: u64) -> io::Result<u32> {
    if size == 0 || !size.is_multiple_of(SECTOR_SIZE as u64) {
        return Err(invalid(format!(
            "Expected sector-aligned DVD file, got {size} bytes"
        )));
    }
    u32::try_from(size / SECTOR_SIZE as u64).map_err(io::Error::other)
}

impl Domain {
    fn read(dir: &Path, nr: u16, changes: &mut Vec<String>) -> io::Result<Self> {
        let base = if nr == 0 {
            "VIDEO_TS".to_string()
        } else {
            format!("VTS_{nr:02}_0")
        };
        let ifo = fs::read(dir.join(format!("{base}.IFO")))?;
        let ifo_sectors = sector_count(ifo.len() as u64)?;
        let mut vobs = Vec::new();
        let mut menu = 0;
        let mut used = ifo_sectors;
        let mut missing_title_segment = false;
        for seg in 0..=if nr == 0 { 0 } else { 9 } {
            let name = if seg == 0 {
                format!("{base}.VOB")
            } else {
                format!("VTS_{nr:02}_{seg}.VOB")
            };
            match fs::metadata(dir.join(&name)) {
                Ok(entry) => {
                    if missing_title_segment {
                        return Err(invalid(format!("Missing segment before {name}")));
                    }
                    if !entry.is_file() {
                        return Err(invalid(format!(
                            "invalid VOB segment {name} ({} bytes)",
                            entry.len()
                        )));
                    }
                    let sectors = sector_count(entry.len())?;
                    used = used
                        .checked_add(sectors)
                        .ok_or_else(|| invalid("DVD sector count overflow"))?;
                    if seg == 0 {
                        menu = sectors;
                    }
                    vobs.push((name, sectors));
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    missing_title_segment |= seg > 0;
                }
                Err(e) => return Err(e),
            }
        }
        let gap = ECC_BLOCK_SECTORS.saturating_sub(used);
        let sectors = used
            .checked_add(gap)
            .and_then(|n| n.checked_add(ifo_sectors))
            .ok_or_else(|| invalid("DVD sector count overflow"))?;
        if nr != 0 {
            VtsIfo::parse(&ifo).map_err(io::Error::other)?;
        }
        let mut domain = Self {
            base,
            ifo,
            vobs,
            gap,
            sectors,
            changed: false,
        };
        domain.patch(0x0c, sectors - 1, "last_sector", changes)?;
        domain.patch(
            0xc0,
            if menu > 0 { ifo_sectors } else { 0 },
            "menu_vobs_sector",
            changes,
        )?;
        if nr != 0 {
            let title_start = if used > ifo_sectors + menu {
                ifo_sectors + menu
            } else {
                0
            };
            domain.patch(0xc4, title_start, "vtstt_vobs_sector", changes)?;
        }
        Ok(domain)
    }

    fn patch(
        &mut self,
        offset: usize,
        value: u32,
        field: &str,
        changes: &mut Vec<String>,
    ) -> io::Result<()> {
        let dst = self
            .ifo
            .get_mut(offset..offset + 4)
            .ok_or_else(|| invalid("IFO field outside file"))?;
        let old = u32::from_be_bytes((&*dst).try_into().unwrap());
        if old != value {
            changes.push(format!("{}.IFO: {field} {old} -> {value}", self.base));
            dst.copy_from_slice(&value.to_be_bytes());
            self.changed = true;
        }
        Ok(())
    }
}

struct DirectoryPlan {
    dir: PathBuf,
    domains: Vec<Domain>,
    changes: Vec<String>,
}

impl DirectoryPlan {
    fn read(path: &Path) -> io::Result<Self> {
        let dir = if path.join("VIDEO_TS.IFO").try_exists()? {
            path.to_owned()
        } else {
            path.join("VIDEO_TS")
        };
        let mut changes = Vec::new();
        let mut manager = Domain::read(&dir, 0, &mut changes)?;
        let vmg = VmgIfo::parse(&manager.ifo).map_err(io::Error::other)?;
        let mut domains = Vec::new();
        let mut starts = Vec::new();
        let mut sectors = manager.sectors;
        for nr in 1..=vmg.nr_of_title_sets {
            let domain = Domain::read(&dir, nr, &mut changes)?;
            starts.push(sectors);
            sectors = sectors
                .checked_add(domain.sectors)
                .ok_or_else(|| invalid("DVD sector count overflow"))?;
            domains.push(domain);
        }
        let table = u64::from(u32::from_be_bytes(
            manager.ifo[0xc4..0xc8].try_into().unwrap(),
        )) * SECTOR_SIZE as u64;
        for (idx, title) in vmg.titles.iter().enumerate() {
            let start = title
                .vts_nr
                .checked_sub(1)
                .and_then(|nr| starts.get(usize::from(nr)))
                .ok_or_else(|| invalid(format!("Invalid title set {}", title.vts_nr)))?;
            // TT_SRPT header is 8 bytes, each title entry 12 bytes with its sector at +8.
            let offset = usize::try_from(table + 16 + idx as u64 * 12).map_err(io::Error::other)?;
            manager.patch(
                offset,
                *start,
                &format!("TT_SRPT[{}].vts_start_sector", idx + 1),
                &mut changes,
            )?;
        }
        domains.insert(0, manager);
        Ok(Self {
            dir,
            domains,
            changes,
        })
    }
}

/// One file in DVD physical order. Navigation bytes include planned pointer repairs.
#[derive(Debug)]
pub enum MasteringPayload {
    Navigation(Vec<u8>),
    Vob(PathBuf),
}

#[derive(Debug)]
pub struct MasteringFile {
    pub name: String,
    pub size: u32,
    pub pre_gap_sectors: u32,
    pub payload: MasteringPayload,
}

impl MasteringFile {
    pub fn write_to(&self, writer: &mut impl Write) -> io::Result<()> {
        match &self.payload {
            MasteringPayload::Navigation(bytes) => writer.write_all(bytes),
            MasteringPayload::Vob(path) => {
                let mut input = fs::File::open(path)?;
                if input.metadata()?.len() != u64::from(self.size)
                    || io::copy(&mut input, writer)? != u64::from(self.size)
                {
                    return Err(invalid(format!("{} changed during mastering", self.name)));
                }
                Ok(())
            }
        }
    }
}

/// Plans directory mastering without loading VOB payloads or modifying the input.
pub fn plan_mastering_files(path: &Path) -> io::Result<Vec<MasteringFile>> {
    let plan = DirectoryPlan::read(path)?;
    let mut files = Vec::new();
    for domain in plan.domains {
        let size = u32::try_from(domain.ifo.len()).map_err(io::Error::other)?;
        files.push(MasteringFile {
            name: format!("{}.IFO", domain.base),
            size,
            pre_gap_sectors: 0,
            payload: MasteringPayload::Navigation(domain.ifo.clone()),
        });
        for (name, sectors) in domain.vobs {
            let size = sectors
                .checked_mul(SECTOR_SIZE as u32)
                .ok_or_else(|| invalid("VOB exceeds the ISO file size limit"))?;
            files.push(MasteringFile {
                payload: MasteringPayload::Vob(plan.dir.join(&name)),
                name,
                size,
                pre_gap_sectors: 0,
            });
        }
        files.push(MasteringFile {
            name: format!("{}.BUP", domain.base),
            size,
            pre_gap_sectors: domain.gap,
            payload: MasteringPayload::Navigation(domain.ifo),
        });
    }
    Ok(files)
}

struct StagedFile(PathBuf);

impl Drop for StagedFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn stage(target: &Path, bytes: &[u8]) -> io::Result<StagedFile> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    loop {
        let path = target.with_extension(format!(
            "{}.{}.tmp",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        match fs::File::create_new(&path) {
            Ok(mut file) => {
                let staged = StagedFile(path);
                file.write_all(bytes)?;
                if let Ok(meta) = fs::metadata(target) {
                    file.set_permissions(meta.permissions())?;
                }
                file.sync_all()?;
                return Ok(staged);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e),
        }
    }
}

/// Preserves unmodeled IFO tables and replaces only files whose bytes need to change.
pub fn fix_vts_sectors(path: &Path) -> io::Result<FixSectorsReport> {
    let plan = DirectoryPlan::read(path)?;
    let mut pending = Vec::new();
    for domain in &plan.domains {
        let bup = plan.dir.join(format!("{}.BUP", domain.base));
        let needs_backup = match fs::read(&bup) {
            Ok(bytes) => bytes != domain.ifo,
            Err(e) if e.kind() == io::ErrorKind::NotFound => true,
            Err(e) => return Err(e),
        };
        if domain.changed {
            let ifo = bup.with_extension("IFO");
            pending.push((stage(&ifo, &domain.ifo)?, ifo));
        }
        if needs_backup {
            pending.push((stage(&bup, &domain.ifo)?, bup));
        }
    }
    let files_updated = pending.len();
    for (staged, target) in pending {
        fs::rename(&staged.0, target)?;
    }
    Ok(FixSectorsReport {
        changes: plan.changes,
        files_updated,
    })
}
