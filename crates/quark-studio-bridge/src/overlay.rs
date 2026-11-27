//! DVD palette/opacity proofs from the authored project and from the published PGC.
use crate::util::encode_base64;
use quark_es::spu::{ButtonHighlight, DecodedSpu, decode_spu_at};
use quark_fs::DiscSource;
use quark_json::{JsonValue, JsonWriter};
use quark_mux::{MuxSpuEvent, demux::SubpictureDemuxer};
use quark_project::{ProjectMenu, QuarkProject};
use quark_spec::{
    types::VideoStandard,
    vob::{Hli, NavPack},
};
use quark_vm::VmDomain;
use std::path::Path;

struct Frame {
    image: Option<DecodedSpu>,
    button: Option<ButtonHighlight>,
    clut: [u32; 16],
    stream: u8,
    group: Option<usize>,
}

impl Frame {
    fn plane(&self, height: usize) -> Result<Vec<u32>, String> {
        let mut plane = vec![0; 720 * height];
        if let Some(im) = &self.image {
            if usize::from(im.y_start) + usize::from(im.height) > height {
                return Err("Overlay extends beyond the DVD raster".into());
            }
            for (y, row) in im
                .mapped_pixels(self.button)
                .chunks_exact(usize::from(im.width))
                .enumerate()
            {
                let offset = (usize::from(im.y_start) + y) * 720 + usize::from(im.x_start);
                for (x, &v) in row.iter().enumerate() {
                    if v & 15 != 0 {
                        plane[offset + x] =
                            (self.clut[usize::from(v >> 4)] & 0x00ff_ffff) << 4 | u32::from(v & 15);
                    }
                }
            }
        }
        Ok(plane)
    }
}

struct View {
    time: u64,
    shift: u32,
    group_bit: u8,
    number: usize,
    state: String,
}
impl View {
    fn frame(
        &self,
        events: &[MuxSpuEvent],
        clut: [u32; 16],
        control: u32,
        active: Option<(&Hli, u32)>,
    ) -> Result<Frame, String> {
        let stream = ((control >> self.shift) & 31) as u8;
        let image = if control >> 31 != 0 {
            events
                .iter()
                .filter(|ev| ev.stream_idx == stream && ev.pts_offset_ticks <= self.time)
                .max_by_key(|ev| ev.pts_offset_ticks)
                .map(|ev| decode_spu_at(&ev.packet, self.time - ev.pts_offset_ticks))
                .transpose()
                .map_err(|e| e.to_string())?
                .flatten()
        } else {
            None
        };
        let mut group = None;
        let mut button = None;
        if let Some((hli, _)) = active.filter(|(h, ptm)| {
            h.gi.hli_ss & 3 != 0
                && ptm.wrapping_sub(h.gi.hli_s_ptm).cast_signed() >= 0
                && (h.gi.hli_e_ptm == u32::MAX
                    || ptm.wrapping_sub(h.gi.hli_e_ptm).cast_signed() < 0)
        }) {
            let count = usize::from(hli.gi.btn_md_groups.clamp(1, 3));
            group = (0..count)
                .find(|&i| hli.gi.btn_group_types[i] & self.group_bit != 0)
                .or_else(|| (0..count).find(|&i| hli.gi.btn_group_types[i] == 0))
                .or_else(|| (count == 1).then_some(0));
            if self.state != "normal"
                && let Some(b) = group.and_then(|g| hli.button_group(g).get(self.number - 1))
                && let Some(s) = b
                    .color_scheme
                    .checked_sub(1)
                    .and_then(|i| hli.color_schemes.get(usize::from(i)))
            {
                button = Some(ButtonHighlight {
                    x1: b.x_start,
                    y1: b.y_start,
                    x2: b.x_end,
                    y2: b.y_end,
                    mapping: if self.state == "selected" { s.0 } else { s.1 },
                });
            }
        }
        Ok(Frame {
            image,
            button,
            clut,
            stream,
            group,
        })
    }

