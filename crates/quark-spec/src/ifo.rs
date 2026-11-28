//! `VIDEO_TS.IFO` (`VmgIfo`) and `VTS_xx_0.IFO` (`VtsIfo`) binary parsers and serializers.

use crate::io::{Reader, Writer};
use crate::pgc::Pgc;
use crate::types::{AudioAttributes, SubpictureAttributes, VideoAttributes};
use crate::{DVD_SPEC_VERSION_1_1, DVD_VMG_ID, DVD_VTS_ID, SECTOR_SIZE, SpecError, SpecResult};

/// Entry in `TT_SRPT` (Title Search Pointer Table in `VIDEO_TS.IFO`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TitleInfo {
    /// Playback type byte (`PB_TY`): multi-PGC, random/shuffle, jump/link/call flags.
    pub playback_type: u8,
    pub nr_of_angles: u8,
    pub nr_of_ptts: u16,
    pub parental_id: u16,
    /// 1-based Video Title Set number (`1..=99`).
    pub vts_nr: u8,
    /// 1-based Title number within that VTS.
    pub vts_title_nr: u8,
    /// Start sector of the VTS (`VTS_xx_0.IFO`) relative to the start of `VIDEO_TS.IFO`.
    pub vts_start_sector: u32,
}

impl TitleInfo {
    pub fn parse(r: &mut Reader<'_>) -> SpecResult<Self> {
        let playback_type = r.read_u8("TitleInfo.playback_type")?;
        let nr_of_angles = r.read_u8("TitleInfo.nr_of_angles")?;
        let nr_of_ptts = r.read_u16("TitleInfo.nr_of_ptts")?;
        let parental_id = r.read_u16("TitleInfo.parental_id")?;
        let vts_nr = r.read_u8("TitleInfo.vts_nr")?;
        let vts_title_nr = r.read_u8("TitleInfo.vts_title_nr")?;
        let vts_start_sector = r.read_u32("TitleInfo.vts_start_sector")?;
        Ok(Self {
            playback_type,
            nr_of_angles,
            nr_of_ptts,
            parental_id,
            vts_nr,
            vts_title_nr,
            vts_start_sector,
        })
    }

    pub fn write(&self, w: &mut Writer) {
        w.write_u8(self.playback_type);
        w.write_u8(self.nr_of_angles);
        w.write_u16(self.nr_of_ptts);
        w.write_u16(self.parental_id);
        w.write_u8(self.vts_nr);
        w.write_u8(self.vts_title_nr);
        w.write_u32(self.vts_start_sector);
    }
}

/// Entry in a PGC Information Table (`PGCIT` — used for both menu LUs and `VTS_PGCIT`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PgcEntry {
    /// Entry PGC flag (bit 7) + Menu ID (bits 0..3) or Title number (bits 0..6).
    pub category_byte0: u8,
    pub block_mode: u8,
    pub parental_mask: u16,
    pub pgc: Pgc,
}

impl PgcEntry {
    pub fn is_entry_pgc(&self) -> bool {
        (self.category_byte0 & 0x80) != 0
    }

    pub fn menu_id(&self) -> u8 {
        self.category_byte0 & 0x0F
    }

    pub fn title_nr(&self) -> u8 {
        self.category_byte0 & 0x7F
    }
}

/// A PGC Information Table (`PGCIT`).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Pgcit {
    pub entries: Vec<PgcEntry>,
}

impl Pgcit {
    pub fn parse(data: &[u8]) -> SpecResult<Self> {
        let mut r = Reader::new(data);
        let nr_entries = usize::from(r.read_u16("Pgcit.nr_entries")?);
        let _reserved = r.read_u16("Pgcit.reserved")?;
        let _last_byte = r.read_u32("Pgcit.last_byte")?;

        let mut srp = Vec::with_capacity(nr_entries);
        for _ in 0..nr_entries {
            let category_byte0 = r.read_u8("Pgcit.category_byte0")?;
            let block_mode = r.read_u8("Pgcit.block_mode")?;
            let parental_mask = r.read_u16("Pgcit.parental_mask")?;
            let offset = r.read_u32("Pgcit.pgc_offset")? as usize;
            srp.push((category_byte0, block_mode, parental_mask, offset));
        }

        let mut entries = Vec::with_capacity(nr_entries);
        for (category_byte0, block_mode, parental_mask, offset) in srp {
            if offset >= data.len() {
                return Err(SpecError::OutOfBounds {
                    context: "Pgcit.pgc_offset",
                    offset,
                    len: data.len(),
                });
            }
            let pgc = Pgc::parse(&data[offset..])?;
            entries.push(PgcEntry {
                category_byte0,
                block_mode,
                parental_mask,
                pgc,
            });
        }
        Ok(Self { entries })
    }

    pub fn serialize(&self) -> SpecResult<Vec<u8>> {
        let mut w = Writer::new();
        w.write_u16(self.entries.len() as u16);
        w.write_u16(0);
        w.write_u32(0); // last_byte patched below

        let srp_start = w.len();
        for entry in &self.entries {
            w.write_u8(entry.category_byte0);
            w.write_u8(entry.block_mode);
            w.write_u16(entry.parental_mask);
            w.write_u32(0); // offset patched below
        }

        for (i, entry) in self.entries.iter().enumerate() {
            let pgc_offset = w.len() as u32;
            w.patch_u32(srp_start + i * 8 + 4, pgc_offset);
            let pgc_bytes = entry.pgc.serialize()?;
            w.write_bytes(&pgc_bytes);
        }

        let last_byte = w.len().saturating_sub(1) as u32;
        w.patch_u32(4, last_byte);
        Ok(w.into_vec())
    }
}

/// Language Unit inside `VMGM_PGCI_UT` or `VTSM_PGCI_UT`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuLanguageUnit {
    pub language_code: [u8; 2],
    pub menu_existence: u8,
    pub pgcit: Pgcit,
}

/// Multi-language Menu PGC Information Unit Table (`PGCI_UT`).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct PgciUt {
    pub units: Vec<MenuLanguageUnit>,
}

