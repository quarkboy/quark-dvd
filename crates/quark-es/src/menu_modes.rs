//! Multi-Mode 16:9 Widescreen + 4:3 Letterbox / Pan & Scan Menu Authoring.
//!
//! Reference: `docs/Presentation Control Information (PCI) Packet Layout.html` (`#btn_md`).

use quark_spec::vob::{ButtonInfo, Hli, HliGi};

use crate::spu::{SpuEncodeConfig, encode_spu_packet};
use crate::{EsError, EsResult};

/// Display mode assigned to a button group in `HLI_GI.btn_md` (`btngrX_ty`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuDisplayMode {
    /// 4:3 normal display (`type = 0`).
    Normal4x3 = 0,
    /// 16:9 widescreen display (`type = 1`).
    Widescreen16x9 = 1,
    /// 4:3 letterboxed view of a 16:9 menu (`type = 2`).
    Letterbox4x3 = 2,
    /// 4:3 pan & scan view of a 16:9 menu (`type = 4`).
    PanScan4x3 = 4,
}

/// Returns the hardware button count limit for a menu with `mode_count` (`1..=3`) display modes.
/// (1 mode = 36 buttons, 2 modes = 18 buttons, 3 modes = 12 buttons.)
pub fn max_buttons_for_modes(mode_count: usize) -> usize {
    match mode_count {
        0 | 1 => 36,
        2 => 18,
        _ => 12,
    }
}

/// Projects a 16:9 widescreen button rectangle `(x1, y1, x2, y2)` into 4:3 Letterbox vertical
/// coordinates (scaling vertical axis by 3/4 and centering inside `frame_height`: 480 NTSC / 576 PAL).
pub fn project_rect_16x9_to_letterbox(
    x1: u16,
    y1: u16,
    x2: u16,
    y2: u16,
    frame_height: u16,
) -> (u16, u16, u16, u16) {
    let bar = frame_height / 8; // 60 px (NTSC) or 72 px (PAL) top & bottom black bars
    let lb_y1 = bar + (u32::from(y1) * 3 / 4) as u16;
    let lb_y2 = bar + (u32::from(y2) * 3 / 4) as u16;
    (x1, lb_y1, x2, lb_y2)
}

/// Projects a 16:9 widescreen button rectangle `(x1, y1, x2, y2)` into 4:3 Pan & Scan horizontal
/// coordinates (cropping 90 px on each horizontal side and scaling the central 540 px to 720 px).
pub fn project_rect_16x9_to_panscan(x1: u16, y1: u16, x2: u16, y2: u16) -> (u16, u16, u16, u16) {
    let scale_x = |x: u16| -> u16 {
        let shifted = x.saturating_sub(90);
        ((u32::from(shifted) * 4) / 3).min(718) as u16
    };
    let ps_x1 = scale_x(x1);
    let ps_x2 = scale_x(x2).max(ps_x1.saturating_add(4)).min(720);
    (ps_x1, y1, ps_x2, y2)
}

/// One display mode's button rectangles + 2-bit indexed subpicture overlay bitmap.
#[derive(Debug, Clone)]
pub struct MenuModeLayer {
    pub mode: MenuDisplayMode,
    pub buttons: Vec<ButtonInfo>,
    pub overlay_pixels: Vec<u8>,
    pub width: u16,
    pub height: u16,
}

/// Multi-mode menu specification (up to 3 display modes mapped to synchronized SPU streams).
#[derive(Debug, Clone)]
pub struct MultiModeMenuSpec {
    pub layers: Vec<MenuModeLayer>,
}

/// Compiles a multi-mode menu into a unified `Hli` (with populated `btn_md_groups`,
/// `btn_group_types`, and per-group `BTN_IT` slots) plus one encoded forced SPU packet per display mode.
pub fn compile_multimode_menu(spec: &MultiModeMenuSpec) -> EsResult<(Hli, Vec<Vec<u8>>)> {
    let mode_count = spec.layers.len();
    if !(1..=3).contains(&mode_count) {
        return Err(EsError::InvalidStream {
            kind: "MultiModeMenu",
            message: format!("display mode count must be 1..=3 (got {mode_count})"),
        });
    }

    let max_btns = max_buttons_for_modes(mode_count);
    let btn_count = spec.layers[0].buttons.len();
    if btn_count == 0 || btn_count > max_btns {
        return Err(EsError::InvalidStream {
            kind: "MultiModeMenu",
            message: format!(
                "button count {btn_count} out of range 1..={max_btns} for {mode_count} display mode(s)"
            ),
        });
    }

    let mut group_types = [0u8; 3];
    // DVD-Video hardware players index button group `idx` at `idx * max_btns + btn_idx`
    // inside the 36-entry `BTN_IT` table (stride 36 for 1 mode, 18 for 2 modes, 12 for 3 modes).
    let mut all_buttons = vec![ButtonInfo::default(); 36];
    let mut spu_packets = Vec::with_capacity(mode_count);

    for (idx, layer) in spec.layers.iter().enumerate() {
        if layer.buttons.len() != btn_count {
            return Err(EsError::InvalidStream {
                kind: "MultiModeMenu",
                message: format!(
                    "layer {idx} ({:?}) has {} buttons, expected {btn_count} to match layer 0",
                    layer.mode,
                    layer.buttons.len()
                ),
            });
        }
        // Reject duplicate display modes
        if spec.layers[..idx]
            .iter()
            .any(|prev| prev.mode == layer.mode)
        {
            return Err(EsError::InvalidStream {
                kind: "MultiModeMenu",
                message: format!("duplicate display mode {:?}", layer.mode),
            });
        }
        // Validate pairwise non-overlap within each display mode
        for i in 0..layer.buttons.len() {
            for j in (i + 1)..layer.buttons.len() {
                if layer.buttons[i].overlaps(&layer.buttons[j]) {
                    return Err(EsError::InvalidStream {
                        kind: "MultiModeMenu",
                        message: format!(
                            "buttons {} and {} overlap in {:?} layer",
                            i + 1,
                            j + 1,
                            layer.mode
                        ),
                    });
                }
            }
        }

        group_types[idx] = layer.mode as u8;
        let base = idx * max_btns;
        all_buttons[base..base + btn_count].copy_from_slice(&layer.buttons);

        let spu_cfg = SpuEncodeConfig {
            x_start: 0,
            y_start: 0,
            width: layer.width,
            height: layer.height,
            colors: [3, 2, 1, 0],
            contrast: [15, 15, 15, 0],
            forced: true,
            duration_ticks: None,
        };
        spu_packets.push(encode_spu_packet(&layer.overlay_pixels, &spu_cfg)?);
    }

    let hli = Hli {
        gi: HliGi {
            hli_ss: 1,
            hli_s_ptm: 45_000,
            hli_e_ptm: 0xFFFF_FFFF,
            btn_se_e_ptm: 0xFFFF_FFFF,
            btn_md_groups: mode_count as u8,
            btn_group_types: group_types,
            btn_offset: 0,
            nr_of_buttons: btn_count as u8,
            nr_of_numeric_buttons: btn_count as u8,
            forced_selected_btn: 1,
            forced_activated_btn: 0,
        },
        color_schemes: [
            (0x2130_FF00, 0x5120_FF00),
            (0x3120_FF00, 0x1320_FF00),
            (0xE120_FF00, 0x21E0_FF00),
        ],
        buttons: all_buttons,
    };

    Ok((hli, spu_packets))
}
