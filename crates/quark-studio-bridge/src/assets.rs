//! Asset probing, folder scanning, image/MPEG-2/subtitle preview decoding, and chapter GOP snapping.

use std::fs::{self, File};
use std::io::Read as _;
use std::path::Path;

use quark_es::audio::analyze_audio_auto;
use quark_es::mpeg2::{analyze_mpeg2_video, build_synthetic_mpeg2_stream};
use quark_es::spu::parse_sup_stream;
use quark_json::JsonWriter;
use quark_spec::types::AudioCodingMode;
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

/// Checks title inputs using the same elementary-stream readers as the disc builder.
/// Picker scans sample video and framed audio. Creation checks the complete selection.
pub(crate) fn check_title_asset(
    path: &Path,
    standard: &str,
    complete: bool,
) -> Result<String, String> {
    let standard = match standard {
        "NTSC" => VideoStandard::Ntsc,
        "PAL" => VideoStandard::Pal,
        _ => return Err("Unknown project video standard".into()),
    };
    let ext = ext_lower(path);
    if !matches!(
        ext.as_str(),
        "m2v" | "mpv" | "ac3" | "mp2" | "mpa" | "dts" | "wav" | "lpcm" | "sup"
    ) {
        return Err("Unsupported title stream extension".into());
    }
    if !path.is_file() {
        return Err("Stream file is missing or is not a regular file".into());
    }
    if matches!(ext.as_str(), "m2v" | "mpv") {
        let mut file = File::open(path).map_err(|e| e.to_string())?;
        if complete {
            check_video_sequences(file, standard, true)?;
        } else {
            check_video_sequences((&mut file).take(ASSET_PROBE_MAX_BYTES), standard, false)?;
        }
        return Ok("true".into());
    }
    let limit = if complete || matches!(ext.as_str(), "wav" | "lpcm" | "sup") {
        u64::MAX
    } else {
        ASSET_PROBE_MAX_BYTES
    };
    let (bytes, total) = read_prefix(path, limit)?;
    check_title_bytes(&ext, &bytes, standard, bytes.len() as u64 == total)?;
    Ok("true".into())
}

// Validate each sequence separately. Feature-length files commonly repeat the
// sequence header at each GOP, and a later sequence can change video standard.
fn check_video_sequences(
    mut reader: impl std::io::Read,
    standard: VideoStandard,
    complete: bool,
) -> Result<(), String> {
    const HEADER: [u8; 4] = [0, 0, 1, 0xb3];
    let mut chunk = vec![0; 256 * 1024];
    let mut pending = Vec::new();
    let mut scanned: usize = 0;
    loop {
        let n = reader.read(&mut chunk).map_err(|e| e.to_string())?;
        if n == 0 {
            return check_title_bytes("m2v", &pending, standard, true);
        }
        pending.extend_from_slice(&chunk[..n]);
        let mut start = 0;
        for (i, code) in pending[scanned..].windows(4).enumerate() {
            let offset = scanned + i;
            if code == HEADER && offset > start && pending[start..offset].iter().any(|&b| b != 0) {
                check_title_bytes("m2v", &pending[start..offset], standard, true)?;
                if !complete {
                    return Ok(());
                }
                start = offset;
            }
        }
        pending.drain(..start);
        scanned = pending.len().saturating_sub(3);
    }
}

