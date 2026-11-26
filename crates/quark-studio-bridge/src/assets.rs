//! Asset probing, folder scanning, image/MPEG-2/subtitle preview decoding, and chapter GOP snapping.

use std::fs::{self, File};
use std::io::Read as _;
use std::path::Path;

use quark_es::audio::analyze_audio_auto;
use quark_es::mpeg2::{analyze_mpeg2_video, build_synthetic_mpeg2_stream};
use quark_es::spu::parse_sup_stream;
use quark_json::JsonWriter;
use quark_spec::types::VideoStandard;

use crate::util::{
    ASSET_PROBE_MAX_BYTES, MAX_IMAGE_DATA_URL_BYTES, encode_base64, ext_lower, read_prefix,
};

/// Probes an elementary stream (`.m2v`/`.m1v`/`.ac3`/`.mp2`/`.wav`/`.sup`) or image
/// (`.png`/`.jpg`/`.webp`/`.bmp`/`.svg`) and returns JSON metadata & DVD compliance data.
pub fn probe_asset_json(path: &Path) -> Result<String, String> {
    let ext = ext_lower(path);

    if matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "bmp" | "svg"
    ) {
        let (bytes, total_bytes) = read_prefix(path, 256 * 1024)?;
        let (w, h) = parse_image_dimensions(&ext, &bytes);
        let dvd_match = matches!((w, h), (720 | 704 | 352, 480 | 576));
        let codec = ext.to_ascii_uppercase();
        let mut wtr = JsonWriter::new();
        wtr.object(|o| {
            o.field("kind", "image");
            o.field("codec", codec.as_str());
            o.field("width", w);
            o.field("height", h);
            o.field("bytes", total_bytes);
            o.field("dvdResolutionMatch", dvd_match);
            o.field("compliant", true);
        });
        return Ok(wtr.finish());
    }

    let (bytes, total_bytes) = read_prefix(path, ASSET_PROBE_MAX_BYTES)?;

    if ext == "sup"
        && let Ok(events) = parse_sup_stream(&bytes)
    {
        return Ok(format_subp_probe(
            events.len(),
            total_bytes,
            !events.is_empty(),
        ));
    }

    if matches!(ext.as_str(), "ac3" | "mp2" | "mpa" | "wav" | "lpcm" | "dts")
        && let Ok(aud) = analyze_audio_auto(&bytes)
    {
        return Ok(format_audio_probe(&aud));
    }

    if let Ok(vid) = analyze_mpeg2_video(&bytes) {
        let std_s = format!("{:?}", vid.standard);
        let mut wtr = JsonWriter::new();
        wtr.object(|o| {
            o.field("kind", "video");
            o.field("codec", if vid.is_mpeg2 { "MPEG-2" } else { "MPEG-1" });
            o.field("standard", std_s.as_str());
            o.field("width", vid.width);
            o.field("height", vid.height);
            o.field("bitrateKbps", vid.bitrate_bps / 1000);
            o.field("gops", vid.gops.len());
            o.field("frames", vid.total_frames);
            o.field("line21CcField1", vid.line21_cc_field1);
            o.field("line21CcField2", vid.line21_cc_field2);
            o.field("compliant", vid.is_dvd_compliant());
        });
        return Ok(wtr.finish());
    }

    if let Ok(aud) = analyze_audio_auto(&bytes) {
        return Ok(format_audio_probe(&aud));
    }

    if let Ok(events) = parse_sup_stream(&bytes)
        && !events.is_empty()
    {
        return Ok(format_subp_probe(events.len(), total_bytes, true));
    }

    Err("unrecognized asset format".to_string())
}

fn format_audio_probe(aud: &quark_es::audio::AudioStreamInfo) -> String {
    let codec_s = format!("{:?}", aud.coding_mode);
    let mut wtr = JsonWriter::new();
    wtr.object(|o| {
        o.field("kind", "audio");
        o.field("codec", codec_s.as_str());
        o.field("sampleRateHz", aud.sample_rate_hz);
        o.field("channels", aud.channels);
        o.field("bitrateKbps", aud.bitrate_kbps);
        o.field("frames", aud.frames.len());
        o.field("compliant", aud.is_dvd_compliant());
    });
    wtr.finish()
}

fn format_subp_probe(events: usize, bytes: u64, compliant: bool) -> String {
    let mut wtr = JsonWriter::new();
    wtr.object(|o| {
        o.field("kind", "subp");
        o.field("codec", "SPU-RLE (.sup)");
        o.field("events", events);
        o.field("bytes", bytes);
        o.field("compliant", compliant);
    });
    wtr.finish()
}