    fn project(&self, m: &ProjectMenu, standard: VideoStandard) -> Result<Frame, String> {
        let events = quark_project::menu_spu_events(m, standard)?;
        let (layout, fallback) = quark_project::menu_navigation(
            m,
            if m.domain == "VMGM" {
                VmDomain::Vmgm
            } else {
                VmDomain::Vtsm
            },
        )?;
        let mut active = fallback
            .as_ref()
            .map(|h| (h, 45_000u32.wrapping_add(self.time as u32)));
        let mut control = 0x8000_0000;
        if let Some(l) = &layout {
            control = l.pgc.subp_control[0];
            if !l.highlights.is_empty() {
                if l.timing.is_empty() && l.highlights.len() > 1 {
                    return Err(
                        "Re-import this menu to proof timed navigation from its VOBU clock".into(),
                    );
                }
                let mut elapsed = 0u64;
                let mut index = 0;
                let mut since = self.time;
                for (i, t) in l.timing.iter().enumerate() {
                    index = i;
                    since = self.time.saturating_sub(elapsed);
                    if since < u64::from(t.ticks) {
                        break;
                    }
                    elapsed += u64::from(t.ticks);
                }
                let current = l
                    .highlights
                    .get(index)
                    .ok_or("Missing timed highlight record")?;
                let origin = current.source_ptm.wrapping_add(since as u32);
                // Status 2 and 3 reuse the previous geometry and palette.
                active = l.highlights[..=index]
                    .iter()
                    .rev()
                    .find(|h| h.hli.gi.hli_ss & 3 < 2)
                    .map(|h| (&h.hli, origin));
            }
        }
        self.frame(&events, m.clut, control, active)
    }

    fn disc(&self, path: &Path, m: &ProjectMenu, pgcn: usize) -> Result<Frame, String> {
        let mut src = DiscSource::open(path).map_err(|e| e.to_string())?;
        let (ut, vob) = if m.domain == "VMGM" {
            (src.read_vmg_ifo()?.vmgm_pgci_ut, "VIDEO_TS.VOB".into())
        } else {
            (
                src.read_vts_ifo(u16::from(m.vts))?.vtsm_pgci_ut,
                format!("VTS_{:02}_0.VOB", m.vts),
            )
        };
        let table = ut.ok_or("Disc has no menu language table in this domain")?;
        let unit = table
            .units
            .iter()
            .find(|u| {
                m.language_unit
                    .is_none_or(|n| n == u16::from_be_bytes(u.language_code))
            })
            .ok_or("Menu language unit missing on disc")?;
        let pgc = &unit
            .pgcit
            .entries
            .get(pgcn)
            .ok_or("Menu PGC missing on disc")?
            .pgc;
        self.read_pgc(&mut src, &[vob], pgc, pgc.subp_control[0])
    }

