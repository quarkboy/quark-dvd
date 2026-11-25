//! DDP 2.00 Replication Master Export & `.mds` Layer Break Descriptors.

use std::fs;
use std::io;
use std::path::Path;

use quark_spec::SECTOR_SIZE;

use crate::layer_break::TrackPath;

/// DVD-ROM Data Zone starting Physical Sector Number (`0x030000`).
const DVD_DATA_ZONE_START_PSN: u32 = 0x0003_0000;

/// Configuration for exporting a DVD-Video DDP 2.00 master for optical replication plants.
#[derive(Debug, Clone)]
pub struct DdpMasterConfig {
    pub volume_id: String,
    pub track_path: TrackPath,
    pub layer0_sectors: u32,
    pub layer1_sectors: u32,
}

/// Generated DDP 2.00 control files (`DDPID`, `DDPMS`, `CONTROL.DAT`).
#[derive(Debug, Clone)]
pub struct DdpControlFiles {
    pub ddpid: Vec<u8>,
    pub ddpms: Vec<u8>,
    pub control_dat: Vec<u8>,
}

/// `.mds` layer-break descriptor metadata for dual-layer DVD+R DL / DVD-R DL burning tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MdsLayerBreakDescriptor {
    pub layer_break_lba: u32,
    pub total_sectors: u32,
    pub track_path: TrackPath,
}

fn write_ascii_padded(dst: &mut [u8], text: &str) {
    dst.fill(b' ');
    let bytes = text.as_bytes();
    let n = bytes.len().min(dst.len());
    dst[..n].copy_from_slice(&bytes[..n]);
}

/// Builds a 128-byte DDP 2.00 `DDPID` identifier record.
fn build_ddpid(volume_id: &str) -> Vec<u8> {
    let mut rec = vec![b' '; 128];
    write_ascii_padded(&mut rec[0..8], "DDP 2.00");
    write_ascii_padded(&mut rec[8..21], "0000000000000"); // UPC/EAN
    write_ascii_padded(&mut rec[21..29], "QUARKDVD"); // Master ID
    write_ascii_padded(&mut rec[38..40], "DV"); // DVD Book type
    write_ascii_padded(&mut rec[40..41], "0"); // Type
    write_ascii_padded(&mut rec[41..42], "0"); // Side 0
    write_ascii_padded(&mut rec[42..43], "0"); // Layer 0
    write_ascii_padded(&mut rec[43..51], "DDPMS"); // Map stream filename
    write_ascii_padded(&mut rec[75..128], volume_id);
    rec
}

/// Builds a single 128-byte DDP 2.00 `DDPMS` map stream entry.
fn build_ddpms_entry(
    mpv: &str,
    dst: &str,
    dsp: u32,
    dsl: u32,
    dss: u32,
    sub: &str,
    filename: &str,
) -> [u8; 128] {
    let mut rec = [b' '; 128];
    write_ascii_padded(&mut rec[0..4], mpv);
    write_ascii_padded(&mut rec[4..6], dst);
    write_ascii_padded(&mut rec[6..14], &format!("{dsp:08}"));
    write_ascii_padded(&mut rec[14..22], &format!("{dsl:08}"));
    write_ascii_padded(&mut rec[22..30], &format!("{dss:08}"));
    write_ascii_padded(&mut rec[30..38], sub);
    write_ascii_padded(&mut rec[74..91], filename);
    rec
}

/// Builds a 32 KiB (16-sector) DVD-ROM `CONTROL.DAT` Physical Format Information block.
fn build_control_dat(cfg: &DdpMasterConfig) -> Vec<u8> {
    let mut buf = vec![0u8; 16 * SECTOR_SIZE];
    let dual_layer = cfg.layer1_sectors > 0;
    let total_sectors = cfg.layer0_sectors.saturating_add(cfg.layer1_sectors);

    // Byte 0: Book Type (0 = DVD-ROM) | Part Version (1)
    buf[0] = 0x01;
    // Byte 1: Disc Size (0 = 120mm) | Max Transfer Rate (2 = 10.08 Mbps)
    buf[1] = 0x02;
    // Byte 2: Number of Layers (bits 6..5: 0=1 layer, 1=2 layers) | Track Path (bit 4: 0=PTP, 1=OTP) | Layer Type (bit 0=read-only)
    let layer_bits = if dual_layer { 0x20 } else { 0x00 };
    let path_bit = if dual_layer && cfg.track_path == TrackPath::Otp {
        0x10
    } else {
        0x00
    };
    buf[2] = layer_bits | path_bit | 0x01;
    // Byte 3: Linear Density (0 = 0.267 um/bit) | Track Density (0 = 0.74 um/track)
    buf[3] = 0x00;

    // Bytes 4..16: Data Zone Allocation
    // 4..8: Starting PSN of Data Zone (0x00030000)
    buf[4..8].copy_from_slice(&DVD_DATA_ZONE_START_PSN.to_be_bytes());
    // 8..12: End PSN of Data Zone
    let end_psn = DVD_DATA_ZONE_START_PSN
        .saturating_add(total_sectors)
        .saturating_sub(1);
    buf[8..12].copy_from_slice(&end_psn.to_be_bytes());
    // 12..16: End PSN on Layer 0 (for OTP dual-layer, else 0)
    if dual_layer {
        let l0_end_psn = DVD_DATA_ZONE_START_PSN
            .saturating_add(cfg.layer0_sectors)
            .saturating_sub(1);
        buf[12..16].copy_from_slice(&l0_end_psn.to_be_bytes());
    }

    buf
}