fn parse_image_dimensions(ext: &str, bytes: &[u8]) -> (u32, u32) {
    // PNG IHDR: bytes 16..20 width, 20..24 height (big-endian)
    if ext == "png" && bytes.len() >= 24 && bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        return (w, h);
    }
    // BMP DIB header: bytes 18..22 width, 22..26 height (little-endian)
    if ext == "bmp" && bytes.len() >= 26 && bytes.starts_with(b"BM") {
        let w = u32::from_le_bytes([bytes[18], bytes[19], bytes[20], bytes[21]]);
        let h = i32::from_le_bytes([bytes[22], bytes[23], bytes[24], bytes[25]]).unsigned_abs();
        return (w, h);
    }
    // JPEG SOF0..SOF15 marker scan (excluding DHT/DAC/JPG)
    if (ext == "jpg" || ext == "jpeg") && bytes.len() >= 4 && bytes[0] == 0xFF && bytes[1] == 0xD8 {
        let mut i = 2usize;
        while i + 9 < bytes.len() {
            while i < bytes.len() && bytes[i] == 0xFF {
                i += 1;
            }
            if i + 7 >= bytes.len() {
                break;
            }
            let marker = bytes[i];
            i += 1;
            if matches!(marker, 0xD8 | 0xD9 | 0x01 | 0xD0..=0xD7) {
                continue;
            }
            let seg_len = usize::from(u16::from_be_bytes([bytes[i], bytes[i + 1]]));
            if matches!(
                marker,
                0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF
            ) && i + 7 <= bytes.len()
            {
                let h = u32::from(u16::from_be_bytes([bytes[i + 3], bytes[i + 4]]));
                let w = u32::from(u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]));
                return (w, h);
            }
            if seg_len < 2 {
                break;
            }
            i = i.saturating_add(seg_len);
        }
    }
    (0, 0)
}

/// Reads a local image file and returns a `data:<mime>;base64,...` URI for WebView preview.
pub fn read_file_data_url(path: &Path) -> Result<String, String> {
    let ext = ext_lower(path);
    let mime = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        _ => return Err(format!("unsupported preview image extension `.{ext}`")),
    };
    let meta_len = fs::metadata(path)
        .map_err(|e| format!("stat {}: {e}", path.display()))?
        .len();
    if meta_len > MAX_IMAGE_DATA_URL_BYTES as u64 {
        return Err("image exceeds 20 MiB preview limit".to_string());
    }
    let bytes = fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    if bytes.len() > MAX_IMAGE_DATA_URL_BYTES {
        return Err("image exceeds 20 MiB preview limit".to_string());
    }
    Ok(format!("data:{mime};base64,{}", encode_base64(&bytes)))
}

/// Scans a folder for prepared DVD authoring assets (video, audio, subtitles, images).
pub fn scan_asset_folder_json(path: &Path) -> Result<String, String> {
    let dir = if path.is_file() {
        path.parent()
            .map_or_else(|| path.to_path_buf(), Path::to_path_buf)
    } else {
        path.to_path_buf()
    };
    let read_dir = fs::read_dir(&dir).map_err(|e| format!("read_dir {}: {e}", dir.display()))?;
    let mut items: Vec<(String, String, &'static str, u64)> = Vec::new();
    for entry in read_dir.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let ext = ext_lower(&p);
        let category = match ext.as_str() {
            "m2v" | "m1v" | "mpv" => "video",
            "ac3" | "mp2" | "mpa" | "wav" | "lpcm" => "audio",
            "sup" => "subp",
            "png" | "jpg" | "jpeg" | "webp" | "bmp" | "svg" => "image",
            _ => continue,
        };
        let name = entry.file_name().to_string_lossy().to_string();
        let size = entry.metadata().map_or(0, |m| m.len());
        items.push((name, p.to_string_lossy().to_string(), category, size));
    }
    items.sort_by(|a, b| {
        a.2.cmp(b.2)
            .then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase()))
    });

    let mut w = JsonWriter::new();
    w.object(|o| {
        o.field_array("assets", |a| {
            for (name, full_path, category, size) in &items {
                a.elem_object(|ao| {
                    ao.field("name", name.as_str());
                    ao.field("path", full_path.as_str());
                    ao.field("category", *category);
                    ao.field("size", *size);
                });
            }
        });
    });
    Ok(w.finish())
}