impl PgciUt {
    pub fn parse(data: &[u8]) -> SpecResult<Self> {
        let mut r = Reader::new(data);
        let nr_lus = usize::from(r.read_u16("PgciUt.nr_lus")?);
        let _reserved = r.read_u16("PgciUt.reserved")?;
        let _last_byte = r.read_u32("PgciUt.last_byte")?;

        let mut headers = Vec::with_capacity(nr_lus);
        for _ in 0..nr_lus {
            let language_code = r.read_array::<2>("PgciUt.lang")?;
            let _reserved2 = r.read_u8("PgciUt.reserved2")?;
            let menu_existence = r.read_u8("PgciUt.menu_existence")?;
            let offset = r.read_u32("PgciUt.lu_offset")? as usize;
            headers.push((language_code, menu_existence, offset));
        }

        let mut units = Vec::with_capacity(nr_lus);
        for (language_code, menu_existence, offset) in headers {
            if offset >= data.len() {
                return Err(SpecError::OutOfBounds {
                    context: "PgciUt.lu_offset",
                    offset,
                    len: data.len(),
                });
            }
            let pgcit = Pgcit::parse(&data[offset..])?;
            units.push(MenuLanguageUnit {
                language_code,
                menu_existence,
                pgcit,
            });
        }
        Ok(Self { units })
    }

    pub fn serialize(&self) -> SpecResult<Vec<u8>> {
        let mut w = Writer::new();
        w.write_u16(self.units.len() as u16);
        w.write_u16(0);
        w.write_u32(0); // last_byte

        let hdr_start = w.len();
        for unit in &self.units {
            w.write_bytes(&unit.language_code);
            w.write_u8(0);
            w.write_u8(unit.menu_existence);
            w.write_u32(0); // offset
        }

        for (i, unit) in self.units.iter().enumerate() {
            let offset = w.len() as u32;
            w.patch_u32(hdr_start + i * 8 + 4, offset);
            let pgcit_bytes = unit.pgcit.serialize()?;
            w.write_bytes(&pgcit_bytes);
        }

        let last_byte = w.len().saturating_sub(1) as u32;
        w.patch_u32(4, last_byte);
        Ok(w.into_vec())
    }
}

/// 12-byte Cell Address Entry inside `C_ADT`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellAddrEntry {
    pub vob_id: u16,
    pub cell_id: u8,
    pub start_sector: u32,
    pub last_sector: u32,
}

/// Cell Address Table (`VMGM_C_ADT`, `VTSM_C_ADT`, `VTS_C_ADT`).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct CellAddrTable {
    pub nr_of_vobs: u16,
    pub cells: Vec<CellAddrEntry>,
}

impl CellAddrTable {
    pub fn parse(data: &[u8]) -> SpecResult<Self> {
        let mut r = Reader::new(data);
        let nr_of_vobs = r.read_u16("CellAddrTable.nr_of_vobs")?;
        let _reserved = r.read_u16("CellAddrTable.reserved")?;
        let last_byte = r.read_u32("CellAddrTable.last_byte")? as usize;
        if last_byte < 7 || last_byte >= data.len() {
            return Err(SpecError::OutOfBounds {
                context: "CellAddrTable.last_byte",
                offset: last_byte,
                len: data.len(),
            });
        }
        let table_bytes = last_byte + 1 - 8;
        let count = table_bytes / 12;
        let mut cells = Vec::with_capacity(count);
        for _ in 0..count {
            let vob_id = r.read_u16("CellAddrEntry.vob_id")?;
            let cell_id = r.read_u8("CellAddrEntry.cell_id")?;
            let _zero = r.read_u8("CellAddrEntry.zero")?;
            let start_sector = r.read_u32("CellAddrEntry.start_sector")?;
            let last_sector = r.read_u32("CellAddrEntry.last_sector")?;
            cells.push(CellAddrEntry {
                vob_id,
                cell_id,
                start_sector,
                last_sector,
            });
        }
        Ok(Self { nr_of_vobs, cells })
    }

    pub fn serialize(&self) -> Vec<u8> {
        let mut w = Writer::with_capacity(8 + self.cells.len() * 12);
        let last_byte = (8 + self.cells.len() * 12).saturating_sub(1) as u32;
        w.write_u16(self.nr_of_vobs);
        w.write_u16(0);
        w.write_u32(last_byte);
        for c in &self.cells {
            w.write_u16(c.vob_id);
            w.write_u8(c.cell_id);
            w.write_u8(0);
            w.write_u32(c.start_sector);
            w.write_u32(c.last_sector);
        }
        w.into_vec()
    }
}

/// VOBU Address Map (`VMGM_VOBU_ADMAP`, `VTSM_VOBU_ADMAP`, `VTS_VOBU_ADMAP`).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct VobuAddrMap {
    pub vobu_start_sectors: Vec<u32>,
}

impl VobuAddrMap {
    pub fn parse(data: &[u8]) -> SpecResult<Self> {
        let mut r = Reader::new(data);
        let last_byte = r.read_u32("VobuAddrMap.last_byte")? as usize;
        if last_byte < 3 || last_byte >= data.len() {
            return Err(SpecError::OutOfBounds {
                context: "VobuAddrMap.last_byte",
                offset: last_byte,
                len: data.len(),
            });
        }
        let count = (last_byte + 1 - 4) / 4;
        let mut vobu_start_sectors = Vec::with_capacity(count);
        for _ in 0..count {
            vobu_start_sectors.push(r.read_u32("VobuAddrMap.sector")?);
        }
        Ok(Self { vobu_start_sectors })
    }

    pub fn serialize(&self) -> Vec<u8> {
        let mut w = Writer::with_capacity(4 + self.vobu_start_sectors.len() * 4);
        let last_byte = (4 + self.vobu_start_sectors.len() * 4).saturating_sub(1) as u32;
        w.write_u32(last_byte);
        for &sector in &self.vobu_start_sectors {
            w.write_u32(sector);
        }
        w.into_vec()
    }
}

