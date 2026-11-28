//! Native **ISO 9660 + UDF 1.02 (ECMA-167) Bridge** DVD-Video `.iso` disc image builder,
//! DVD-9 ECC-aligned layer-break planner (OTP/PTP), and DDP 2.00 / `.mds` mastering exporter.
//!
//! Produces hardware-compliant DVD-Video `.iso` images with zero external dependencies,
//! sharing exact physical file extents between ISO 9660 and UDF 1.02 in strict DVD-Video
//! sector order (`VIDEO_TS.IFO` -> `VIDEO_TS.VOB` -> `VIDEO_TS.BUP` -> `VTS_xx_0.IFO` ...),
//! with optional hybrid `JACKET_P` stills and `DVD_ROM` bonus content.

pub mod ddp;
pub mod layer_break;
pub mod reader;
pub mod source;

pub use source::DiscSource;

use std::fs;
use std::io::{self, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use quark_ifo::CompiledDisc;
use quark_spec::SECTOR_SIZE;

/// An optional extra top-level directory (such as `JACKET_P` or `DVD_ROM`) mastered alongside
/// `AUDIO_TS` and `VIDEO_TS` in a hybrid ISO 9660 + UDF 1.02 DVD-Video image.
#[derive(Debug, Clone)]
pub struct ExtraDir {
    /// Uppercase directory name (e.g. `"JACKET_P"` or `"DVD_ROM"`).
    pub name: String,
    /// `(iso_udf_filename, host_path, byte_size)` sorted by filename.
    pub files: Vec<(String, PathBuf, u32)>,
}

/// Scans a host directory's top-level regular files into an `ExtraDir` for hybrid ISO mastering.
pub fn collect_extra_dir(dir_name: &str, host_dir: &Path) -> io::Result<Option<ExtraDir>> {
    if !host_dir.exists() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("{dir_name} directory not found: {}", host_dir.display()),
        ));
    }
    let mut files = Vec::new();
    for entry in fs::read_dir(host_dir)? {
        let entry = entry?;
        let meta = entry.metadata()?;
        if !meta.is_file() {
            continue;
        }
        let raw_name = entry.file_name().to_string_lossy().into_owned();
        let clean_name = sanitize_extra_filename(&raw_name);
        if clean_name.is_empty() {
            continue;
        }
        let size = u32::try_from(meta.len()).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("hybrid file `{raw_name}` exceeds 4 GiB ISO 9660 file size limit"),
            )
        })?;
        files.push((clean_name, entry.path(), size));
    }
    if files.is_empty() {
        return Ok(None);
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(Some(ExtraDir {
        name: sanitize_vol_id(dir_name),
        files,
    }))
}

fn sanitize_extra_filename(name: &str) -> String {
    let mut out = String::new();
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '.' {
            out.push(ch.to_ascii_uppercase());
        } else {
            out.push('_');
        }
        if out.len() >= 30 {
            break;
        }
    }
    out
}

/// Physical sector layout map of a mastered DVD-Video `.iso`.
#[derive(Debug, Clone)]
pub struct IsoLayout {
    pub total_sectors: u32,
    /// `(filename, physical_lba, byte_size)` for every file inside `VIDEO_TS/`.
    pub file_extents: Vec<(String, u32, u32)>,
}

/// Mastered DVD-Video `.iso` image in memory + layout metadata.
#[derive(Debug, Clone)]
pub struct MasteredIso {
    pub bytes: Vec<u8>,
    pub layout: IsoLayout,
}

impl MasteredIso {
    pub fn write_to_file(&self, path: &Path) -> io::Result<()> {
        fs::write(path, &self.bytes)
    }
}

/// Builds a complete ISO 9660 + UDF 1.02 Bridge `.iso` disc image from a `CompiledDisc`.
///
/// `pre_video_ts_pad_sectors` can be set (e.g., `0..=15` from `plan_dvd9_layer_break`)
/// to align a DVD-9 Layer Break cell to a 16-sector ECC block boundary.
pub fn build_dvd_iso(disc: &CompiledDisc, pre_video_ts_pad_sectors: u32) -> MasteredIso {
    let (mut bytes, anchor, layout, _) = iso_metadata(
        &disc.volume_id,
        &compiled_files(disc),
        &[],
        pre_video_ts_pad_sectors,
    );
    bytes.resize(layout.total_sectors as usize * SECTOR_SIZE, 0);
    for (file, (_, lba, _)) in disc.files.iter().zip(&layout.file_extents) {
        let start = *lba as usize * SECTOR_SIZE;
        bytes[start..start + file.data.len()].copy_from_slice(&file.data);
    }
    let last = bytes.len() - SECTOR_SIZE;
    bytes[last..].copy_from_slice(&anchor);
    MasteredIso { bytes, layout }
}

/// Streams the image into a sibling file and publishes it after checking both directory inventories.
pub fn write_dvd_iso(disc: &CompiledDisc, pad: u32, path: &Path) -> io::Result<IsoLayout> {
    write_dvd_iso_hybrid(disc, pad, &[], path)
}

/// Streams a hybrid DVD-Video + `JACKET_P` / `DVD_ROM` `.iso` image into a sibling file.
pub fn write_dvd_iso_hybrid(
    disc: &CompiledDisc,
    pad: u32,
    extra_dirs: &[ExtraDir],
    path: &Path,
) -> io::Result<IsoLayout> {
    let files = compiled_files(disc);
    write_image(
        &disc.volume_id,
        &files,
        extra_dirs,
        pad,
        path,
        |idx, output| output.write_all(&disc.files[idx].data),
    )
}