fn check_title_bytes(
    ext: &str,
    bytes: &[u8],
    standard: VideoStandard,
    complete: bool,
) -> Result<(), String> {
    match ext {
        "m2v" | "mpv" => {
            let first = bytes.iter().position(|&b| b != 0).unwrap_or(bytes.len());
            if first < 2
                || !bytes[first..].starts_with(&[1, 0xb3])
                || bytes
                    .windows(4)
                    .any(|w| w[..3] == [0, 0, 1] && w[3] >= 0xb9)
            {
                return Err(
                    "Expected an elementary video stream beginning with an MPEG sequence header"
                        .into(),
                );
            }
            let video = analyze_mpeg2_video(bytes).map_err(|e| e.to_string())?;
            if !video.is_dvd_compliant() || video.total_frames == 0 {
                return Err(video
                    .issues
                    .iter()
                    .find(|i| i.severity == quark_es::IssueSeverity::Error)
                    .map_or_else(|| "No video pictures found".into(), |i| i.message.clone()));
            }
            if video.standard != standard {
                return Err(format!(
                    "Video is {:?}, project is {standard:?}",
                    video.standard
                ));
            }
            if !video.is_mpeg2 {
                return Err("Choose a prepared MPEG-2 video stream".into());
            }
        }
        "ac3" | "mp2" | "mpa" | "dts" | "wav" | "lpcm" => {
            let audio = analyze_audio_auto(bytes).map_err(|e| e.to_string())?;
            let expected = match ext {
                "ac3" => AudioCodingMode::Ac3,
                "mp2" | "mpa" => AudioCodingMode::Mpeg1,
                "dts" => AudioCodingMode::Dts,
                _ => AudioCodingMode::Lpcm,
            };
            if audio.coding_mode != expected {
                return Err("Audio format does not match its file extension".into());
            }
            if let Some(issue) = audio
                .issues
                .iter()
                .find(|i| i.severity == quark_es::IssueSeverity::Error)
            {
                return Err(issue.message.clone());
            }
            let last = audio
                .frames
                .last()
                .ok_or("No complete audio frames found")?;
            if complete
                && expected != AudioCodingMode::Lpcm
                && last.offset + last.len != bytes.len()
            {
                return Err("Incomplete audio frame or trailing data".into());
            }
        }
        "sup" => {
            let events = parse_sup_stream(bytes).map_err(|e| e.to_string())?;
            if events.is_empty() {
                return Err("No DVD subtitle events found".into());
            }
            let height = if standard == VideoStandard::Pal {
                576
            } else {
                480
            };
            for event in events {
                let spu =
                    quark_es::spu::decode_spu_packet(&event.packet).map_err(|e| e.to_string())?;
                if spu.x_start + spu.width > 720 || spu.y_start + spu.height > height {
                    return Err("Subtitle extends outside the project video frame".into());
                }
            }
        }
        _ => return Err("Unsupported title stream extension".into()),
    }
    Ok(())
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

/// Reads a WAV audio file (up to 64 MiB) as a `data:audio/wav;base64,...` URI for browser playback.
pub fn read_audio_data_url(path: &Path) -> Result<String, String> {
    let ext = ext_lower(path);
    if ext != "wav" {
        return Err(format!(
            "Direct browser audio playback is supported for .wav masters (got .{ext})"
        ));
    }
    let meta = fs::metadata(path).map_err(|e| format!("stat {}: {e}", path.display()))?;
    if meta.len() > 64 * 1024 * 1024 {
        return Err("Audio preview is limited to WAV files up to 64 MiB".to_string());
    }
    let bytes = fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    Ok(format!("data:audio/wav;base64,{}", encode_base64(&bytes)))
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
        (events.len(), ev.pts_90khz.div_ceil(90), spu)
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
        (
            script.entries.len(),
            entry.start_pts_90khz.div_ceil(90),
            spu,
        )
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

    let has_visible_pixel = decoded.mapped_pixels(None).iter().any(|&v| (v & 15) != 0);
    let has_mask_pixel = decoded.pixels.iter().any(|&p| p != 0);
    let mask_preview = !has_visible_pixel && has_mask_pixel;
    let png_bytes = if mask_preview {
        let mut preview = decoded.clone();
        preview.contrast = [15, 15, 15, 0];
        if preview.colors[0] == preview.colors[1]
            || preview.colors[1] == preview.colors[2]
            || preview.colors[0] == preview.colors[2]
        {
            preview.colors = [3, 2, 1, 0];
        }
        preview.to_rgba_png_bytes(clut)
    } else {
        decoded.to_rgba_png_bytes(clut)
    };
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
        o.field("maskPreview", mask_preview);
        o.field("pngDataUrl", data_url.as_str());
    });
    Ok(w.finish())
}