/// Part-of-Title (Chapter) entry in `VTS_PTT_SRPT`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PttEntry {
    pub pgcn: u16,
    pub pgn: u16,
}

/// `VTS_PTT_SRPT`: Chapters per VTS title.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct VtsPttSrpt {
    pub titles: Vec<Vec<PttEntry>>,
}

impl VtsPttSrpt {
    pub fn parse(data: &[u8]) -> SpecResult<Self> {
        let mut r = Reader::new(data);
        let nr_titles = usize::from(r.read_u16("VtsPttSrpt.nr_titles")?);
        let _reserved = r.read_u16("VtsPttSrpt.reserved")?;
        let last_byte = r.read_u32("VtsPttSrpt.last_byte")? as usize;
        if last_byte >= data.len() {
            return Err(SpecError::OutOfBounds {
                context: "VtsPttSrpt.last_byte",
                offset: last_byte,
                len: data.len(),
            });
        }
        let mut offsets = Vec::with_capacity(nr_titles);
        for _ in 0..nr_titles {
            offsets.push(r.read_u32("VtsPttSrpt.title_offset")? as usize);
        }
        let mut titles = Vec::with_capacity(nr_titles);
        for (idx, &start) in offsets.iter().enumerate() {
            let end = if idx + 1 < offsets.len() {
                offsets[idx + 1]
            } else {
                last_byte + 1
            };
            if start > end || end > data.len() {
                return Err(SpecError::OutOfBounds {
                    context: "VtsPttSrpt.slice",
                    offset: end,
                    len: data.len(),
                });
            }
            let mut tr = Reader::new(&data[start..end]);
            let count = (end - start) / 4;
            let mut ptts = Vec::with_capacity(count);
            for _ in 0..count {
                let pgcn = tr.read_u16("PttEntry.pgcn")?;
                let pgn = tr.read_u16("PttEntry.pgn")?;
                ptts.push(PttEntry { pgcn, pgn });
            }
            titles.push(ptts);
        }
        Ok(Self { titles })
    }

    pub fn serialize(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.write_u16(self.titles.len() as u16);
        w.write_u16(0);
        w.write_u32(0); // last_byte

        let offsets_pos = w.len();
        for _ in &self.titles {
            w.write_u32(0);
        }
        for (i, ptts) in self.titles.iter().enumerate() {
            let off = w.len() as u32;
            w.patch_u32(offsets_pos + i * 4, off);
            for ptt in ptts {
                w.write_u16(ptt.pgcn);
                w.write_u16(ptt.pgn);
            }
        }
        let last_byte = w.len().saturating_sub(1) as u32;
        w.patch_u32(4, last_byte);
        w.into_vec()
    }
}

/// `VTS_TMAPTI` Time Map entry for one PGC.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct TimeMap {
    /// Time interval in seconds (typically 1..=5).
    pub time_unit: u8,
    /// Sector offsets (bit 31 = discontinuity flag).
    pub entries: Vec<u32>,
}

/// `VTS_TMAPTI` Time Map Table.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct VtsTmapti {
    pub maps: Vec<TimeMap>,
}

impl VtsTmapti {
    pub fn parse(data: &[u8]) -> SpecResult<Self> {
        let mut r = Reader::new(data);
        let nr_maps = usize::from(r.read_u16("VtsTmapti.nr_maps")?);
        let _reserved = r.read_u16("VtsTmapti.reserved")?;
        let _last_byte = r.read_u32("VtsTmapti.last_byte")?;
        let mut offsets = Vec::with_capacity(nr_maps);
        for _ in 0..nr_maps {
            offsets.push(r.read_u32("VtsTmapti.offset")? as usize);
        }
        let mut maps = Vec::with_capacity(nr_maps);
        for off in offsets {
            if off >= data.len() {
                return Err(SpecError::OutOfBounds {
                    context: "VtsTmapti.map_offset",
                    offset: off,
                    len: data.len(),
                });
            }
            let mut mr = Reader::new(&data[off..]);
            let time_unit = mr.read_u8("TimeMap.time_unit")?;
            let _zero = mr.read_u8("TimeMap.zero")?;
            let nr_entries = usize::from(mr.read_u16("TimeMap.nr_entries")?);
            let mut entries = Vec::with_capacity(nr_entries);
            for _ in 0..nr_entries {
                entries.push(mr.read_u32("TimeMap.entry")?);
            }
            maps.push(TimeMap { time_unit, entries });
        }
        Ok(Self { maps })
    }

    pub fn serialize(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.write_u16(self.maps.len() as u16);
        w.write_u16(0);
        w.write_u32(0); // last_byte

        let off_pos = w.len();
        for _ in &self.maps {
            w.write_u32(0);
        }
        for (i, map) in self.maps.iter().enumerate() {
            let off = w.len() as u32;
            w.patch_u32(off_pos + i * 4, off);
            w.write_u8(map.time_unit);
            w.write_u8(0);
            w.write_u16(map.entries.len() as u16);
            for &entry in &map.entries {
                w.write_u32(entry);
            }
        }
        let last_byte = w.len().saturating_sub(1) as u32;
        w.patch_u32(4, last_byte);
        w.into_vec()
    }
}

/// One country's 8-level parental management bitmask table inside `PTL_MAIT`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PtlMaitCountry {
    /// Two-letter ISO-3166 country code (e.g. `*b"US"`, `*b"GB"`, `*b"JP"`).
    pub country_code: [u8; 2],
    /// 8 parental levels (index 0 = level 8 / highest, index 7 = level 1 / lowest).
    /// Each level holds `(1 + nr_of_vtss)` `u16` bitmasks: `[vmg_mask, vts_1_mask, ..., vts_n_mask]`.
    pub level_masks: [Vec<u16>; 8],
}

/// `PTL_MAIT` — Parental Management Information Table in `VIDEO_TS.IFO`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PtlMait {
    pub nr_of_vtss: u16,
    pub countries: Vec<PtlMaitCountry>,
}