/// Exports DDP 2.00 replication master files (`DDPID`, `DDPMS`, `CONTROL.DAT`, `LAYER0.DAT`,
/// and optional `LAYER1.DAT` for DVD-9) into `output_dir`.
pub fn export_ddp_2_00(
    iso_bytes: &[u8],
    cfg: &DdpMasterConfig,
    output_dir: &Path,
) -> io::Result<DdpControlFiles> {
    if iso_bytes.is_empty() || !iso_bytes.len().is_multiple_of(SECTOR_SIZE) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "ISO image size must be a non-zero multiple of 2048 bytes",
        ));
    }
    let total_iso_sectors = (iso_bytes.len() / SECTOR_SIZE) as u32;
    if cfg.layer0_sectors == 0 || cfg.layer0_sectors > total_iso_sectors {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "invalid layer0_sectors {} for ISO with {total_iso_sectors} sectors",
                cfg.layer0_sectors
            ),
        ));
    }

    fs::create_dir_all(output_dir)?;

    let ddpid = build_ddpid(&cfg.volume_id);
    let control_dat = build_control_dat(cfg);

    let mut ddpms = Vec::new();
    ddpms.extend_from_slice(&build_ddpms_entry(
        "VVVM",
        "C0",
        0,
        16,
        SECTOR_SIZE as u32,
        "CONTROL ",
        "CONTROL.DAT",
    ));
    ddpms.extend_from_slice(&build_ddpms_entry(
        "VVVM",
        "D0",
        0,
        cfg.layer0_sectors,
        SECTOR_SIZE as u32,
        "MAIN    ",
        "LAYER0.DAT",
    ));

    let l0_bytes = (cfg.layer0_sectors as usize) * SECTOR_SIZE;
    fs::write(output_dir.join("LAYER0.DAT"), &iso_bytes[..l0_bytes])?;

    if cfg.layer1_sectors > 0 && l0_bytes < iso_bytes.len() {
        let l1_slice = &iso_bytes[l0_bytes..];
        let l1_secs = (l1_slice.len() / SECTOR_SIZE) as u32;
        ddpms.extend_from_slice(&build_ddpms_entry(
            "VVVM",
            "D1",
            cfg.layer0_sectors,
            l1_secs,
            SECTOR_SIZE as u32,
            "MAIN    ",
            "LAYER1.DAT",
        ));
        fs::write(output_dir.join("LAYER1.DAT"), l1_slice)?;
    }

    fs::write(output_dir.join("DDPID"), &ddpid)?;
    fs::write(output_dir.join("DDPMS"), &ddpms)?;
    fs::write(output_dir.join("CONTROL.DAT"), &control_dat)?;

    Ok(DdpControlFiles {
        ddpid,
        ddpms,
        control_dat,
    })
}

/// Exports a `.mds` sidecar descriptor specifying the exact DVD-9 Layer Break LBA for burning tools.
pub fn export_mds_descriptor(desc: MdsLayerBreakDescriptor, out_path: &Path) -> io::Result<()> {
    if desc.layer_break_lba == 0 || desc.layer_break_lba > desc.total_sectors {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "layer_break_lba must be within 1..=total_sectors",
        ));
    }
    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    // Compact standard Media Descriptor (.mds v1.3) binary layout:
    // 0x00..0x10: "MEDIA DESCRIPTOR" magic
    // 0x10..0x12: Version 1.3
    // 0x12..0x14: Medium type (0x10 = DVD-ROM)
    // 0x14..0x16: Number of sessions (1)
    // 0x16..0x18: Track path flag (0 = PTP, 1 = OTP)
    // 0x18..0x1C: Layer 0 break LBA (u32 LE)
    // 0x1C..0x20: Total disc sectors (u32 LE)
    // 0x20..0x24: Layer 1 sector count (u32 LE)
    // 0x24..0x28: ECC alignment flag (1 if layer_break_lba % 16 == 0)
    // 0x28..0x58: Header padding to 88 bytes
    let mut buf = vec![0u8; 88];
    buf[0..16].copy_from_slice(b"MEDIA DESCRIPTOR");
    buf[16] = 1;
    buf[17] = 3;
    buf[18..20].copy_from_slice(&0x0010u16.to_le_bytes());
    buf[20..22].copy_from_slice(&1u16.to_le_bytes());
    let path_flag: u16 = u16::from(desc.track_path == TrackPath::Otp);
    buf[22..24].copy_from_slice(&path_flag.to_le_bytes());
    buf[24..28].copy_from_slice(&desc.layer_break_lba.to_le_bytes());
    buf[28..32].copy_from_slice(&desc.total_sectors.to_le_bytes());
    let l1_sectors = desc.total_sectors.saturating_sub(desc.layer_break_lba);
    buf[32..36].copy_from_slice(&l1_sectors.to_le_bytes());
    let ecc_ok: u32 = u32::from(desc.layer_break_lba.is_multiple_of(16));
    buf[36..40].copy_from_slice(&ecc_ok.to_le_bytes());

    fs::write(out_path, &buf)
}