/// Remasters an authored directory with bounded payload memory.
pub fn write_directory_iso(
    directory: &Path,
    volume_id: &str,
    pad: u32,
    path: &Path,
) -> io::Result<IsoLayout> {
    write_directory_iso_hybrid(directory, volume_id, pad, &[], path)
}

/// Remasters an authored directory with optional hybrid `JACKET_P` / `DVD_ROM` directories.
pub fn write_directory_iso_hybrid(
    directory: &Path,
    volume_id: &str,
    pad: u32,
    extra_dirs: &[ExtraDir],
    path: &Path,
) -> io::Result<IsoLayout> {
    let plan = quark_ifo::fix_sectors::plan_mastering_files(directory)?;
    let files: Vec<_> = plan
        .iter()
        .map(|f| (f.name.as_str(), f.size, f.pre_gap_sectors))
        .collect();
    write_image(volume_id, &files, extra_dirs, pad, path, |idx, output| {
        plan[idx].write_to(output)
    })
}

fn compiled_files(disc: &CompiledDisc) -> Vec<(&str, u32, u32)> {
    disc.files
        .iter()
        .map(|f| (f.name.as_str(), f.data.len() as u32, f.pre_gap_sectors))
        .collect()
}

fn write_image(
    volume_id: &str,
    files: &[(&str, u32, u32)],
    extra_dirs: &[ExtraDir],
    pad: u32,
    path: &Path,
    mut write_payload: impl FnMut(usize, &mut fs::File) -> io::Result<()>,
) -> io::Result<IsoLayout> {
    static SERIAL: AtomicU64 = AtomicU64::new(0);
    let (metadata, anchor, layout, extra_extents) = iso_metadata(volume_id, files, extra_dirs, pad);
    let (staged, mut file) = loop {
        let tmp = path.with_extension(format!(
            "{}.{}.iso.tmp",
            std::process::id(),
            SERIAL.fetch_add(1, Ordering::Relaxed)
        ));
        match fs::File::create_new(&tmp) {
            Ok(file) => break (tmp, file),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e),
        }
    };
    let result = (|| {
        file.write_all(&metadata)?;
        for (idx, (_, lba, _)) in layout.file_extents.iter().enumerate() {
            file.seek(SeekFrom::Start(u64::from(*lba) * SECTOR_SIZE as u64))?;
            write_payload(idx, &mut file)?;
        }
        for (dir_idx, ext_list) in extra_extents.iter().enumerate() {
            for (file_idx, (_, lba, _)) in ext_list.iter().enumerate() {
                let src_path = &extra_dirs[dir_idx].files[file_idx].1;
                file.seek(SeekFrom::Start(u64::from(*lba) * SECTOR_SIZE as u64))?;
                let mut src = fs::File::open(src_path)?;
                io::copy(&mut src, &mut file)?;
            }
        }
        file.seek(SeekFrom::Start(
            u64::from(layout.total_sectors - 1) * SECTOR_SIZE as u64,
        ))?;
        file.write_all(&anchor)?;
        file.sync_all()?;
        drop(file);
        let mut reader = reader::IsoReader::open(&staged)?;
        reader.check_mastered_inventory(&layout)?;
        drop(reader);
        fs::rename(&staged, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&staged);
    }
    result.map(|()| layout)
}

