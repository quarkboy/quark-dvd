//! Menu HLI button extraction and live menu I-frame preview decoding via `DiscSource`.

use std::path::Path;

use quark_fs::DiscSource;
use quark_json::{ArrayWriter, JsonWriter};
use quark_spec::types::VideoStandard;
use quark_spec::vob::{Hli, NavPack};

use crate::util::{MAX_MENU_PREVIEW_SECTORS, disasm_cmd, encode_base64};

/// Decodes the opening I-frame of a specific menu cell (`VMGM` or `VTSM`) directly from a
/// `VIDEO_TS` directory or `.iso`/`.img` image into a BMP data URI.
pub fn decode_disc_menu_preview_data_url(
    disc_path: &Path,
    vts_nr: u16,
    vob_id: u16,
    cell_id: u8,
) -> Result<String, String> {
    let mut src = DiscSource::open(disc_path).map_err(|e| e.to_string())?;
    let (vob_name, c_adt) = if vts_nr == 0 {
        let vmg = src.read_vmg_ifo()?;
        ("VIDEO_TS.VOB".to_string(), vmg.vmgm_c_adt)
    } else {
        let vts = src.read_vts_ifo(vts_nr)?;
        (format!("VTS_{vts_nr:02}_0.VOB"), vts.vtsm_c_adt)
    };
    let table = c_adt.ok_or_else(|| "menu C_ADT not present".to_string())?;
    let cell = table
        .cells
        .iter()
        .find(|c| c.vob_id == vob_id && c.cell_id == cell_id)
        .ok_or_else(|| format!("menu cell ({vob_id}/{cell_id}) not found"))?;
    cell_still(&mut src, &[vob_name], cell.start_sector, cell.last_sector)
}

pub(crate) fn disc_flow_still(
    path: &Path,
    domain: &str,
    vts: u16,
    first: u32,
    last: u32,
) -> Result<String, String> {
    let mut src = DiscSource::open(path).map_err(|e| e.to_string())?;
    let names = match domain {
        "VMGM" => vec!["VIDEO_TS.VOB".into()],
        "VTSM" => vec![format!("VTS_{vts:02}_0.VOB")],
        "VTST" => (1..=9)
            .map(|n| format!("VTS_{vts:02}_{n}.VOB"))
            .filter(|name| src.has_file(name))
            .collect(),
        _ => return Err("No video for this location".into()),
    };
    cell_still(&mut src, &names, first, last)
}

fn cell_still(
    src: &mut DiscSource,
    vobs: &[String],
    first: u32,
    last: u32,
) -> Result<String, String> {
    let end_sec = last.min(first.saturating_add(MAX_MENU_PREVIEW_SECTORS));
    let mut cell_vob_bytes =
        Vec::with_capacity((end_sec.saturating_sub(first) as usize + 1) * 2048);
    for s in first..=end_sec {
        let Ok(sec) = src.read_vob_sector(vobs, s) else {
            break;
        };
        cell_vob_bytes.extend_from_slice(&sec);
    }

    let frame = quark_es::mpeg2_decode::decode_mpeg2_iframe(&cell_vob_bytes, 0)
        .map_err(|e| format!("decode cell I-frame: {e}"))?;
    let bmp = frame.to_bmp_bytes();
    Ok(format!("data:image/bmp;base64,{}", encode_base64(&bmp)))
}

/// Extracts all active `VMGM` and `VTSM` menu `HLI` button pages from a `VIDEO_TS` directory or `.iso`/`.img` image.
pub fn extract_menus_json(path: &Path) -> Result<String, String> {
    let mut src = DiscSource::open(path).map_err(|e| e.to_string())?;
    let vmg = src.read_vmg_ifo()?;

    let mut pages: Vec<(&'static str, u16, u16, u8, VideoStandard, Hli)> = Vec::new();

    if let Some(c_adt) = &vmg.vmgm_c_adt {
        let vobs = ["VIDEO_TS.VOB".to_string()];
        for cell in &c_adt.cells {
            if let Ok(sec) = src.read_vob_sector(&vobs, cell.start_sector)
                && let Ok(nav) = NavPack::parse(&sec)
                && nav.pci.hli.gi.hli_ss == 1
                && !nav.pci.hli.button_group(0).is_empty()
            {
                pages.push((
                    "VMGM",
                    0,
                    cell.vob_id,
                    cell.cell_id,
                    vmg.vmgm_video_attr.standard,
                    nav.pci.hli,
                ));
            }
        }
    }

    for vts_nr in 1..=vmg.nr_of_title_sets {
        let Ok(vts) = src.read_vts_ifo(vts_nr) else {
            continue;
        };
        if let Some(c_adt) = &vts.vtsm_c_adt {
            let vobs = [format!("VTS_{vts_nr:02}_0.VOB")];
            for cell in &c_adt.cells {
                if let Ok(sec) = src.read_vob_sector(&vobs, cell.start_sector)
                    && let Ok(nav) = NavPack::parse(&sec)
                    && nav.pci.hli.gi.hli_ss == 1
                    && !nav.pci.hli.button_group(0).is_empty()
                {
                    pages.push((
                        "VTSM",
                        vts_nr,
                        cell.vob_id,
                        cell.cell_id,
                        vts.vtsm_video_attr.standard,
                        nav.pci.hli,
                    ));
                }
            }
        }
    }

    let mut w = JsonWriter::new();
    w.object(|o| {
        o.field_array("menus", |a| {
            for (domain, vts_nr, vob_id, cell_id, standard, hli) in &pages {
                write_menu_page(a, domain, *vts_nr, *vob_id, *cell_id, *standard, hli);
            }
        });
    });
    Ok(w.finish())
}

fn write_menu_page(
    a: &mut ArrayWriter<'_>,
    domain: &str,
    vts_nr: u16,
    vob_id: u16,
    cell_id: u8,
    standard: VideoStandard,
    hli: &Hli,
) {
    let std_str = match standard {
        VideoStandard::Pal => "PAL",
        VideoStandard::Ntsc => "NTSC",
    };
    let id = format!("{domain}:{vts_nr}:{vob_id}:{cell_id}");
    let label = if vts_nr == 0 {
        format!(
            "VMGM Menu (VOB {vob_id} / Cell {cell_id} · {} btn)",
            hli.button_group(0).len()
        )
    } else {
        format!(
            "VTS_{vts_nr:02} Menu (VOB {vob_id} / Cell {cell_id} · {} btn)",
            hli.button_group(0).len()
        )
    };
    a.elem_object(|mo| {
        mo.field("id", id.as_str());
        mo.field("label", label.as_str());
        mo.field("domain", domain);
        mo.field("vts", vts_nr);
        mo.field("vobId", vob_id);
        mo.field("cellId", cell_id);
        mo.field("standard", std_str);
        mo.field_array("buttons", |ba| {
            for (idx, b) in hli.button_group(0).iter().enumerate() {
                let btn_id = idx + 1;
                let btn_label = format!("Button {btn_id}");
                let cmd_str = disasm_cmd(b.command);
                ba.elem_object(|bo| {
                    bo.field("id", btn_id);
                    bo.field("label", btn_label.as_str());
                    bo.field("x1", b.x_start);
                    bo.field("y1", b.y_start);
                    bo.field("x2", b.x_end);
                    bo.field("y2", b.y_end);
                    bo.field("scheme", b.color_scheme.clamp(1, 3));
                    bo.field("up", b.up.max(1));
                    bo.field("down", b.down.max(1));
                    bo.field("left", b.left.max(1));
                    bo.field("right", b.right.max(1));
                    bo.field("command", cmd_str.as_str());
                });
            }
        });
    });
}