impl PtlMait {
    /// Builds a standard single-country `PTL_MAIT` where each level `L` (`1..=8`) allows
    /// titles with parental level `<= L` (bitmask `(1u16 << L) - 1`).
    pub fn standard_country(country_code: [u8; 2], nr_of_vtss: u16) -> Self {
        let slots = 1 + usize::from(nr_of_vtss);
        let level_masks: [Vec<u16>; 8] = std::array::from_fn(|idx| {
            let level = 8 - idx; // idx 0 => level 8, idx 7 => level 1
            let mask = ((1u32 << level) - 1) as u16;
            vec![mask; slots]
        });
        Self {
            nr_of_vtss,
            countries: vec![PtlMaitCountry {
                country_code,
                level_masks,
            }],
        }
    }

    pub fn parse(data: &[u8]) -> SpecResult<Self> {
        let mut r = Reader::new(data);
        let nr_countries = usize::from(r.read_u16("PTL_MAIT.nr_of_countries")?);
        let nr_of_vtss = r.read_u16("PTL_MAIT.nr_of_vtss")?;
        let _last_byte = r.read_u32("PTL_MAIT.last_byte")?;
        let mut headers = Vec::with_capacity(nr_countries);
        for _ in 0..nr_countries {
            let country_code = r.read_array::<2>("PTL_MAIT.country_code")?;
            let _reserved1 = r.read_u16("PTL_MAIT.reserved1")?;
            let start_byte = usize::from(r.read_u16("PTL_MAIT.pf_ptl_mai_start_byte")?);
            let _reserved2 = r.read_u16("PTL_MAIT.reserved2")?;
            headers.push((country_code, start_byte));
        }
        let slots = 1 + usize::from(nr_of_vtss);
        let mut countries = Vec::with_capacity(nr_countries);
        for (country_code, start_byte) in headers {
            let mut cr = r.sub_reader(start_byte, "PTL_MAIT.pf_ptl_mai")?;
            let mut levels: Vec<Vec<u16>> = Vec::with_capacity(8);
            for _ in 0..8 {
                let mut row = Vec::with_capacity(slots);
                for _ in 0..slots {
                    row.push(cr.read_u16("PTL_MAIT.mask")?);
                }
                levels.push(row);
            }
            let level_masks: [Vec<u16>; 8] = levels.try_into().unwrap();
            countries.push(PtlMaitCountry {
                country_code,
                level_masks,
            });
        }
        Ok(Self {
            nr_of_vtss,
            countries,
        })
    }

    pub fn serialize(&self) -> Vec<u8> {
        let nr_countries = self.countries.len();
        let slots = 1 + usize::from(self.nr_of_vtss);
        let mut w = Writer::with_capacity(8 + nr_countries * (8 + 8 * slots * 2));
        w.write_u16(nr_countries as u16);
        w.write_u16(self.nr_of_vtss);
        w.write_u32(0); // last_byte patched at end
        let hdr_start = w.len();
        for c in &self.countries {
            w.write_bytes(&c.country_code);
            w.write_u16(0);
            w.write_u16(0); // pf_ptl_mai_start_byte patched below
            w.write_u16(0);
        }
        for (idx, c) in self.countries.iter().enumerate() {
            let start_off = w.len() as u16;
            w.patch_u16(hdr_start + idx * 8 + 4, start_off);
            for row in &c.level_masks {
                for s in 0..slots {
                    w.write_u16(row.get(s).copied().unwrap_or(0));
                }
            }
        }
        let last_byte = w.len().saturating_sub(1) as u32;
        w.patch_u32(4, last_byte);
        w.into_vec()
    }
}

/// Complete parsed `VIDEO_TS.IFO` (`VMG`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VmgIfo {
    pub vmg_last_sector: u32,
    pub vmgi_last_sector: u32,
    pub spec_version: u16,
    pub vmg_category: u32,
    pub nbr_of_volumes: u16,
    pub volume_number: u16,
    pub disc_side: u8,
    pub nr_of_title_sets: u16,
    pub provider_id: [u8; 32],
    pub vmg_pos_code: u64,
    pub vmgm_vobs_sector: u32,
    pub vmgm_video_attr: VideoAttributes,
    pub vmgm_audio_attr: Option<AudioAttributes>,
    pub vmgm_subp_attr: Option<SubpictureAttributes>,
    pub first_play_pgc: Pgc,
    pub titles: Vec<TitleInfo>,
    pub vmgm_pgci_ut: Option<PgciUt>,
    pub ptl_mait: Option<PtlMait>,
    pub vmgm_c_adt: Option<CellAddrTable>,
    pub vmgm_vobu_admap: Option<VobuAddrMap>,
}