/// Returns the display timing list (`startMs`, `endMs`) for every cue in a `.sup`, `.sst`, or `.son` track
/// so the video player can dynamically show, switch, and hide subtitles during playback.
pub fn subtitle_timeline_json(sub_path: &Path) -> Result<String, String> {
    let ext = ext_lower(sub_path);
    let mut intervals: Vec<(usize, u64, u64)> = Vec::new();

    if ext == "sup" {
        let bytes = fs::read(sub_path).map_err(|e| format!("read {}: {e}", sub_path.display()))?;
        let events =
            quark_es::spu::parse_sup_stream(&bytes).map_err(|e| format!("parse .sup: {e}"))?;
        for (i, ev) in events.iter().enumerate() {
            let (start_delay, stop_delay) = quark_es::spu::spu_display_window_ticks(&ev.packet);
            let start_ticks = ev.pts_90khz.saturating_add(start_delay);
            let end_ticks = if let Some(stop) = stop_delay {
                ev.pts_90khz.saturating_add(stop)
            } else if let Some(next_ev) = events.get(i + 1) {
                next_ev.pts_90khz
            } else {
                start_ticks.saturating_add(450_000)
            };
            let start_ms = start_ticks.div_ceil(90);
            let end_ms = end_ticks.max(start_ticks.saturating_add(90)).div_ceil(90);
            intervals.push((i, start_ms, end_ms));
        }
    } else if ext == "sst" || ext == "son" {
        let text = fs::read_to_string(sub_path)
            .map_err(|e| format!("read {}: {e}", sub_path.display()))?;
        let script = quark_es::sub_scripts::parse_subtitle_script(&text, VideoStandard::Ntsc)
            .map_err(|e| format!("parse subtitle script: {e}"))?;
        for (i, entry) in script.entries.iter().enumerate() {
            let start_ms = entry.start_pts_90khz.div_ceil(90);
            let end_ms = entry
                .start_pts_90khz
                .saturating_add(u64::from(entry.duration_ticks.max(90)))
                .div_ceil(90);
            intervals.push((i, start_ms, end_ms));
        }
    } else {
        intervals.push((0, 0, u64::from(u32::MAX)));
    }

    let mut w = JsonWriter::new();
    w.object(|o| {
        o.field_array("events", |a| {
            for (idx, start_ms, end_ms) in intervals {
                a.elem_object(|e| {
                    e.field("index", idx);
                    e.field("startMs", start_ms);
                    e.field("endMs", end_ms);
                });
            }
        });
    });
    Ok(w.finish())
}

/// Snaps `CellTimes.txt` frame numbers (or `HH:MM:SS:FF` timecodes) to exact MPEG-2 GOP I-frames.
pub fn snap_chapters_json(
    video_path: &Path,
    celltimes_text: &str,
    standard: &str,
) -> Result<String, String> {
    if !video_path.as_os_str().is_empty() {
        return crate::chapter_preview::ChapterIndex::default().snap(video_path, celltimes_text);
    }
    let standard = if standard.eq_ignore_ascii_case("pal") {
        VideoStandard::Pal
    } else {
        VideoStandard::Ntsc
    };
    let bytes = build_synthetic_mpeg2_stream(standard, 10, 12);
    let info = analyze_mpeg2_video(&bytes).map_err(|e| e.to_string())?;
    let mut frames = 0_u64;
    let starts: Vec<_> = info
        .gops
        .iter()
        .map(|gop| {
            let start = frames;
            frames += gop.pictures.len() as u64;
            (start, gop.closed_gop)
        })
        .collect();
    crate::chapter_times::report(&starts, frames, info.frame_rate_code, celltimes_text)
}

#[cfg(test)]
mod prepared_tests {
    use super::*;
    use VideoStandard::{Ntsc, Pal};
    use quark_es::audio::build_synthetic_ac3_stream;

    #[test]
    fn prepared_video_requires_an_elementary_stream_in_the_project_standard() {
        let mut video = build_synthetic_mpeg2_stream(Ntsc, 2, 12);
        assert!(check_title_bytes("m2v", &video, Ntsc, true).is_ok());
        assert!(check_title_bytes("m2v", &video, Pal, true).is_err());
        let mixed = [video.clone(), build_synthetic_mpeg2_stream(Pal, 1, 12)].concat();
        assert!(check_video_sequences(&mixed[..], Ntsc, true).is_err());
        assert!(check_title_bytes("mp4", &video, Ntsc, true).is_err());
        video.extend_from_slice(&[0, 0, 1, 0xe0]);
        assert!(check_title_bytes("m2v", &video, Ntsc, true).is_err());
        let mut renamed_vob = vec![0, 0, 1, 0xba];
        renamed_vob.extend_from_slice(&video);
        assert!(check_title_bytes("m2v", &renamed_vob, Ntsc, true).is_err());
        assert!(
            check_title_bytes(
                "m2v",
                &build_synthetic_mpeg2_stream(Ntsc, 1, 30),
                Ntsc,
                true
            )
            .is_err()
        );
    }

    #[test]
    fn complete_selection_rejects_truncated_or_mislabeled_audio_and_invalid_subtitles() {
        let mut audio = build_synthetic_ac3_stream(3);
        assert!(check_title_bytes("ac3", &audio, Ntsc, true).is_ok());
        assert!(check_title_bytes("mp2", &audio, Ntsc, true).is_err());
        audio.pop();
        assert!(check_title_bytes("ac3", &audio, Ntsc, false).is_ok());
        assert!(check_title_bytes("ac3", &audio, Ntsc, true).is_err());
        assert!(check_title_bytes("sup", &[], Ntsc, true).is_err());
        assert!(check_title_bytes("sup", b"SP\0\0\0\0\0\0\0\0\0\x04\0\0", Ntsc, true).is_err());
    }
}