#[allow(clippy::type_complexity)]
fn iso_metadata(
    volume_id: &str,
    files: &[(&str, u32, u32)],
    extra_dirs: &[ExtraDir],
    pre_video_ts_pad_sectors: u32,
) -> (
    Vec<u8>,
    [u8; SECTOR_SIZE],
    IsoLayout,
    Vec<Vec<(String, u32, u32)>>,
) {
    // Fixed structural sectors:
    //   0..16   : System Area (zeros)
    //   16      : ISO 9660 Primary Volume Descriptor (PVD)
    //   17      : ISO 9660 Volume Descriptor Set Terminator (VDST)
    //   18      : UDF BEA01
    //   19      : UDF NSR02 (ECMA-167 / UDF 1.02)
    //   20      : UDF TEA01
    //   32..48  : UDF Main Volume Descriptor Sequence (MVDS)
    //   48..64  : UDF Reserve Volume Descriptor Sequence (RVDS)
    //   64..66  : UDF Logical Volume Integrity Descriptor (LVID) + Terminator
    //   256     : UDF Anchor Volume Descriptor Pointer (AVDP)
    //   257     : ISO 9660 Path Table L
    //   258     : ISO 9660 Path Table M
    //   259     : ISO 9660 Root Directory
    //   260     : ISO 9660 AUDIO_TS Directory
    //   261..   : ISO 9660 VIDEO_TS Directory (+ optional extra hybrid directories)
    // ISO directory records cannot cross a logical block boundary.
    let mut iso_dir_bytes = 68; // dot and dot-dot
    let mut fid_bytes = 40; // UDF parent FID
    for &(name, _, _) in files {
        let len = iso_record_len(name.len() + 2); // includes ";1"
        iso_dir_bytes = iso_record_position(iso_dir_bytes, len) + len;
        fid_bytes += (39 + name.len()).next_multiple_of(4);
    }
    let iso_dir_size = iso_dir_bytes.next_multiple_of(SECTOR_SIZE);
    let mut next_iso_lba = 261 + (iso_dir_size / SECTOR_SIZE) as u32;

    // Plan ISO directory extents and UDF FID sizes for any extra hybrid directories.
    let mut extra_iso_layout: Vec<(u32, usize, usize)> = Vec::with_capacity(extra_dirs.len());
    for dir in extra_dirs {
        let mut dir_iso_bytes = 68;
        let mut dir_fid_bytes = 40;
        for (name, _, _) in &dir.files {
            let len = iso_record_len(name.len() + 2);
            dir_iso_bytes = iso_record_position(dir_iso_bytes, len) + len;
            dir_fid_bytes += (39 + name.len()).next_multiple_of(4);
        }
        let dir_iso_size = dir_iso_bytes.next_multiple_of(SECTOR_SIZE);
        extra_iso_layout.push((next_iso_lba, dir_iso_size, dir_fid_bytes));
        next_iso_lba += (dir_iso_size / SECTOR_SIZE) as u32;
    }

    let partition_start = next_iso_lba;
    let audio_fid_lbn = 5 + fid_bytes.div_ceil(SECTOR_SIZE) as u32;
    let first_file_entry = audio_fid_lbn + 1;
    let num_vts_files = files.len() as u32;
    let mut next_udf_lbn = first_file_entry + num_vts_files;

    // Plan UDF partition LBNs for extra hybrid directories (Dir FE, Dir FIDs, File FEs).
    let mut extra_udf_layout: Vec<(u32, u32, u32)> = Vec::with_capacity(extra_dirs.len());
    let mut total_extra_files = 0u32;
    for (dir_idx, dir) in extra_dirs.iter().enumerate() {
        let dir_fe_lbn = next_udf_lbn;
        let dir_fid_lbn = dir_fe_lbn + 1;
        let fid_sectors = extra_iso_layout[dir_idx].2.div_ceil(SECTOR_SIZE) as u32;
        let first_extra_fe = dir_fid_lbn + fid_sectors;
        extra_udf_layout.push((dir_fe_lbn, dir_fid_lbn, first_extra_fe));
        let fc = dir.files.len() as u32;
        total_extra_files += fc;
        next_udf_lbn = first_extra_fe + fc;
    }

    let udf_meta_sectors = next_udf_lbn;
    let first_file_lba = partition_start + udf_meta_sectors + pre_video_ts_pad_sectors;

    // Assign exact physical LBAs for every VIDEO_TS file (preserving ECC pre-gaps!)
    let mut cur_lba = first_file_lba;
    let mut file_extents: Vec<(String, u32, u32)> = Vec::with_capacity(files.len());
    for &(name, size, gap) in files {
        cur_lba += gap;
        file_extents.push((name.to_owned(), cur_lba, size));
        cur_lba += size.div_ceil(SECTOR_SIZE as u32);
    }

    // Assign physical LBAs for extra hybrid directory files strictly after VIDEO_TS.
    let mut extra_extents: Vec<Vec<(String, u32, u32)>> = Vec::with_capacity(extra_dirs.len());
    for dir in extra_dirs {
        let mut dir_exts = Vec::with_capacity(dir.files.len());
        for (name, _, size) in &dir.files {
            dir_exts.push((name.clone(), cur_lba, *size));
            cur_lba += (*size).div_ceil(SECTOR_SIZE as u32).max(1);
        }
        extra_extents.push(dir_exts);
    }

    // Reserve trailing Anchor Volume Descriptor Pointer (AVDP) at last sector + 1
    let total_sectors = cur_lba + 1;
    let partition_len = total_sectors - partition_start - 1;
    let mut img = vec![0u8; (first_file_lba as usize) * SECTOR_SIZE];

    let vol_id = sanitize_vol_id(volume_id);

    // 1. ISO 9660 PVD (Sector 16) + VDST (Sector 17)
    write_iso_pvd(&mut img, 16, &vol_id, total_sectors, 257, 258, 259);
    write_iso_vdst(&mut img, 17);

    // 2. UDF 1.02 Volume Recognition Sequence (Sectors 18..20)
    write_vrs_sector(&mut img, 18, *b"BEA01");
    write_vrs_sector(&mut img, 19, *b"NSR02");
    write_vrs_sector(&mut img, 20, *b"TEA01");

    // 3. UDF Main VDS (32..38) & Reserve VDS (48..54)
    write_udf_vds(&mut img, 32, &vol_id, partition_start, partition_len, 64);
    write_udf_vds(&mut img, 48, &vol_id, partition_start, partition_len, 64);

    // 4. UDF LVID (64) + Terminator (65)
    write_udf_lvid(
        &mut img,
        64,
        partition_len,
        num_vts_files + total_extra_files,
        3 + extra_dirs.len() as u32,
    );
    write_udf_terminator(&mut img, 65);

    // 5. UDF AVDP at Sector 256 and final sector (`total_sectors - 1`)
    write_udf_avdp(sector_mut(&mut img, 256), 256, 32, 48);
    let mut anchor = [0; SECTOR_SIZE];
    write_udf_avdp(&mut anchor, total_sectors - 1, 32, 48);

    // 6. ISO 9660 Path Tables & Directories (Sectors 257..)
    let extra_iso_root: Vec<(&str, u32, u32)> = extra_dirs
        .iter()
        .zip(&extra_iso_layout)
        .map(|(d, &(lba, sz, _))| (d.name.as_str(), lba, sz as u32))
        .collect();
    write_iso_path_tables(&mut img, 257, 258, 259, 260, 261, &extra_iso_root);
    write_iso_root_dir(
        &mut img,
        259,
        260,
        261,
        iso_dir_size as u32,
        &extra_iso_root,
    );
    write_iso_empty_dir(&mut img, 260, 259);
    write_iso_video_ts_dir(&mut img, 261, 259, iso_dir_size, &file_extents);
    for (dir_idx, &(_name, lba, sz)) in extra_iso_root.iter().enumerate() {
        write_iso_video_ts_dir(&mut img, lba, 259, sz as usize, &extra_extents[dir_idx]);
    }

    // 7. UDF 1.02 Partition Metadata
    write_udf_fsd(&mut img, partition_start, &vol_id, 1);
    let extra_udf_root: Vec<(&str, u32)> = extra_dirs
        .iter()
        .zip(&extra_udf_layout)
        .map(|(d, &(fe_lbn, _, _))| (d.name.as_str(), fe_lbn))
        .collect();
    let root_fid_len = write_udf_root_fids(&mut img, partition_start + 2, 1, 3, 4, &extra_udf_root);
    write_udf_dir_fe(&mut img, partition_start + 1, 1, 2, root_fid_len);
    let audio_fid_len = write_udf_fid(
        sector_mut(&mut img, partition_start + audio_fid_lbn),
        audio_fid_lbn,
        0x0a,
        1,
        None,
    );
    write_udf_dir_fe(
        &mut img,
        partition_start + 3,
        3,
        audio_fid_lbn,
        audio_fid_len as u32,
    );
    let vts_fid_len = write_udf_dir_fids(
        &mut img,
        partition_start + 5,
        5,
        first_file_entry,
        &file_extents,
    );
    write_udf_dir_fe(&mut img, partition_start + 4, 4, 5, vts_fid_len);

    for (i, (_, lba, byte_len)) in file_extents.iter().enumerate() {
        let fe_part_lbn = first_file_entry + (i as u32);
        let data_part_lbn = lba - partition_start;
        write_udf_file_fe(
            &mut img,
            partition_start + fe_part_lbn,
            fe_part_lbn,
            data_part_lbn,
            *byte_len,
        );
    }

    for (dir_idx, &(dir_fe_lbn, dir_fid_lbn, first_extra_fe)) in extra_udf_layout.iter().enumerate()
    {
        let fid_len = write_udf_dir_fids(
            &mut img,
            partition_start + dir_fid_lbn,
            dir_fid_lbn,
            first_extra_fe,
            &extra_extents[dir_idx],
        );
        write_udf_dir_fe(
            &mut img,
            partition_start + dir_fe_lbn,
            dir_fe_lbn,
            dir_fid_lbn,
            fid_len,
        );
        for (i, (_, lba, byte_len)) in extra_extents[dir_idx].iter().enumerate() {
            let fe_part_lbn = first_extra_fe + (i as u32);
            let data_part_lbn = lba - partition_start;
            write_udf_file_fe(
                &mut img,
                partition_start + fe_part_lbn,
                fe_part_lbn,
                data_part_lbn,
                *byte_len,
            );
        }
    }

    (
        img,
        anchor,
        IsoLayout {
            total_sectors,
            file_extents,
        },
        extra_extents,
    )
}