impl VmgIfo {
    pub fn parse(data: &[u8]) -> SpecResult<Self> {
        if data.len() < SECTOR_SIZE {
            return Err(SpecError::UnexpectedEof {
                context: "VmgIfo",
                offset: 0,
                needed: SECTOR_SIZE,
                available: data.len(),
            });
        }
        let mut r = Reader::new(data);
        let magic = r.read_array::<12>("VmgIfo.magic")?;
        if &magic != DVD_VMG_ID {
            return Err(SpecError::InvalidMagic {
                context: "VmgIfo.magic",
                expected: "DVDVIDEO-VMG",
                actual: magic.to_vec(),
            });
        }
        let vmg_last_sector = r.read_u32("VmgIfo.vmg_last_sector")?;
        r.seek(0x01C, "VmgIfo.vmgi_last_sector")?;
        let vmgi_last_sector = r.read_u32("VmgIfo.vmgi_last_sector")?;
        let spec_version = r.read_u16("VmgIfo.spec_version")?;
        let vmg_category = r.read_u32("VmgIfo.vmg_category")?;
        let nbr_of_volumes = r.read_u16("VmgIfo.nbr_of_volumes")?;
        let volume_number = r.read_u16("VmgIfo.volume_number")?;
        let disc_side = r.read_u8("VmgIfo.disc_side")?;

        r.seek(0x03E, "VmgIfo.nr_of_title_sets")?;
        let nr_of_title_sets = r.read_u16("VmgIfo.nr_of_title_sets")?;
        let provider_id = r.read_array::<32>("VmgIfo.provider_id")?;
        let vmg_pos_code = r.read_u64("VmgIfo.vmg_pos_code")?;

        r.seek(0x084, "VmgIfo.fp_pgc_offset")?;
        let fp_pgc_offset = r.read_u32("VmgIfo.fp_pgc_offset")? as usize;

        r.seek(0x0C0, "VmgIfo.pointers")?;
        let vmgm_vobs_sector = r.read_u32("VmgIfo.vmgm_vobs")?;
        let tt_srpt_sector = r.read_u32("VmgIfo.tt_srpt")? as usize;
        let vmgm_pgci_ut_sector = r.read_u32("VmgIfo.vmgm_pgci_ut")? as usize;
        let ptl_mait_sector = r.read_u32("VmgIfo.ptl_mait")? as usize;
        let _vts_atrt_sector = r.read_u32("VmgIfo.vts_atrt")?;
        let _txtdt_mgi_sector = r.read_u32("VmgIfo.txtdt_mgi")?;
        let vmgm_c_adt_sector = r.read_u32("VmgIfo.vmgm_c_adt")? as usize;
        let vmgm_vobu_admap_sector = r.read_u32("VmgIfo.vmgm_vobu_admap")? as usize;

        r.seek(0x100, "VmgIfo.vmgm_video_attr")?;
        let vmgm_video_attr = VideoAttributes::parse(&mut r)?;
        let nr_audio = r.read_u16("VmgIfo.nr_vmgm_audio")?;
        let vmgm_audio_attr = if nr_audio > 0 {
            Some(AudioAttributes::parse(&mut r)?)
        } else {
            None
        };
        r.seek(0x154, "VmgIfo.nr_vmgm_subp")?;
        let nr_subp = r.read_u16("VmgIfo.nr_vmgm_subp")?;
        let vmgm_subp_attr = if nr_subp > 0 {
            Some(SubpictureAttributes::parse(&mut r)?)
        } else {
            None
        };

        if fp_pgc_offset >= data.len() {
            return Err(SpecError::OutOfBounds {
                context: "VmgIfo.fp_pgc_offset",
                offset: fp_pgc_offset,
                len: data.len(),
            });
        }
        let first_play_pgc = Pgc::parse(&data[fp_pgc_offset..])?;

        let titles = if tt_srpt_sector != 0 {
            let off = tt_srpt_sector * SECTOR_SIZE;
            let mut tr = r.sub_reader(off, "VmgIfo.tt_srpt")?;
            let nr_titles = usize::from(tr.read_u16("TT_SRPT.nr_titles")?);
            let _reserved = tr.read_u16("TT_SRPT.reserved")?;
            let _last_byte = tr.read_u32("TT_SRPT.last_byte")?;
            let mut list = Vec::with_capacity(nr_titles);
            for _ in 0..nr_titles {
                list.push(TitleInfo::parse(&mut tr)?);
            }
            list
        } else {
            Vec::new()
        };

        let vmgm_pgci_ut = if vmgm_pgci_ut_sector != 0 {
            let off = vmgm_pgci_ut_sector * SECTOR_SIZE;
            if off >= data.len() {
                return Err(SpecError::OutOfBounds {
                    context: "VmgIfo.vmgm_pgci_ut",
                    offset: off,
                    len: data.len(),
                });
            }
            Some(PgciUt::parse(&data[off..])?)
        } else {
            None
        };

        let ptl_mait = if ptl_mait_sector != 0 {
            let off = ptl_mait_sector * SECTOR_SIZE;
            if off >= data.len() {
                return Err(SpecError::OutOfBounds {
                    context: "VmgIfo.ptl_mait",
                    offset: off,
                    len: data.len(),
                });
            }
            Some(PtlMait::parse(&data[off..])?)
        } else {
            None
        };

        let vmgm_c_adt = if vmgm_c_adt_sector != 0 {
            let off = vmgm_c_adt_sector * SECTOR_SIZE;
            if off >= data.len() {
                return Err(SpecError::OutOfBounds {
                    context: "VmgIfo.vmgm_c_adt",
                    offset: off,
                    len: data.len(),
                });
            }
            Some(CellAddrTable::parse(&data[off..])?)
        } else {
            None
        };

        let vmgm_vobu_admap = if vmgm_vobu_admap_sector != 0 {
            let off = vmgm_vobu_admap_sector * SECTOR_SIZE;
            if off >= data.len() {
                return Err(SpecError::OutOfBounds {
                    context: "VmgIfo.vmgm_vobu_admap",
                    offset: off,
                    len: data.len(),
                });
            }
            Some(VobuAddrMap::parse(&data[off..])?)
        } else {
            None
        };

        Ok(Self {
            vmg_last_sector,
            vmgi_last_sector,
            spec_version,
            vmg_category,
            nbr_of_volumes,
            volume_number,
            disc_side,
            nr_of_title_sets,
            provider_id,
            vmg_pos_code,
            vmgm_vobs_sector,
            vmgm_video_attr,
            vmgm_audio_attr,
            vmgm_subp_attr,
            first_play_pgc,
            titles,
            vmgm_pgci_ut,
            ptl_mait,
            vmgm_c_adt,
            vmgm_vobu_admap,
        })
    }

    /// Serializes `VIDEO_TS.IFO` with sector-aligned subtables and updated internal sector pointers.
    pub fn serialize(&self) -> SpecResult<Vec<u8>> {
        self.serialize_with_vts_attributes(&[])
    }

