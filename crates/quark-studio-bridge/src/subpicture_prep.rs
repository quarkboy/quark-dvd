//! Subtitle & subpicture preparation backend: reads `.qspu.json`, `.srt`, `.ass`/`.ssa`,
//! `.sst`/`.son`, and binary `.sup` streams, proofs cues with a title's `PGC_CLUT`, and
//! compiles DVD-compliant `.sup` subpicture streams.

use std::{fs, io::Write, path::Path};

use crate::util::encode_base64;
use quark_es::spu::{
    SpuEncodeConfig, SupEvent, decode_spu_at, encode_image_to_spu, encode_spu_with_color_changes,
    write_sup_stream,
};
use quark_json::{JsonValue, JsonWriter};

fn number(req: &JsonValue, key: &str) -> Result<u16, String> {
    req.get_u64(key)
        .and_then(|v| u16::try_from(v).ok())
        .ok_or_else(|| format!("Invalid {key}"))
}
fn mapping(cue: &JsonValue, key: &str) -> Result<[u8; 4], String> {
    let s = cue.get_str(key).ok_or_else(|| format!("Missing {key}"))?;
    if s.len() != 4 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("{key} needs four hexadecimal digits"));
    }
    let mut v = [0; 4];
    for (i, c) in s.chars().enumerate() {
        v[i] = c.to_digit(16).unwrap() as u8;
    }
    Ok(v)
}

pub(crate) fn prepare(req: &JsonValue) -> Result<String, String> {
    let height = match req.get_str("standard") {
        Some("PAL") => 576,
        Some("NTSC") => 480,
        _ => return Err("Select PAL or NTSC".into()),
    };
    let cues = req.get_array("cues").ok_or("Missing cue list")?;
    if cues.is_empty() {
        return Err("Add at least one cue".into());
    }
    let menu = req.get_bool("menu") == Some(true);
    if menu && cues.len() != 1 {
        return Err("A static menu mask requires one bitmap".into());
    }
    let mut events = Vec::new();
    let mut end = 0;
    for (i, cue) in cues.iter().enumerate() {
        let result = (|| {
            let pts = cue.get_u64("startTicks").ok_or("Invalid cue start")?;
            let duration = if menu {
                None
            } else {
                let stop = cue.get_u64("endTicks").ok_or("Invalid cue end")?;
                if pts < end {
                    return Err("Cue overlaps its predecessor or is out of order".to_string());
                }
                let duration = stop
                    .checked_sub(pts)
                    .filter(|d| (1024..=67_108_863).contains(d))
                    .ok_or("Duration must fit the DVD display clock (12 ms to 745 s)")?;
                end = stop;
                Some(duration as u32)
            };
            let cfg = SpuEncodeConfig {
                x_start: number(cue, "x")?,
                y_start: number(cue, "y")?,
                width: 0,
                height: 0,
                colors: mapping(cue, "colors")?,
                contrast: mapping(cue, "alpha")?,
                forced: menu || cue.get_bool("forced") == Some(true),
                duration_ticks: duration,
            };
            let packet = if let Some(path) = cue.get_str("image").filter(|p| !p.is_empty()) {
                let bytes = fs::read(path).map_err(|e| format!("Read {path}: {e}"))?;
                encode_image_to_spu(&bytes, &cfg)
            } else {
                let width = number(cue, "width")?;
                let height = number(cue, "height")?;
                let src = cue.get_str("pixels").ok_or("Missing indexed artwork")?;
                if src.len() != usize::from(width) * usize::from(height) || src.len() > 720 * 576 {
                    return Err("Invalid indexed artwork size".into());
                }
                let pixels = src
                    .bytes()
                    .map(|b| b.wrapping_sub(b'0'))
                    .collect::<Vec<_>>();
                let changes = cue
                    .get_array("regionTable")
                    .map(|a| {
                        let bytes = a
                            .iter()
                            .map(|n| {
                                n.as_u64()
                                    .and_then(|v| u8::try_from(v).ok())
                                    .ok_or("Invalid region table byte")
                            })
                            .collect::<Result<Vec<_>, _>>()?;
                        quark_spec::spu::parse_color_regions(&bytes).map_err(|e| e.to_string())
                    })
                    .transpose()?;
                encode_spu_with_color_changes(
                    &pixels,
                    &SpuEncodeConfig {
                        width,
                        height,
                        ..cfg
                    },
                    changes,
                )
            }
            .map_err(|e| e.to_string())?;
            let decoded = quark_es::spu::decode_spu_packet(&packet).map_err(|e| e.to_string())?;
            if u32::from(decoded.y_start) + u32::from(decoded.height) > height {
                return Err("Artwork extends below this project's raster".into());
            }
            Ok(SupEvent {
                pts_90khz: pts,
                packet,
            })
        })()
        .map_err(|e: String| format!("Cue {}: {e}", i + 1))?;
        events.push(result);
    }
    let bytes = write_sup_stream(&events);
    let mut w = JsonWriter::new();
    if let Some(path) = req.get_str("output") {
        let path = Path::new(path);
        if !path
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("sup"))
        {
            return Err("Choose a .sup output file".into());
        }
        let folder = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut staged = tempfile::NamedTempFile::new_in(folder).map_err(|e| e.to_string())?;
        staged.write_all(&bytes).map_err(|e| e.to_string())?;
        staged.as_file().sync_all().map_err(|e| e.to_string())?;
        if req.get_bool("update") == Some(true) {
            staged
                .persist(path)
                .map_err(|e| format!("Update prepared asset: {}", e.error))?;
        } else {
            staged
                .persist_noclobber(path)
                .map_err(|e| format!("Save prepared asset (choose a new filename): {}", e.error))?;
        }
        w.object(|o| {
            o.field("bytes", bytes.len());
            o.field("events", events.len());
        });
    } else {
        let mut clut = [0u32; 16];
        let entries = req
            .get_array("clut")
            .filter(|a| a.len() == 16)
            .ok_or("Expected a 16-color PGC palette")?;
        for (v, n) in clut.iter_mut().zip(entries) {
            *v = n
                .as_u64()
                .filter(|x| *x <= 0x00ff_ffff)
                .ok_or("Invalid palette word")? as u32;
        }
        let t = req.get_u64("ticks").ok_or("Invalid preview time")?;
        let image = events
            .iter()
            .rev()
            .find(|e| e.pts_90khz <= t)
            .map(|e| decode_spu_at(&e.packet, t - e.pts_90khz))
            .transpose()
            .map_err(|e| e.to_string())?
            .flatten();
        w.object(|o| {
            o.field("bytes", bytes.len());
            if let Some(im) = image {
                o.field("x", im.x_start);
                o.field("y", im.y_start);
                o.field("width", im.width);
                o.field("height", im.height);
                o.field(
                    "dataUrl",
                    format!(
                        "data:image/png;base64,{}",
                        encode_base64(&im.to_rgba_png_bytes(&clut))
                    )
                    .as_str(),
                );
            }
        });
    }
    Ok(w.finish())
}