fn sector_mut(img: &mut [u8], lba: u32) -> &mut [u8] {
    let start = (lba as usize) * SECTOR_SIZE;
    &mut img[start..start + SECTOR_SIZE]
}

fn sanitize_vol_id(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .take(32)
        .collect();
    if cleaned.is_empty() {
        "QUARK_DVD".to_string()
    } else {
        cleaned
    }
}

fn write_both_u16(dst: &mut [u8], val: u16) {
    dst[0..2].copy_from_slice(&val.to_le_bytes());
    dst[2..4].copy_from_slice(&val.to_be_bytes());
}

fn write_both_u32(dst: &mut [u8], val: u32) {
    dst[0..4].copy_from_slice(&val.to_le_bytes());
    dst[4..8].copy_from_slice(&val.to_be_bytes());
}

fn write_iso_pvd(
    img: &mut [u8],
    lba: u32,
    vol_id: &str,
    total_sectors: u32,
    pt_l: u32,
    pt_m: u32,
    root_lba: u32,
) {
    let s = sector_mut(img, lba);
    s[0] = 1; // Primary Volume Descriptor
    s[1..6].copy_from_slice(b"CD001");
    s[6] = 1; // Version
    s[8..40].fill(b' ');
    s[40..72].fill(b' ');
    let vb = vol_id.as_bytes();
    s[40..40 + vb.len().min(32)].copy_from_slice(&vb[..vb.len().min(32)]);
    write_both_u32(&mut s[80..88], total_sectors);
    write_both_u16(&mut s[120..124], 1); // volume set size
    write_both_u16(&mut s[124..128], 1); // volume seq number
    write_both_u16(&mut s[128..132], SECTOR_SIZE as u16);
    write_both_u32(&mut s[132..140], 42); // path table size
    s[140..144].copy_from_slice(&pt_l.to_le_bytes());
    s[148..152].copy_from_slice(&pt_m.to_be_bytes());

    // Root Directory Record (34 bytes at offset 156)
    write_iso_dir_record(
        &mut s[156..190],
        root_lba,
        SECTOR_SIZE as u32,
        true,
        &[0x00],
    );
    s[881] = 1; // File structure version
}