    /// Builds VTS_ATRT from the serialized title-set management headers.
    pub fn serialize_with_vts_attributes(&self, title_sets: &[&[u8]]) -> SpecResult<Vec<u8>> {
        if !title_sets.is_empty()
            && (title_sets.len() != usize::from(self.nr_of_title_sets)
                || title_sets
                    .iter()
                    .any(|ifo| ifo.len() < SECTOR_SIZE || &ifo[..12] != DVD_VTS_ID))
        {
            return Err(SpecError::InvalidField {
                context: "VTS_ATRT",
                message: "title-set headers do not match VMG inventory".into(),
            });
        }
        let mut w = Writer::with_capacity(SECTOR_SIZE * 4);
        w.write_bytes(DVD_VMG_ID);
        w.write_u32(self.vmg_last_sector);
        w.write_zeros(12);
        w.write_u32(0); // 0x01C vmgi_last_sector (patched at end)
        w.write_u16(self.spec_version);
        w.write_u32(self.vmg_category);
        w.write_u16(self.nbr_of_volumes);
        w.write_u16(self.volume_number);
        w.write_u8(self.disc_side);
        w.pad_to_len(0x03E);
        w.write_u16(self.nr_of_title_sets);
        w.write_bytes(&self.provider_id);
        w.write_u64(self.vmg_pos_code);
        w.pad_to_len(0x080);

        let fp_pgc_bytes = self.first_play_pgc.serialize()?;
        let fp_pgc_offset: u32 = 0x400;
        let vmgi_last_byte = fp_pgc_offset + fp_pgc_bytes.len().saturating_sub(1) as u32;
        w.write_u32(vmgi_last_byte);
        w.write_u32(fp_pgc_offset);

        w.pad_to_len(0x0C0);
        w.write_u32(self.vmgm_vobs_sector);
        let ptr_tt_srpt = w.len();
        w.write_u32(0);
        let ptr_pgci_ut = w.len();
        w.write_u32(0);
        let ptr_ptl_mait = w.len();
        w.write_u32(0); // ptl_mait
        let ptr_vts_atrt = w.len();
        w.write_u32(0);
        w.write_u32(0); // txtdt_mgi
        let ptr_c_adt = w.len();
        w.write_u32(0);
        let ptr_vobu_admap = w.len();
        w.write_u32(0);

        w.pad_to_len(0x100);
        self.vmgm_video_attr.write(&mut w);
        if let Some(audio) = &self.vmgm_audio_attr {
            w.write_u16(1);
            audio.write(&mut w);
        } else {
            w.write_u16(0);
        }
        w.pad_to_len(0x154);
        if let Some(subp) = &self.vmgm_subp_attr {
            w.write_u16(1);
            subp.write(&mut w);
        } else {
            w.write_u16(0);
        }

        // Write First-Play PGC at 0x400 inside VMGI_MAT
        w.pad_to_len(fp_pgc_offset as usize);
        w.write_bytes(&fp_pgc_bytes);
        w.pad_to_sector();

        // TT_SRPT
        let tt_srpt_sector = (w.len() / SECTOR_SIZE) as u32;
        w.patch_u32(ptr_tt_srpt, tt_srpt_sector);
        let tt_last_byte = (8 + self.titles.len() * 12).saturating_sub(1) as u32;
        w.write_u16(self.titles.len() as u16);
        w.write_u16(0);
        w.write_u32(tt_last_byte);
        for title in &self.titles {
            title.write(&mut w);
        }
        w.pad_to_sector();

        // VMGM_PGCI_UT
        if let Some(ut) = &self.vmgm_pgci_ut {
            let sec = (w.len() / SECTOR_SIZE) as u32;
            w.patch_u32(ptr_pgci_ut, sec);
            w.write_bytes(&ut.serialize()?);
            w.pad_to_sector();
        }

        // PTL_MAIT (Parental Management Information Table)
        if let Some(ptl) = &self.ptl_mait {
            let sec = (w.len() / SECTOR_SIZE) as u32;
            w.patch_u32(ptr_ptl_mait, sec);
            w.write_bytes(&ptl.serialize());
            w.pad_to_sector();
        }

        // Minimal VTS_ATRT (required by DVD-Video spec)
        let vts_atrt_sec = (w.len() / SECTOR_SIZE) as u32;
        w.patch_u32(ptr_vts_atrt, vts_atrt_sec);
        let nr_vts = usize::from(self.nr_of_title_sets);
        let atrt_start = w.len();
        w.write_u16(self.nr_of_title_sets);
        w.write_u16(0);
        w.write_u32(0); // last_byte
        let off_start = w.len();
        for _ in 0..nr_vts {
            w.write_u32(0);
        }
        for i in 0..nr_vts {
            let rel = (w.len() - atrt_start) as u32;
            w.patch_u32(off_start + i * 4, rel);
            // Minimal VTS_ATR entry (0x318 bytes = 792 bytes)
            w.write_u32(0x317);
            if let Some(ifo) = title_sets.get(i) {
                w.write_bytes(&ifo[0x22..0x26]);
                w.write_bytes(&ifo[0x100..0x410]);
            } else {
                w.write_zeros(0x314);
            }
        }
        let atrt_last = (w.len() - atrt_start).saturating_sub(1) as u32;
        w.patch_u32(atrt_start + 4, atrt_last);
        w.pad_to_sector();

        // VMGM_C_ADT
        if let Some(c_adt) = &self.vmgm_c_adt {
            let sec = (w.len() / SECTOR_SIZE) as u32;
            w.patch_u32(ptr_c_adt, sec);
            w.write_bytes(&c_adt.serialize());
            w.pad_to_sector();
        }

        // VMGM_VOBU_ADMAP
        if let Some(admap) = &self.vmgm_vobu_admap {
            let sec = (w.len() / SECTOR_SIZE) as u32;
            w.patch_u32(ptr_vobu_admap, sec);
            w.write_bytes(&admap.serialize());
            w.pad_to_sector();
        }

        let vmgi_last_sector = ((w.len() / SECTOR_SIZE) as u32).saturating_sub(1);
        w.patch_u32(0x01C, vmgi_last_sector);
        if self.vmg_last_sector == 0 {
            // Default when no menu VOB: IFO + BUP
            w.patch_u32(0x00C, vmgi_last_sector * 2 + 1);
        }
        Ok(w.into_vec())
    }
}