/// Decodes the `iframe_index`-th I-frame from an `.m2v`/`.m1v`/`.VOB` file into a BMP data URI.
pub fn decode_mpeg2_preview_data_url(path: &Path, iframe_index: usize) -> Result<String, String> {
    let mut f = File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
    let max_bytes: u64 = if iframe_index == 0 {
        4 * 1024 * 1024
    } else {
        64 * 1024 * 1024
    };
    let mut buf = Vec::new();
    f.by_ref()
        .take(max_bytes)
        .read_to_end(&mut buf)
        .map_err(|e| format!("read {}: {e}", path.display()))?;
    let frame = quark_es::mpeg2_decode::decode_mpeg2_iframe(&buf, iframe_index)
        .map_err(|e| format!("decode MPEG-2 I-frame #{iframe_index}: {e}"))?;
    let bmp = frame.to_bmp_bytes();
    Ok(format!("data:image/bmp;base64,{}", encode_base64(&bmp)))
}

/// Decodes a subtitle event from a `.sup`, `.sst`, `.son`, or `.png`/`.bmp` asset and renders
/// it with the supplied 16-entry `PGC_CLUT` (`0x00YYCbCr`) into a transparent RGBA PNG data URI.
pub fn decode_subtitle_preview_json(
    sub_path: &Path,
    event_index: usize,
    clut: &[u32; 16],
) -> Result<String, String> {
    let ext = ext_lower(sub_path);

    let (event_count, pts_ms, decoded) = if ext == "sup" {
        let bytes = fs::read(sub_path).map_err(|e| format!("read {}: {e}", sub_path.display()))?;
        let events =
            quark_es::spu::parse_sup_stream(&bytes).map_err(|e| format!("parse .sup: {e}"))?;
        if events.is_empty() {
            return Err("subtitle .sup file contains 0 events".to_string());
        }
        let idx = event_index.min(events.len() - 1);
        let ev = &events[idx];
        let spu = quark_es::spu::decode_spu_packet(&ev.packet)
            .map_err(|e| format!("decode SPU event #{idx}: {e}"))?;
        (events.len(), ev.pts_90khz / 90, spu)
    } else if ext == "sst" || ext == "son" {
        let text = fs::read_to_string(sub_path)
            .map_err(|e| format!("read {}: {e}", sub_path.display()))?;
        let script = quark_es::sub_scripts::parse_subtitle_script(&text, VideoStandard::Ntsc)
            .map_err(|e| format!("parse subtitle script: {e}"))?;
        if script.entries.is_empty() {
            return Err("subtitle script contains 0 entries".to_string());
        }
        let idx = event_index.min(script.entries.len() - 1);
        let entry = &script.entries[idx];
        let base_dir = sub_path.parent().unwrap_or_else(|| Path::new("."));
        let img_path = script.directory.as_deref().map_or_else(
            || base_dir.join(&entry.filename),
            |d| base_dir.join(d).join(&entry.filename),
        );
        let img_bytes =
            fs::read(&img_path).map_err(|e| format!("read {}: {e}", img_path.display()))?;
        let (x1, y1, x2, y2) = script.display_area;
        let cfg = quark_es::spu::SpuEncodeConfig {
            x_start: x1,
            y_start: y1,
            width: x2.saturating_sub(x1).saturating_add(1).min(720),
            height: y2.saturating_sub(y1).saturating_add(1).min(576),
            colors: script.colors,
            contrast: script.contrast,
            forced: entry.forced,
            duration_ticks: Some(entry.duration_ticks),
        };
        let pkt = quark_es::spu::encode_image_to_spu(&img_bytes, &cfg)
            .map_err(|e| format!("encode subtitle image: {e}"))?;
        let spu = quark_es::spu::decode_spu_packet(&pkt).map_err(|e| format!("decode SPU: {e}"))?;
        (script.entries.len(), entry.start_pts_90khz / 90, spu)
    } else if ext == "png" || ext == "bmp" {
        let img_bytes =
            fs::read(sub_path).map_err(|e| format!("read {}: {e}", sub_path.display()))?;
        let cfg = quark_es::spu::SpuEncodeConfig {
            x_start: 0,
            y_start: 0,
            width: 720,
            height: 480,
            colors: [3, 2, 1, 0],
            contrast: [15, 15, 15, 0],
            forced: false,
            duration_ticks: None,
        };
        let pkt = quark_es::spu::encode_image_to_spu(&img_bytes, &cfg)
            .map_err(|e| format!("encode image to SPU: {e}"))?;
        let spu = quark_es::spu::decode_spu_packet(&pkt).map_err(|e| format!("decode SPU: {e}"))?;
        (1, 0, spu)
    } else {
        return Err(format!(
            "unsupported subtitle preview format `.{ext}` (expected .sup, .sst, .son, .png, or .bmp)"
        ));
    };

    let png_bytes = decoded.to_rgba_png_bytes(clut);
    let data_url = format!("data:image/png;base64,{}", encode_base64(&png_bytes));
    let mut w = JsonWriter::new();
    w.object(|o| {
        o.field("eventCount", event_count);
        o.field("eventIndex", event_index.min(event_count.saturating_sub(1)));
        o.field("ptsMs", pts_ms);
        o.field("x", decoded.x_start);
        o.field("y", decoded.y_start);
        o.field("width", decoded.width);
        o.field("height", decoded.height);
        o.field("colors", &decoded.colors[..]);
        o.field("contrast", &decoded.contrast[..]);
        o.field("forced", decoded.forced);
        o.field("pngDataUrl", data_url.as_str());
    });
    Ok(w.finish())
}