fn write_iso_vdst(img: &mut [u8], lba: u32) {
    let s = sector_mut(img, lba);
    s[0] = 255;
    s[1..6].copy_from_slice(b"CD001");
    s[6] = 1;
}

fn iso_record_len(name_len: usize) -> usize {
    (33 + name_len).next_multiple_of(2)
}

fn iso_record_position(pos: usize, len: usize) -> usize {
    if pos % SECTOR_SIZE + len > SECTOR_SIZE {
        pos.next_multiple_of(SECTOR_SIZE)
    } else {
        pos
    }
}

fn write_iso_dir_record(dst: &mut [u8], lba: u32, size: u32, is_dir: bool, name: &[u8]) -> usize {
    let rec_len = iso_record_len(name.len()) as u8;
    dst[0] = rec_len;
    write_both_u32(&mut dst[2..10], lba);
    write_both_u32(&mut dst[10..18], size);
    dst[25] = if is_dir { 0x02 } else { 0x00 };
    write_both_u16(&mut dst[28..32], 1);
    dst[32] = name.len() as u8;
    dst[33..33 + name.len()].copy_from_slice(name);
    usize::from(rec_len)
}

fn write_iso_path_tables(
    img: &mut [u8],
    pt_l: u32,
    pt_m: u32,
    root_lba: u32,
    audio_lba: u32,
    video_lba: u32,
    extra: &[(&str, u32, u32)],
) {
    let mut entries: Vec<(&[u8], u32, u16)> = vec![
        (&[0x00], root_lba, 1),
        (b"AUDIO_TS", audio_lba, 1),
        (b"VIDEO_TS", video_lba, 1),
    ];
    for &(name, lba, _) in extra {
        entries.push((name.as_bytes(), lba, 1));
    }
    let mut pos = 0usize;
    let sl = sector_mut(img, pt_l);
    for &(name, lba, parent) in &entries {
        sl[pos] = name.len() as u8;
        sl[pos + 2..pos + 6].copy_from_slice(&lba.to_le_bytes());
        sl[pos + 6..pos + 8].copy_from_slice(&parent.to_le_bytes());
        sl[pos + 8..pos + 8 + name.len()].copy_from_slice(name);
        pos += 8 + name.len() + usize::from(!name.len().is_multiple_of(2));
    }
    let mut pos = 0usize;
    let sm = sector_mut(img, pt_m);
    for &(name, lba, parent) in &entries {
        sm[pos] = name.len() as u8;
        sm[pos + 2..pos + 6].copy_from_slice(&lba.to_be_bytes());
        sm[pos + 6..pos + 8].copy_from_slice(&parent.to_be_bytes());
        sm[pos + 8..pos + 8 + name.len()].copy_from_slice(name);
        pos += 8 + name.len() + usize::from(!name.len().is_multiple_of(2));
    }
    // Patch exact Path Table Size into ISO 9660 PVD (offset 132).
    let pt_size = pos as u32;
    write_both_u32(&mut sector_mut(img, 16)[132..140], pt_size);
}

fn write_iso_root_dir(
    img: &mut [u8],
    root_lba: u32,
    audio_lba: u32,
    video_lba: u32,
    video_size: u32,
    extra: &[(&str, u32, u32)],
) {
    let s = sector_mut(img, root_lba);
    let mut pos = 0;
    pos += write_iso_dir_record(&mut s[pos..], root_lba, SECTOR_SIZE as u32, true, &[0x00]);
    pos += write_iso_dir_record(&mut s[pos..], root_lba, SECTOR_SIZE as u32, true, &[0x01]);
    pos += write_iso_dir_record(
        &mut s[pos..],
        audio_lba,
        SECTOR_SIZE as u32,
        true,
        b"AUDIO_TS",
    );
    pos += write_iso_dir_record(&mut s[pos..], video_lba, video_size, true, b"VIDEO_TS");
    for &(name, lba, size) in extra {
        pos += write_iso_dir_record(&mut s[pos..], lba, size, true, name.as_bytes());
    }
}

fn write_iso_empty_dir(img: &mut [u8], dir_lba: u32, parent_lba: u32) {
    let s = sector_mut(img, dir_lba);
    let pos = write_iso_dir_record(&mut s[0..], dir_lba, SECTOR_SIZE as u32, true, &[0x00]);
    write_iso_dir_record(&mut s[pos..], parent_lba, SECTOR_SIZE as u32, true, &[0x01]);
}

fn write_iso_video_ts_dir(
    img: &mut [u8],
    dir_lba: u32,
    parent_lba: u32,
    dir_size: usize,
    files: &[(String, u32, u32)],
) {
    let start = dir_lba as usize * SECTOR_SIZE;
    let s = &mut img[start..start + dir_size];
    let mut pos = 0;
    pos += write_iso_dir_record(&mut s[pos..], dir_lba, dir_size as u32, true, &[0x00]);
    pos += write_iso_dir_record(&mut s[pos..], parent_lba, SECTOR_SIZE as u32, true, &[0x01]);
    for (name, lba, size) in files {
        let iso_name = format!("{name};1");
        pos = iso_record_position(pos, iso_record_len(iso_name.len()));
        pos += write_iso_dir_record(&mut s[pos..], *lba, *size, false, iso_name.as_bytes());
    }
}