/// Complete parsed `VTS_xx_0.IFO` (`VTS`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VtsIfo {
    pub vts_last_sector: u32,
    pub vtsi_last_sector: u32,
    pub spec_version: u16,
    pub vts_category: u32,
    pub vtsm_vobs_sector: u32,
    pub vtstt_vobs_sector: u32,
    pub vtsm_video_attr: VideoAttributes,
    pub vtsm_audio_attr: Option<AudioAttributes>,
    pub vtsm_subp_attr: Option<SubpictureAttributes>,
    pub vts_video_attr: VideoAttributes,
    pub vts_audio_attrs: Vec<AudioAttributes>,
    pub vts_subp_attrs: Vec<SubpictureAttributes>,
    pub ptt_srpt: VtsPttSrpt,
    pub pgcit: Pgcit,
    pub vtsm_pgci_ut: Option<PgciUt>,
    pub tmapti: Option<VtsTmapti>,
    pub vtsm_c_adt: Option<CellAddrTable>,
    pub vtsm_vobu_admap: Option<VobuAddrMap>,
    pub vts_c_adt: CellAddrTable,
    pub vts_vobu_admap: VobuAddrMap,
}

impl VtsIfo {
    pub fn parse(data: &[u8]) -> SpecResult<Self> {
        if data.len() < SECTOR_SIZE {
            return Err(SpecError::UnexpectedEof {
                context: "VtsIfo",
                offset: 0,
                needed: SECTOR_SIZE,
                available: data.len(),
            });
        }
        let mut r = Reader::new(data);
        let magic = r.read_array::<12>("VtsIfo.magic")?;
        if &magic != DVD_VTS_ID {
            return Err(SpecError::InvalidMagic {
                context: "VtsIfo.magic",
                expected: "DVDVIDEO-VTS",
                actual: magic.to_vec(),
            });
        }
        let vts_last_sector = r.read_u32("VtsIfo.vts_last_sector")?;
        r.seek(0x01C, "VtsIfo.vtsi_last_sector")?;
        let vtsi_last_sector = r.read_u32("VtsIfo.vtsi_last_sector")?;
        let spec_version = r.read_u16("VtsIfo.spec_version")?;
        let vts_category = r.read_u32("VtsIfo.vts_category")?;

        r.seek(0x0C0, "VtsIfo.pointers")?;
        let vtsm_vobs_sector = r.read_u32("VtsIfo.vtsm_vobs")?;
        let vtstt_vobs_sector = r.read_u32("VtsIfo.vtstt_vobs")?;
        let ptt_srpt_sector = r.read_u32("VtsIfo.ptt_srpt")? as usize;
        let pgcit_sector = r.read_u32("VtsIfo.pgcit")? as usize;
        let vtsm_pgci_ut_sector = r.read_u32("VtsIfo.vtsm_pgci_ut")? as usize;
        let tmapti_sector = r.read_u32("VtsIfo.tmapti")? as usize;
        let vtsm_c_adt_sector = r.read_u32("VtsIfo.vtsm_c_adt")? as usize;
        let vtsm_vobu_admap_sector = r.read_u32("VtsIfo.vtsm_vobu_admap")? as usize;
        let vts_c_adt_sector = r.read_u32("VtsIfo.vts_c_adt")? as usize;
        let vts_vobu_admap_sector = r.read_u32("VtsIfo.vts_vobu_admap")? as usize;

        r.seek(0x100, "VtsIfo.vtsm_video_attr")?;
        let vtsm_video_attr = VideoAttributes::parse(&mut r)?;
        let nr_vtsm_audio = r.read_u16("VtsIfo.nr_vtsm_audio")?;
        let vtsm_audio_attr = if nr_vtsm_audio > 0 {
            Some(AudioAttributes::parse(&mut r)?)
        } else {
            None
        };
        r.seek(0x154, "VtsIfo.nr_vtsm_subp")?;
        let nr_vtsm_subp = r.read_u16("VtsIfo.nr_vtsm_subp")?;
        let vtsm_subp_attr = if nr_vtsm_subp > 0 {
            Some(SubpictureAttributes::parse(&mut r)?)
        } else {
            None
        };

        r.seek(0x200, "VtsIfo.vts_video_attr")?;
        let vts_video_attr = VideoAttributes::parse(&mut r)?;
        let nr_vts_audio = usize::from(r.read_u16("VtsIfo.nr_vts_audio")?).min(8);
        let mut vts_audio_attrs = Vec::with_capacity(nr_vts_audio);
        for _ in 0..nr_vts_audio {
            vts_audio_attrs.push(AudioAttributes::parse(&mut r)?);
        }
        r.seek(0x254, "VtsIfo.nr_vts_subp")?;
        let nr_vts_subp = usize::from(r.read_u16("VtsIfo.nr_vts_subp")?).min(32);
        let mut vts_subp_attrs = Vec::with_capacity(nr_vts_subp);
        for _ in 0..nr_vts_subp {
            vts_subp_attrs.push(SubpictureAttributes::parse(&mut r)?);
        }

        let slice_at = |sector: usize, ctx: &'static str| -> SpecResult<&[u8]> {
            let off = sector * SECTOR_SIZE;
            if sector == 0 || off >= data.len() {
                return Err(SpecError::OutOfBounds {
                    context: ctx,
                    offset: off,
                    len: data.len(),
                });
            }
            Ok(&data[off..])
        };

