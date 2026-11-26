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
    // ECMA-267: channel bit lengths of 0.133 µm (SL) and 0.147 µm (DL), track pitch 0.74 µm.
    buf[3] = if dual_layer { 0x10 } else { 0x00 };

    // Bytes 4..16: Data Zone Allocation
    // 4..8: Starting PSN of Data Zone (0x00030000)
    buf[4..8].copy_from_slice(&DVD_DATA_ZONE_START_PSN.to_be_bytes());
    // 8..12: End PSN of Data Zone
    let l0_end = DVD_DATA_ZONE_START_PSN + cfg.layer0_sectors - 1;
    let end_psn = if dual_layer && cfg.track_path == TrackPath::Otp {
        buf[12..16].copy_from_slice(&l0_end.to_be_bytes());
        ((!l0_end) & 0x00ff_ffff) + cfg.layer1_sectors - 1
    } else {
        l0_end
    };
    buf[8..12].copy_from_slice(&end_psn.to_be_bytes());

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

    if cfg.layer1_sectors == 0 && cfg.layer0_sectors > crate::layer_break::DVD5_MAX_SECTORS {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "image exceeds DVD-5 capacity; specify a layer break",
        ));
    }
    if cfg.layer1_sectors != total_iso_sectors - cfg.layer0_sectors {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "layer lengths do not match the image",
        ));
    }
    if cfg.layer1_sectors > 0 {
        validate_layer_break(cfg.layer0_sectors, cfg.layer1_sectors, cfg.track_path)?;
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

fn validate_layer_break(l0: u32, l1: u32, path: TrackPath) -> io::Result<()> {
    use crate::layer_break::DVD9_MAX_L0_SECTORS;
    if !l0.is_multiple_of(quark_spec::ECC_BLOCK_SECTORS)
        || l0 > DVD9_MAX_L0_SECTORS
        || l1 > DVD9_MAX_L0_SECTORS
        || (path == TrackPath::Otp && l0 < l1)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid dual-layer capacity, alignment or track-path balance",
        ));
    }
    Ok(())
}

/// Exports a `.mds` sidecar descriptor specifying the exact DVD-9 Layer Break LBA for burning tools.
pub fn export_mds_descriptor(desc: MdsLayerBreakDescriptor, out_path: &Path) -> io::Result<()> {
    let image = out_path.with_extension("iso");
    export_mds_for_image(desc, out_path, &image)
}

/// Writes a descriptor referencing the supplied ISO, which may have a different basename.
pub fn export_mds_for_image(
    desc: MdsLayerBreakDescriptor,
    out_path: &Path,
    image: &Path,
) -> io::Result<()> {
    if (desc.layer_break_lba == desc.total_sectors
        && desc.total_sectors > crate::layer_break::DVD5_MAX_SECTORS)
        || desc.layer_break_lba == 0
        || desc.layer_break_lba > desc.total_sectors
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "layer_break_lba must be within 1..=total_sectors",
        ));
    }
    if desc.layer_break_lba < desc.total_sectors {
        validate_layer_break(
            desc.layer_break_lba,
            desc.total_sectors - desc.layer_break_lba,
            desc.track_path,
        )?;
    }
    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let filename = if image.parent() == out_path.parent() {
        image
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::to_owned)
    } else {
        std::path::absolute(image)?.to_str().map(str::to_owned)
    }
    .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid MDS image filename"))?;

    // MDS 1.x stores a copyright, manufacturer and physical-format block per layer.
    let cfg = DdpMasterConfig {
        volume_id: String::new(),
        track_path: desc.track_path,
        layer0_sectors: desc.layer_break_lba,
        layer1_sectors: desc.total_sectors - desc.layer_break_lba,
    };
    let layers = if cfg.layer1_sectors > 0 { 2 } else { 1 };
    let session = 88 + layers * 4100;
    let track = session + 24;
    let footer = track + 80;
    let name = footer + 16;
    let mut buf = vec![0u8; name];
    let put = |bytes: &mut [u8], off: usize, value: u32| {
        bytes[off..off + 4].copy_from_slice(&value.to_le_bytes());
    };
    buf[..16].copy_from_slice(b"MEDIA DESCRIPTOR");
    buf[16..22].copy_from_slice(&[1, 3, 0x10, 0, 1, 0]);
    put(&mut buf, 64, 88);
    put(&mut buf, 80, session as u32);
    let pfi = build_control_dat(&cfg);
    for layer in 0..layers {
        let pos = 88 + layer * 4100 + 2052;
        buf[pos..pos + SECTOR_SIZE].copy_from_slice(&pfi[..SECTOR_SIZE]);
        if layer == 1 && cfg.track_path == TrackPath::Ptp {
            let end = DVD_DATA_ZONE_START_PSN + cfg.layer1_sectors - 1;
            buf[pos + 8..pos + 12].copy_from_slice(&end.to_be_bytes());
        }
    }
    put(&mut buf, session + 4, desc.total_sectors);
    buf[session + 8..session + 16].copy_from_slice(&[1, 0, 1, 0, 1, 0, 1, 0]);
    put(&mut buf, session + 20, track as u32);
    buf[track] = 0xaa; // Mode 1 user data
    buf[track + 2] = 0x14;
    buf[track + 4] = 1;
    put(&mut buf, track + 12, desc.total_sectors);
    buf[track + 16..track + 18].copy_from_slice(&(SECTOR_SIZE as u16).to_le_bytes());
    put(&mut buf, track + 48, 1);
    put(&mut buf, track + 52, footer as u32);
    put(&mut buf, footer, name as u32);
    put(&mut buf, footer + 4, 1); // UTF-16LE filename
    for unit in filename.encode_utf16().chain(std::iter::once(0)) {
        buf.extend_from_slice(&unit.to_le_bytes());
    }
    fs::write(out_path, buf)
}