fn write_vrs_sector(img: &mut [u8], lba: u32, id: [u8; 5]) {
    let s = sector_mut(img, lba);
    s[0] = 0;
    s[1..6].copy_from_slice(&id);
    s[6] = 1;
}

/// ECMA-167 CRC-16 CCITT (`0x1021` polynomial) used by all UDF 1.02 descriptor tags.
pub fn udf_crc16(data: &[u8]) -> u16 {
    let mut crc = 0u16;
    for &byte in data {
        crc ^= u16::from(byte) << 8;
        for _ in 0..8 {
            if (crc & 0x8000) != 0 {
                crc = (crc << 1) ^ 0x1021;
            } else {
                crc <<= 1;
            }
        }
    }
    crc
}

/// Writes the 16-byte ECMA-167 Descriptor Tag with exact CRC-16 and Tag Checksum.
fn finalize_udf_tag(buf: &mut [u8], tag_id: u16, tag_location: u32, crc_len: usize) {
    buf[0..2].copy_from_slice(&tag_id.to_le_bytes());
    buf[2..4].copy_from_slice(&2u16.to_le_bytes()); // Descriptor Version 2 (UDF 1.02)
    buf[5] = 0;
    buf[6..8].copy_from_slice(&0u16.to_le_bytes()); // Tag Serial Number
    let crc = udf_crc16(&buf[16..16 + crc_len]);
    buf[8..10].copy_from_slice(&crc.to_le_bytes());
    buf[10..12].copy_from_slice(&(crc_len as u16).to_le_bytes());
    buf[12..16].copy_from_slice(&tag_location.to_le_bytes());

    let mut sum = 0u8;
    for (i, &b) in buf[0..16].iter().enumerate() {
        if i != 4 {
            sum = sum.wrapping_add(b);
        }
    }
    buf[4] = sum;
}

fn write_dstring(dst: &mut [u8], text: &str) {
    if dst.is_empty() {
        return;
    }
    dst[0] = 8; // 8-bit OSTA CS0 compressed Unicode
    let bytes = text.as_bytes();
    let max_chars = dst.len().saturating_sub(2);
    let take = bytes.len().min(max_chars);
    dst[1..=take].copy_from_slice(&bytes[..take]);
    dst[dst.len() - 1] = (1 + take) as u8;
}

fn write_udf_avdp(s: &mut [u8], lba: u32, mvds_lba: u32, rvds_lba: u32) {
    s[16..20].copy_from_slice(&(16u32 * SECTOR_SIZE as u32).to_le_bytes());
    s[20..24].copy_from_slice(&mvds_lba.to_le_bytes());
    s[24..28].copy_from_slice(&(16u32 * SECTOR_SIZE as u32).to_le_bytes());
    s[28..32].copy_from_slice(&rvds_lba.to_le_bytes());
    finalize_udf_tag(s, 2, lba, 496);
}

fn write_udf_vds(
    img: &mut [u8],
    base: u32,
    vol_id: &str,
    part_start: u32,
    part_len: u32,
    lvid_lba: u32,
) {
    // Tag 1: Primary Volume Descriptor
    {
        let s = sector_mut(img, base);
        s[16..20].copy_from_slice(&1u32.to_le_bytes()); // VDS Number
        s[20..24].copy_from_slice(&0u32.to_le_bytes()); // Primary Vol Desc Number
        write_dstring(&mut s[24..56], vol_id);
        s[56..58].copy_from_slice(&1u16.to_le_bytes());
        s[58..60].copy_from_slice(&1u16.to_le_bytes());
        s[60..62].copy_from_slice(&2u16.to_le_bytes());
        s[62..64].copy_from_slice(&2u16.to_le_bytes());
        s[64..68].copy_from_slice(&1u32.to_le_bytes());
        s[68..72].copy_from_slice(&1u32.to_le_bytes());
        write_dstring(&mut s[72..200], vol_id);
        s[201..224].copy_from_slice(b"OSTA Compressed Unicode");
        s[265..288].copy_from_slice(b"OSTA Compressed Unicode");
        finalize_udf_tag(s, 1, base, 496);
    }
    // Tag 4: Implementation Use Volume Descriptor
    {
        let s = sector_mut(img, base + 1);
        s[16..20].copy_from_slice(&2u32.to_le_bytes());
        s[21..33].copy_from_slice(b"*UDF LV Info");
        s[44] = 0x02;
        s[45] = 0x01; // UDF 1.02
        s[53..76].copy_from_slice(b"OSTA Compressed Unicode");
        write_dstring(&mut s[116..244], vol_id);
        finalize_udf_tag(s, 4, base + 1, 496);
    }
    // Tag 5: Partition Descriptor
    {
        let s = sector_mut(img, base + 2);
        s[16..20].copy_from_slice(&3u32.to_le_bytes());
        s[20..22].copy_from_slice(&1u16.to_le_bytes()); // Partition Flags (allocated)
        s[22..24].copy_from_slice(&0u16.to_le_bytes()); // Partition Number 0
        s[25..31].copy_from_slice(b"+NSR02");
        s[184..188].copy_from_slice(&1u32.to_le_bytes()); // Access Type: Read-Only
        s[188..192].copy_from_slice(&part_start.to_le_bytes());
        s[192..196].copy_from_slice(&part_len.to_le_bytes());
        finalize_udf_tag(s, 5, base + 2, 496);
    }
    // Tag 6: Logical Volume Descriptor
    {
        let s = sector_mut(img, base + 3);
        s[16..20].copy_from_slice(&4u32.to_le_bytes());
        s[21..44].copy_from_slice(b"OSTA Compressed Unicode");
        write_dstring(&mut s[84..212], vol_id);
        s[212..216].copy_from_slice(&(SECTOR_SIZE as u32).to_le_bytes());
        s[217..236].copy_from_slice(b"*OSTA UDF Compliant");
        s[240] = 0x02;
        s[241] = 0x01; // UDF 1.02
        // Logical Volume Contents Use (LongAD pointing to FSD at Partition LBN 0)
        s[248..252].copy_from_slice(&(SECTOR_SIZE as u32).to_le_bytes());
        s[252..256].copy_from_slice(&0u32.to_le_bytes());
        s[264..268].copy_from_slice(&6u32.to_le_bytes()); // Map Table Length
        s[268..272].copy_from_slice(&1u32.to_le_bytes()); // Number of Partition Maps
        // Integrity Sequence Extent
        s[432..436].copy_from_slice(&(2u32 * SECTOR_SIZE as u32).to_le_bytes());
        s[436..440].copy_from_slice(&lvid_lba.to_le_bytes());
        // Type 1 Partition Map (6 bytes at offset 440)
        s[440] = 1;
        s[441] = 6;
        s[442..444].copy_from_slice(&1u16.to_le_bytes());
        finalize_udf_tag(s, 6, base + 3, 430);
    }
    // Tag 7: Unallocated Space Descriptor
    {
        let s = sector_mut(img, base + 4);
        s[16..20].copy_from_slice(&5u32.to_le_bytes());
        finalize_udf_tag(s, 7, base + 4, 8);
    }
    // Tag 8: Terminating Descriptor
    write_udf_terminator(img, base + 5);
}