        let ptt_srpt = VtsPttSrpt::parse(slice_at(ptt_srpt_sector, "VtsIfo.ptt_srpt")?)?;
        let pgcit = Pgcit::parse(slice_at(pgcit_sector, "VtsIfo.pgcit")?)?;
        let vtsm_pgci_ut = if vtsm_pgci_ut_sector != 0 {
            Some(PgciUt::parse(slice_at(
                vtsm_pgci_ut_sector,
                "VtsIfo.vtsm_pgci_ut",
            )?)?)
        } else {
            None
        };
        let tmapti = if tmapti_sector != 0 {
            Some(VtsTmapti::parse(slice_at(tmapti_sector, "VtsIfo.tmapti")?)?)
        } else {
            None
        };
        let vtsm_c_adt = if vtsm_c_adt_sector != 0 {
            Some(CellAddrTable::parse(slice_at(
                vtsm_c_adt_sector,
                "VtsIfo.vtsm_c_adt",
            )?)?)
        } else {
            None
        };
        let vtsm_vobu_admap = if vtsm_vobu_admap_sector != 0 {
            Some(VobuAddrMap::parse(slice_at(
                vtsm_vobu_admap_sector,
                "VtsIfo.vtsm_vobu_admap",
            )?)?)
        } else {
            None
        };
        let vts_c_adt = CellAddrTable::parse(slice_at(vts_c_adt_sector, "VtsIfo.vts_c_adt")?)?;
        let vts_vobu_admap =
            VobuAddrMap::parse(slice_at(vts_vobu_admap_sector, "VtsIfo.vts_vobu_admap")?)?;

        Ok(Self {
            vts_last_sector,
            vtsi_last_sector,
            spec_version,
            vts_category,
            vtsm_vobs_sector,
            vtstt_vobs_sector,
            vtsm_video_attr,
            vtsm_audio_attr,
            vtsm_subp_attr,
            vts_video_attr,
            vts_audio_attrs,
            vts_subp_attrs,
            ptt_srpt,
            pgcit,
            vtsm_pgci_ut,
            tmapti,
            vtsm_c_adt,
            vtsm_vobu_admap,
            vts_c_adt,
            vts_vobu_admap,
        })
    }

    pub fn serialize(&self) -> SpecResult<Vec<u8>> {
        let mut w = Writer::with_capacity(SECTOR_SIZE * 6);
        w.write_bytes(DVD_VTS_ID);
        w.write_u32(self.vts_last_sector);
        w.write_zeros(12);
        w.write_u32(0); // 0x01C vtsi_last_sector
        w.write_u16(if self.spec_version == 0 {
            DVD_SPEC_VERSION_1_1
        } else {
            self.spec_version
        });
        w.write_u32(self.vts_category);
        w.pad_to_len(0x080);
        w.write_u32(0x0000_07FF);

        w.pad_to_len(0x0C0);
        w.write_u32(self.vtsm_vobs_sector);
        w.write_u32(self.vtstt_vobs_sector);
        let ptr_ptt = w.len();
        w.write_u32(0);
        let ptr_pgcit = w.len();
        w.write_u32(0);
        let ptr_vtsm_ut = w.len();
        w.write_u32(0);
        let ptr_tmapti = w.len();
        w.write_u32(0);
        let ptr_vtsm_cadt = w.len();
        w.write_u32(0);
        let ptr_vtsm_admap = w.len();
        w.write_u32(0);
        let ptr_vts_cadt = w.len();
        w.write_u32(0);
        let ptr_vts_admap = w.len();
        w.write_u32(0);

        w.pad_to_len(0x100);
        self.vtsm_video_attr.write(&mut w);
        if let Some(a) = &self.vtsm_audio_attr {
            w.write_u16(1);
            a.write(&mut w);
        } else {
            w.write_u16(0);
        }
        w.pad_to_len(0x154);
        if let Some(s) = &self.vtsm_subp_attr {
            w.write_u16(1);
            s.write(&mut w);
        } else {
            w.write_u16(0);
        }

        w.pad_to_len(0x200);
        self.vts_video_attr.write(&mut w);
        w.write_u16(self.vts_audio_attrs.len().min(8) as u16);
        for a in self.vts_audio_attrs.iter().take(8) {
            a.write(&mut w);
        }
        w.pad_to_len(0x254);
        w.write_u16(self.vts_subp_attrs.len().min(32) as u16);
        for s in self.vts_subp_attrs.iter().take(32) {
            s.write(&mut w);
        }

        w.pad_to_len(SECTOR_SIZE);

        let sec = (w.len() / SECTOR_SIZE) as u32;
        w.patch_u32(ptr_ptt, sec);
        w.write_bytes(&self.ptt_srpt.serialize());
        w.pad_to_sector();

        let sec = (w.len() / SECTOR_SIZE) as u32;
        w.patch_u32(ptr_pgcit, sec);
        w.write_bytes(&self.pgcit.serialize()?);
        w.pad_to_sector();

        if let Some(ut) = &self.vtsm_pgci_ut {
            let sec = (w.len() / SECTOR_SIZE) as u32;
            w.patch_u32(ptr_vtsm_ut, sec);
            w.write_bytes(&ut.serialize()?);
            w.pad_to_sector();
        }

        if let Some(tmap) = &self.tmapti {
            let sec = (w.len() / SECTOR_SIZE) as u32;
            w.patch_u32(ptr_tmapti, sec);
            w.write_bytes(&tmap.serialize());
            w.pad_to_sector();
        }

        if let Some(cadt) = &self.vtsm_c_adt {
            let sec = (w.len() / SECTOR_SIZE) as u32;
            w.patch_u32(ptr_vtsm_cadt, sec);
            w.write_bytes(&cadt.serialize());
            w.pad_to_sector();
        }

        if let Some(admap) = &self.vtsm_vobu_admap {
            let sec = (w.len() / SECTOR_SIZE) as u32;
            w.patch_u32(ptr_vtsm_admap, sec);
            w.write_bytes(&admap.serialize());
            w.pad_to_sector();
        }

        let sec = (w.len() / SECTOR_SIZE) as u32;
        w.patch_u32(ptr_vts_cadt, sec);
        w.write_bytes(&self.vts_c_adt.serialize());
        w.pad_to_sector();

        let sec = (w.len() / SECTOR_SIZE) as u32;
        w.patch_u32(ptr_vts_admap, sec);
        w.write_bytes(&self.vts_vobu_admap.serialize());
        w.pad_to_sector();

        let vtsi_last_sector = ((w.len() / SECTOR_SIZE) as u32).saturating_sub(1);
        w.patch_u32(0x01C, vtsi_last_sector);
        Ok(w.into_vec())
    }
}