/// Snaps `CellTimes.txt` frame numbers (or `HH:MM:SS:FF` timecodes) to exact MPEG-2 GOP I-frames.
pub fn snap_chapters_json(
    video_path: &Path,
    celltimes_text: &str,
    standard: &str,
) -> Result<String, String> {
    let std_enum = if standard.eq_ignore_ascii_case("pal") {
        VideoStandard::Pal
    } else {
        VideoStandard::Ntsc
    };
    let fps: u64 = if std_enum == VideoStandard::Pal {
        25
    } else {
        30
    };

    let vid_bytes = if video_path.as_os_str().is_empty() {
        build_synthetic_mpeg2_stream(std_enum, 10, 12)
    } else {
        fs::read(video_path).map_err(|e| format!("read video {}: {e}", video_path.display()))?
    };
    let info = analyze_mpeg2_video(&vid_bytes).map_err(|e| format!("analyze MPEG-2: {e}"))?;

    let mut requested_frames: Vec<u64> = Vec::new();
    for raw in celltimes_text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        if line.contains(':') {
            let parts: Vec<&str> = line.split([':', ';']).collect();
            if parts.len() == 4
                && let (Ok(h), Ok(m), Ok(s), Ok(f)) = (
                    parts[0].parse::<u64>(),
                    parts[1].parse::<u64>(),
                    parts[2].parse::<u64>(),
                    parts[3].parse::<u64>(),
                )
                && let Some(secs) = h
                    .checked_mul(3600)
                    .and_then(|v| m.checked_mul(60).and_then(|mv| v.checked_add(mv)))
                    .and_then(|v| v.checked_add(s))
                && let Some(total) = secs.checked_mul(fps).and_then(|v| v.checked_add(f))
            {
                requested_frames.push(total);
            }
        } else if let Ok(frame_nr) = line.parse::<u64>() {
            requested_frames.push(frame_nr);
        }
    }
    if requested_frames.is_empty() {
        requested_frames.push(0);
    }

    let mut gop_start_frames = Vec::with_capacity(info.gops.len());
    let mut acc = 0u64;
    for g in &info.gops {
        gop_start_frames.push((acc, g.closed_gop));
        acc += g.pictures.len() as u64;
    }

    let fmt_tc = |frame: u64| -> String {
        let total_s = frame / fps;
        let ff = frame % fps;
        let hh = total_s / 3600;
        let mm = (total_s % 3600) / 60;
        let ss = total_s % 60;
        format!("{hh:02}:{mm:02}:{ss:02}:{ff:02}")
    };

    let std_s = format!("{:?}", info.standard);
    let mut w = JsonWriter::new();
    w.object(|o| {
        o.field("standard", std_s.as_str());
        o.field("totalGops", info.gops.len());
        o.field("totalFrames", info.total_frames);
        o.field_array("chapters", |a| {
            for (idx, &req) in requested_frames.iter().enumerate() {
                let mut best_gop = 0usize;
                let mut best_dist = u64::MAX;
                for (gi, &(g_frame, _)) in gop_start_frames.iter().enumerate() {
                    let dist = g_frame.abs_diff(req);
                    if dist < best_dist {
                        best_dist = dist;
                        best_gop = gi;
                    }
                }
                let (snapped_frame, closed_gop) =
                    gop_start_frames.get(best_gop).copied().unwrap_or((0, true));
                let delta = snapped_frame.cast_signed() - req.cast_signed();
                let req_tc = fmt_tc(req);
                let snap_tc = fmt_tc(snapped_frame);
                a.elem_object(|co| {
                    co.field("index", idx + 1);
                    co.field("requestedFrame", req);
                    co.field("requestedTc", req_tc.as_str());
                    co.field("gopIndex", best_gop);
                    co.field("iframeNumber", snapped_frame);
                    co.field("snappedTc", snap_tc.as_str());
                    co.field("deltaFrames", delta);
                    co.field("closedGop", closed_gop);
                });
            }
        });
    });
    Ok(w.finish())
}
