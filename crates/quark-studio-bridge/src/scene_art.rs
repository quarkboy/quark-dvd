//! Encode still menu artwork drawn by Studio into reusable DVD video assets.
use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use quark_json::{JsonValue, JsonWriter};
use quark_mpeg2::Yuv420Frame;
use quark_mpeg2::encoder::{AspectRatio, EncodeConfig, Mpeg2Encoder, VideoStandard};

pub(crate) fn write_pages(req: &JsonValue) -> Result<String, String> {
    let (height, standard) = match req.get_str("standard") {
        Some("NTSC") => (480, VideoStandard::Ntsc2997),
        Some("PAL") => (576, VideoStandard::Pal25),
        _ => return Err("Unknown menu video standard".into()),
    };
    let aspect = match req.get_str("aspect") {
        Some("16:9") => AspectRatio::Dar16x9,
        Some("4:3") => AspectRatio::Dar4x3,
        _ => return Err("Unknown menu aspect ratio".into()),
    };
    let pages = req.get_array("pages").ok_or("Missing scene artwork")?;
    if pages.is_empty() {
        return Err("No scene pages to render".into());
    }
    let folder = Path::new(
        req.get_str("folder")
            .filter(|p| !p.trim().is_empty())
            .ok_or("Choose an artwork folder")?,
    );
    fs::create_dir_all(folder)
        .map_err(|e| format!("Create artwork folder {}: {e}", folder.display()))?;
    let folder = folder
        .canonicalize()
        .map_err(|e| format!("Open artwork folder {}: {e}", folder.display()))?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let dest = folder.join(format!("scene-menus-{stamp}"));
    // Exclusive creation makes a failed or concurrent generation safe to clean up.
    fs::create_dir(&dest).map_err(|e| format!("Create artwork folder: {e}"))?;
    let encoder = Mpeg2Encoder::new(EncodeConfig {
        standard,
        aspect,
        b_frames: 0,
        ..Default::default()
    });
    let result: Result<Vec<_>, String> = pages
        .iter()
        .enumerate()
        .map(|(index, page)| {
            let hex = page.as_str().ok_or("Invalid page pixels")?;
            if hex.len() != 720 * height * 6 {
                return Err("Incorrect page dimensions".into());
            }
            let rgb = hex
                .as_bytes()
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| {
                    let hi = char::from(pair[0])
                        .to_digit(16)
                        .ok_or("Invalid RGB pixels")?;
                    let lo = char::from(pair[1])
                        .to_digit(16)
                        .ok_or("Invalid RGB pixels")?;
                    Ok((hi * 16 + lo) as u8)
                })
                .collect::<Result<Vec<_>, String>>()?;
            let frame =
                Yuv420Frame::from_rgb24(720, height as u32, &rgb).map_err(|e| e.to_string())?;
            let output = encoder.encode_frames(&[frame]).map_err(|e| e.to_string())?;
            let path = dest.join(format!("page-{}.m2v", index + 1));
            let size = output.m2v.len();
            fs::write(&path, output.m2v).map_err(|e| e.to_string())?;
            Ok((path, size))
        })
        .collect();
    let paths = result.inspect_err(|_| {
        let _ = fs::remove_dir_all(&dest);
    })?;
    let mut w = JsonWriter::new();
    w.object(|o| {
        o.field_array("sizes", |a| {
            for (_, size) in &paths {
                a.elem(*size);
            }
        });
        o.field_array("paths", |a| {
            for (p, _) in &paths {
                a.elem(p.to_string_lossy().as_ref());
            }
        });
    });
    Ok(w.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incomplete_generation_removes_only_its_own_artwork() {
        let folder = std::env::temp_dir().join(format!("quark-scene-art-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let marker = folder.join("existing.m2v");
        fs::write(&marker, b"original media").unwrap();
        let mut request = JsonWriter::new();
        request.object(|o| {
            o.field("standard", "NTSC");
            o.field("aspect", "16:9");
            o.field("folder", folder.to_str().unwrap());
            o.field_array("pages", |a| {
                a.elem("00".repeat(720 * 480 * 3).as_str());
                a.elem("bad second frame");
            });
        });
        let value = quark_json::parse_json(&request.finish()).unwrap();
        assert_eq!(
            write_pages(&value).unwrap_err(),
            "Incorrect page dimensions"
        );
        assert_eq!(fs::read(&marker).unwrap(), b"original media");
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        fs::remove_file(marker).unwrap();
        fs::remove_dir(folder).unwrap();
    }
}