    fn read_pgc(
        &self,
        src: &mut DiscSource,
        vobs: &[String],
        pgc: &quark_spec::pgc::Pgc,
        control: u32,
    ) -> Result<Frame, String> {
        let mut reader = SubpictureDemuxer::default();
        let mut active = None;
        let mut proof_ptm = 0;
        let mut elapsed = 0u64;
        let mut origin = 0;
        let mut start = 0;
        for cell in &pgc.cell_playback {
            let mut past_frame = false;
            let read = src.read_cell(vobs, cell.first_sector, cell.last_sector, |sector| {
                if NavPack::is_nav_pack(sector) {
                    let nav = NavPack::parse(sector).map_err(std::io::Error::other)?;
                    start = elapsed;
                    origin = nav.pci.vobu_s_ptm;
                    if start > self.time {
                        past_frame = true;
                        return Err(std::io::Error::from(std::io::ErrorKind::Interrupted));
                    }
                    elapsed += u64::from(nav.pci.vobu_e_ptm.wrapping_sub(origin));
                    if start <= self.time {
                        proof_ptm = origin.wrapping_add((self.time - start) as u32);
                        if nav.pci.hli.gi.hli_ss & 3 < 2 {
                            active = Some(nav.pci.hli);
                        }
                    }
                } else {
                    reader
                        .feed(sector, origin, start)
                        .map_err(std::io::Error::other)?;
                }
                Ok(())
            });
            if past_frame {
                break;
            }
            read.map_err(|e| e.to_string())?;
        }
        let events = reader
            .finish()
            .into_iter()
            .flat_map(|(id, events)| {
                events.into_iter().map(move |e| MuxSpuEvent {
                    stream_idx: id - 0x20,
                    pts_offset_ticks: e.pts_90khz,
                    packet: e.packet,
                })
            })
            .collect::<Vec<_>>();
        self.frame(
            &events,
            pgc.palette
                .map(|c| u32::from_be_bytes([0, c.y, c.cr, c.cb])),
            control,
            active.as_ref().map(|h| (h, proof_ptm)),
        )
    }
}

pub(crate) fn proof(req: &JsonValue) -> Result<String, String> {
    let project =
        QuarkProject::from_json_str(req.get_str("projectJson").ok_or("Missing project")?)?;
    let m = project
        .menus
        .iter()
        .find(|m| Some(m.id.as_str()) == req.get_str("menu"))
        .ok_or("Select a project menu")?;
    let standard = if project.settings.standard == "PAL" {
        VideoStandard::Pal
    } else {
        VideoStandard::Ntsc
    };
    let (shift, group_bit) = match req.get_str("mode") {
        Some("wide") => (16, 1),
        Some("letterbox") => (8, 2),
        Some("panScan") => (0, 4),
        Some("standard") => (24, 0),
        _ => return Err("Unknown DVD display mode".into()),
    };
    let state = req.get_str("state").unwrap_or("normal");
    if !["normal", "selected", "activated"].contains(&state) {
        return Err("Unknown button state".into());
    }
    let view = View {
        time: req.get_u64("ticks").ok_or("Invalid playback time")?,
        shift,
        group_bit,
        number: req
            .get_u64("button")
            .filter(|n| (1..=36).contains(n))
            .ok_or("Invalid button number")? as usize,
        state: state.into(),
    };
    let frame = view.project(m, standard)?;
    let raster = if standard == VideoStandard::Pal {
        576
    } else {
        480
    };
    let plane = frame.plane(raster)?;
    let mut diff = None;
    if let Some(path) = req.get_str("disc").filter(|p| !p.trim().is_empty()) {
        let pgcn = project
            .menus
            .iter()
            .take_while(|p| p.id != m.id)
            .filter(|p| p.domain == m.domain && (m.domain == "VMGM" || p.vts == m.vts))
            .count();
        let disc = view.disc(Path::new(path), m, pgcn)?;
        diff = Some(
            plane
                .iter()
                .zip(disc.plane(raster)?)
                .filter(|(a, b)| **a != *b)
                .count(),
        );
    }
    Ok(report(
        &frame,
        &plane,
        diff,
        req.get_bool("mask") == Some(true),
    ))
}

fn report(frame: &Frame, plane: &[u32], diff: Option<usize>, mask: bool) -> String {
    let mut w = JsonWriter::new();
    w.object(|o| {
        o.field("stream", frame.stream);
        if let Some(g) = frame.group {
            o.field("group", g + 1);
        }
        o.field("visiblePixels", plane.iter().filter(|&&p| p != 0).count());
        if let Some(n) = diff {
            o.field("differentPixels", n);
        }
        if let Some(i) = &frame.image {
            o.field("x", i.x_start);
            o.field("y", i.y_start);
            o.field("width", i.width);
            o.field("height", i.height);
            if mask {
                if let Some(changes) = &i.changes {
                    o.field("regionTable", changes.bytes());
                }
                o.field(
                    "pixels",
                    i.pixels
                        .iter()
                        .map(|v| char::from(b'0' + v))
                        .collect::<String>()
                        .as_str(),
                );
                for (k, v) in [("colors", i.colors), ("alpha", i.contrast)] {
                    o.field(k, v.map(|n| format!("{n:x}")).join("").as_str());
                }
            }
            o.field(
                "dataUrl",
                format!(
                    "data:image/png;base64,{}",
                    encode_base64(&i.highlight_png(&frame.clut, frame.button))
                )
                .as_str(),
            );
        }
    });
    w.finish()
}