fn write_udf_lvid(img: &mut [u8], lba: u32, part_len: u32, file_count: u32, dir_count: u32) {
    let s = sector_mut(img, lba);
    s[28..32].copy_from_slice(&1u32.to_le_bytes()); // Integrity Type: Close
    s[72..76].copy_from_slice(&1u32.to_le_bytes()); // Number of Partitions
    s[76..80].copy_from_slice(&46u32.to_le_bytes()); // Length of Impl Use
    s[84..88].copy_from_slice(&part_len.to_le_bytes()); // Partition Size
    s[120..124].copy_from_slice(&file_count.to_le_bytes());
    s[124..128].copy_from_slice(&dir_count.to_le_bytes()); // Directories
    s[128..130].copy_from_slice(&0x0102u16.to_le_bytes()); // Min UDF Read Rev 1.02
    s[130..132].copy_from_slice(&0x0102u16.to_le_bytes()); // Min UDF Write Rev 1.02
    s[132..134].copy_from_slice(&0x0102u16.to_le_bytes()); // Max UDF Write Rev 1.02
    finalize_udf_tag(s, 9, lba, 118);
}

fn write_udf_terminator(img: &mut [u8], lba: u32) {
    let s = sector_mut(img, lba);
    finalize_udf_tag(s, 8, lba, 496);
}

fn write_udf_fsd(img: &mut [u8], lba: u32, vol_id: &str, root_fe_part_lbn: u32) {
    let s = sector_mut(img, lba);
    s[28..30].copy_from_slice(&3u16.to_le_bytes()); // Interchange Level
    s[30..32].copy_from_slice(&3u16.to_le_bytes()); // Max Interchange Level
    s[32..36].copy_from_slice(&1u32.to_le_bytes());
    s[36..40].copy_from_slice(&1u32.to_le_bytes());
    s[49..72].copy_from_slice(b"OSTA Compressed Unicode");
    write_dstring(&mut s[112..240], vol_id);
    s[241..264].copy_from_slice(b"OSTA Compressed Unicode");
    write_dstring(&mut s[304..336], vol_id);
    // Root Directory ICB (LongAD at offset 400)
    s[400..404].copy_from_slice(&(SECTOR_SIZE as u32).to_le_bytes());
    s[404..408].copy_from_slice(&root_fe_part_lbn.to_le_bytes());
    s[417..436].copy_from_slice(b"*OSTA UDF Compliant");
    s[440] = 0x02;
    s[441] = 0x01;
    finalize_udf_tag(s, 256, 0, 496);
}

fn write_udf_dir_fe(
    img: &mut [u8],
    abs_lba: u32,
    part_lbn: u32,
    fid_part_lbn: u32,
    fid_bytes: u32,
) {
    let s = sector_mut(img, abs_lba);
    // ECMA-167 ICBTag occupies bytes 16..36
    s[20..22].copy_from_slice(&4u16.to_le_bytes()); // Strategy Type 4
    s[24..26].copy_from_slice(&1u16.to_le_bytes()); // MaxEntries = 1
    s[27] = 4; // File Type 4 = Directory
    // File Entry fields start at byte 36 (after 20-byte ICBTag)
    s[36..40].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes()); // UID
    s[40..44].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes()); // GID
    s[44..48].copy_from_slice(&0x14A5u32.to_le_bytes()); // Read/Exec permissions
    s[48..50].copy_from_slice(&1u16.to_le_bytes()); // Link count
    s[56..64].copy_from_slice(&u64::from(fid_bytes).to_le_bytes()); // Information Length
    if fid_bytes > 0 {
        s[64..72].copy_from_slice(&u64::from(fid_bytes.div_ceil(SECTOR_SIZE as u32)).to_le_bytes()); // Logical Blocks Recorded
        s[172..176].copy_from_slice(&8u32.to_le_bytes()); // Length of Allocation Descriptors (1 ShortAD)
        s[176..180].copy_from_slice(&fid_bytes.to_le_bytes());
        s[180..184].copy_from_slice(&fid_part_lbn.to_le_bytes());
        finalize_udf_tag(s, 261, part_lbn, 168);
    } else {
        finalize_udf_tag(s, 261, part_lbn, 160);
    }
}