fn spu_stop_delay_ticks(packet: &[u8]) -> Option<u64> {
    if packet.len() < 4 {
        return None;
    }
    let mut offset = usize::from(u16::from_be_bytes([packet[2], packet[3]]));
    let mut visited = std::collections::HashSet::new();
    while offset + 4 <= packet.len() && visited.insert(offset) {
        let stm = u64::from(u16::from_be_bytes([packet[offset], packet[offset + 1]]));
        let next = usize::from(u16::from_be_bytes([packet[offset + 2], packet[offset + 3]]));
        let mut r = quark_spec::io::Reader::new(&packet[offset + 4..]);
        if let Ok(cmds) = quark_spec::spu::parse_dcsq_commands(&mut r)
            && cmds
                .iter()
                .any(|c| matches!(c, quark_spec::spu::SpuCommand::StopDisplay))
        {
            return Some(stm * 1024);
        }
        if next <= offset {
            break;
        }
        offset = next;
    }
    None
}

pub(crate) fn read_source(req: &JsonValue) -> Result<String, String> {
    let path = Path::new(req.get_str("path").ok_or("Missing source path")?);
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mut w = JsonWriter::new();
    let hex = |v: [u8; 4]| v.map(|n| format!("{n:x}")).join("");

    if ext == "sup" {
        let bytes = fs::read(path).map_err(|e| format!("Read {}: {e}", path.display()))?;
        let events = quark_es::spu::parse_sup_stream(&bytes).map_err(|e| e.to_string())?;
        if events.is_empty() {
            return Err("SUP file contains no subpicture events".into());
        }
        w.object(|o| {
            o.field_array("cues", |a| {
                for (i, ev) in events.iter().enumerate() {
                    if let Ok(decoded) = quark_es::spu::decode_spu_packet(&ev.packet) {
                        let next_pts = events.get(i + 1).map(|n| n.pts_90khz);
                        let raw_dur = spu_stop_delay_ticks(&ev.packet).unwrap_or_else(|| {
                            next_pts
                                .and_then(|n| n.checked_sub(ev.pts_90khz))
                                .filter(|&d| d >= 1024)
                                .unwrap_or(180_000)
                        });
                        let end_ticks = match next_pts {
                            Some(n) if ev.pts_90khz + raw_dur > n && n > ev.pts_90khz => n,
                            _ => ev.pts_90khz + raw_dur.max(1024),
                        };
                        let pixels: String = decoded
                            .pixels
                            .iter()
                            .map(|&p| char::from(b'0' + (p & 3)))
                            .collect();
                        a.elem_object(|c| {
                            c.field("startTicks", ev.pts_90khz);
                            c.field("endTicks", end_ticks);
                            c.field("forced", decoded.forced);
                            c.field("x", decoded.x_start);
                            c.field("y", decoded.y_start);
                            c.field("width", decoded.width);
                            c.field("height", decoded.height);
                            c.field("pixels", pixels.as_str());
                            c.field("image", "");
                            c.field("text", "");
                            c.field("colors", hex(decoded.colors).as_str());
                            c.field("alpha", hex(decoded.contrast).as_str());
                        });
                    }
                }
            });
        });
        return Ok(w.finish());
    }

    let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
    if matches!(ext.as_str(), "sst" | "son") {
        let standard = if req.get_str("standard") == Some("PAL") {
            quark_spec::types::VideoStandard::Pal
        } else {
            quark_spec::types::VideoStandard::Ntsc
        };
        let s = quark_es::sub_scripts::parse_subtitle_script(&text, standard)
            .map_err(|e| e.to_string())?;
        let folder = path
            .parent()
            .unwrap_or(Path::new("."))
            .join(s.directory.as_deref().unwrap_or(""));
        w.object(|o| {
            o.field_array("cues", |a| {
                for e in &s.entries {
                    a.elem_object(|c| {
                        c.field("startTicks", e.start_pts_90khz);
                        c.field("endTicks", e.start_pts_90khz + u64::from(e.duration_ticks));
                        c.field("forced", e.forced);
                        c.field("x", s.display_area.0);
                        c.field("y", s.display_area.1);
                        c.field("image", folder.join(&e.filename).to_string_lossy().as_ref());
                        c.field("text", "");
                        c.field("colors", hex(s.colors).as_str());
                        c.field("alpha", hex(s.contrast).as_str());
                    });
                }
            });
        });
    } else {
        w.object(|o| o.field("content", text.as_str()));
    }
    Ok(w.finish())
}