/// Compare a prepared title track with its physical SPU stream in the authored title PGC.
pub(crate) fn title_proof(req: &JsonValue) -> Result<String, String> {
    let p = QuarkProject::from_json_str(req.get_str("projectJson").ok_or("Missing project")?)?;
    let title = p
        .titles
        .iter()
        .find(|t| Some(t.id.as_str()) == req.get_str("title"))
        .ok_or("Unknown title")?;
    let idx = req
        .get_u64("track")
        .filter(|&i| i < 32)
        .ok_or("Invalid subtitle track")? as usize;
    let track = title
        .subtitle_tracks
        .get(idx)
        .ok_or("Missing subtitle track")?;
    let stream = track.physical_index.unwrap_or(idx as u8);
    let events =
        quark_es::spu::parse_sup_stream(&std::fs::read(&track.path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let events = events
        .into_iter()
        .map(|e| MuxSpuEvent {
            stream_idx: stream,
            pts_offset_ticks: e.pts_90khz,
            packet: e.packet,
        })
        .collect::<Vec<_>>();
    let view = View {
        time: req.get_u64("ticks").ok_or("Invalid playback time")?,
        shift: 0,
        group_bit: 0,
        number: 1,
        state: "normal".into(),
    };
    let control = 0x8000_0000 | u32::from(stream);
    let frame = view.frame(&events, title.clut, control, None)?;
    let height = if p.settings.standard == "PAL" {
        576
    } else {
        480
    };
    let plane = frame.plane(height)?;
    let mut diff = None;
    if let Some(path) = req.get_str("disc").filter(|s| !s.trim().is_empty()) {
        let mut src = DiscSource::open(Path::new(path)).map_err(|e| e.to_string())?;
        let vts = src.read_vts_ifo(u16::from(title.vts))?;
        let index = p
            .titles
            .iter()
            .take_while(|t| t.id != title.id)
            .filter(|t| t.vts == title.vts)
            .count();
        let parts = vts
            .ptt_srpt
            .titles
            .get(index)
            .ok_or("Title missing on disc")?;
        let pgcn = parts.first().ok_or("No chapter in title")?.pgcn;
        if parts.iter().any(|part| part.pgcn != pgcn) {
            return Err("Title spans multiple PGCs".into());
        }
        let pgc = &vts
            .pgcit
            .entries
            .get(usize::from(pgcn.checked_sub(1).ok_or("Invalid title PGC")?))
            .ok_or("Title PGC missing")?
            .pgc;
        let available = pgc.subp_control.iter().any(|&c| {
            c >> 31 != 0
                && [0, 8, 16, 24]
                    .iter()
                    .any(|s| ((c >> s) & 31) == u32::from(stream))
        });
        let vobs = (1..=9)
            .map(|n| format!("VTS_{:02}_{n}.VOB", title.vts))
            .filter(|p| src.has_file(p))
            .collect::<Vec<_>>();
        let disc = view.read_pgc(&mut src, &vobs, pgc, if available { control } else { 0 })?;
        diff = Some(
            plane
                .iter()
                .zip(disc.plane(height)?)
                .filter(|(a, b)| **a != *b)
                .count(),
        );
    }
    Ok(report(&frame, &plane, diff, false))
}