fn write_udf_file_fe(
    img: &mut [u8],
    abs_lba: u32,
    part_lbn: u32,
    data_part_lbn: u32,
    byte_len: u32,
) {
    let s = sector_mut(img, abs_lba);
    // ECMA-167 ICBTag occupies bytes 16..36
    s[20..22].copy_from_slice(&4u16.to_le_bytes());
    s[24..26].copy_from_slice(&1u16.to_le_bytes()); // MaxEntries = 1
    s[27] = 5; // File Type 5 = Regular File
    // File Entry fields start at byte 36 (after 20-byte ICBTag)
    s[36..40].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
    s[40..44].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
    s[44..48].copy_from_slice(&0x1084u32.to_le_bytes()); // Read permissions
    s[48..50].copy_from_slice(&1u16.to_le_bytes());
    s[56..64].copy_from_slice(&u64::from(byte_len).to_le_bytes());
    let blocks = u64::from(byte_len.div_ceil(SECTOR_SIZE as u32));
    s[64..72].copy_from_slice(&blocks.to_le_bytes());
    // The upper two bits of a short AD's extent length encode its allocation type.
    // External VOB segments can be exactly 1 GiB and require a second descriptor.
    let mut remaining = byte_len;
    let mut offset = 176;
    let mut sector = data_part_lbn;
    while remaining > 0 {
        let extent = remaining.min(0x3fff_f800);
        s[offset..offset + 4].copy_from_slice(&extent.to_le_bytes());
        s[offset + 4..offset + 8].copy_from_slice(&sector.to_le_bytes());
        remaining -= extent;
        sector += extent.div_ceil(SECTOR_SIZE as u32);
        offset += 8;
    }
    s[172..176].copy_from_slice(&((offset - 176) as u32).to_le_bytes());
    finalize_udf_tag(s, 261, part_lbn, offset - 16);
}

fn write_udf_fid(
    buf: &mut [u8],
    tag_loc: u32,
    chars: u8,
    icb_part_lbn: u32,
    name: Option<&str>,
) -> usize {
    let name_len = name.map_or(0, |n| 1 + n.len());
    let raw_len = 38 + name_len;
    let padded_len = (raw_len + 3) & !3;
    buf[16..18].copy_from_slice(&1u16.to_le_bytes()); // File Version 1
    buf[18] = chars; // File Characteristics (0x02 = Dir, 0x08 = Parent)
    buf[19] = name_len as u8;
    buf[20..24].copy_from_slice(&(SECTOR_SIZE as u32).to_le_bytes());
    buf[24..28].copy_from_slice(&icb_part_lbn.to_le_bytes());
    if let Some(n) = name {
        buf[38] = 8; // OSTA CS0 8-bit
        buf[39..39 + n.len()].copy_from_slice(n.as_bytes());
    }
    finalize_udf_tag(&mut buf[..padded_len], 257, tag_loc, padded_len - 16);
    padded_len
}

fn write_udf_root_fids(
    img: &mut [u8],
    abs_lba: u32,
    root_fe_lbn: u32,
    audio_fe_lbn: u32,
    video_fe_lbn: u32,
    extra: &[(&str, u32)],
) -> u32 {
    let s = sector_mut(img, abs_lba);
    let mut pos = 0;
    pos += write_udf_fid(&mut s[pos..], 2, 0x0A, root_fe_lbn, None);
    pos += write_udf_fid(&mut s[pos..], 2, 0x02, audio_fe_lbn, Some("AUDIO_TS"));
    pos += write_udf_fid(&mut s[pos..], 2, 0x02, video_fe_lbn, Some("VIDEO_TS"));
    for &(name, fe_lbn) in extra {
        pos += write_udf_fid(&mut s[pos..], 2, 0x02, fe_lbn, Some(name));
    }
    pos as u32
}

fn write_udf_dir_fids(
    img: &mut [u8],
    abs_lba: u32,
    fid_part_lbn: u32,
    first_file_entry: u32,
    files: &[(String, u32, u32)],
) -> u32 {
    let start = abs_lba as usize * SECTOR_SIZE;
    let s = &mut img[start..];
    let mut pos = 0;
    pos += write_udf_fid(&mut s[pos..], fid_part_lbn, 0x0A, 1, None);
    for (i, (name, _, _)) in files.iter().enumerate() {
        let fe_lbn = first_file_entry + i as u32;
        let location = fid_part_lbn + (pos / SECTOR_SIZE) as u32;
        pos += write_udf_fid(&mut s[pos..], location, 0x00, fe_lbn, Some(name));
    }
    pos as u32
}
