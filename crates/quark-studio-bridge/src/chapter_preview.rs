//! Incremental GOP indexer, chapter-still decoder, and GOP-cached frame-accurate MPEG-2
//! playback engine (full I/P/B display-order decoding with open-GOP anchor handling).
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::util::encode_base64;

#[derive(Debug, Clone)]
struct CachedFrame {
    width: u32,
    height: u32,
    data_url: String,
}

#[derive(Debug, Default)]
pub(crate) struct ChapterIndex {
    source: Option<(PathBuf, u64, Option<SystemTime>)>,
    scanned: u64,
    sequence: Option<Range<u64>>,
    in_gop: bool,
    frames: u64,
    rate_code: Option<u8>,
    repeat_fields: u64,
    starts: Vec<(u64, bool)>,
    gops: Vec<(Range<u64>, Range<u64>)>,
    /// Small LRU cache of recently decoded GOPs (display-order frames) for smooth playback
    /// and instant frame-by-frame stepping.
    decoded_gops: Vec<(usize, Vec<CachedFrame>)>,
}

impl ChapterIndex {
    fn start_code(&mut self, code: u8, payload: &[u8], pos: u64, end: u64) {
        if matches!(code, 0xb3 | 0xb8) {
            if self.in_gop
                && let Some((_, gop)) = self.gops.last_mut()
            {
                gop.end = pos;
            }
            self.in_gop = false;
        }
        if code == 0xb3 {
            if let Some(rate) = payload.get(3) {
                self.rate_code.get_or_insert(rate & 15);
            }
            self.sequence = Some(pos..pos);
        } else if !self.in_gop
            && matches!(code, 0xb8 | 0x00)
            && let Some(header) = &mut self.sequence
        {
            if header.is_empty() {
                header.end = pos;
            }
            self.gops.push((header.clone(), pos..end));
            self.starts.push((
                self.frames,
                code == 0 || payload.get(3).is_some_and(|b| b & 0x40 != 0),
            ));
            self.in_gop = true;
        }
        if code == 0xb5
            && self.in_gop
            && payload.first().is_some_and(|p| p >> 4 == 8)
            && payload.get(3).is_some_and(|p| p & 2 != 0)
        {
            self.repeat_fields += 1;
        }
        if code == 0 && self.in_gop && payload.len() >= 2 {
            self.frames += 1;
        }
    }

    fn scan(&mut self, file: &mut File, len: u64, idx: usize) -> Result<(), String> {
        let mut buf = vec![0; 256 * 1024];
        while self.scanned < len && self.gops.len().saturating_sub(1) <= idx {
            file.seek(SeekFrom::Start(self.scanned))
                .map_err(|e| e.to_string())?;
            let n = (len - self.scanned).min(buf.len() as u64) as usize;
            file.read_exact(&mut buf[..n]).map_err(|e| e.to_string())?;
            let last = self.scanned + n as u64 == len;
            // Carry enough bytes for both a start code and the four header bytes we inspect.
            let advance = if last { n } else { n - 7 };
            let mut i = 2;
            while i + 1 < n && i - 2 < advance {
                // Skip three bytes whenever this byte cannot belong to the 00 00 01 prefix.
                match buf[i] {
                    1 if buf[i - 2] == 0 && buf[i - 1] == 0 => {
                        self.start_code(
                            buf[i + 1],
                            &buf[i + 2..n],
                            self.scanned + (i - 2) as u64,
                            len,
                        );
                        i += 3;
                    }
                    0 => i += 1,
                    _ => i += 3,
                }
            }
            self.scanned += advance as u64;
        }
        Ok(())
    }

    fn open(&mut self, path: &Path) -> Result<(File, u64), String> {
        let file = File::open(path).map_err(|e| format!("Open {}: {e}", path.display()))?;
        let meta = file.metadata().map_err(|e| e.to_string())?;
        let source = (path.to_owned(), meta.len(), meta.modified().ok());
        if self.source.as_ref() != Some(&source) {
            *self = Self {
                source: Some(source),
                ..Self::default()
            };
        }
        Ok((file, meta.len()))
    }

    pub(crate) fn duration(&mut self, path: &Path) -> Result<u64, String> {
        let (mut file, len) = self.open(path)?;
        self.scan(&mut file, len, usize::MAX)?;
        let field = quark_es::mpeg2::field_duration_eighths(self.rate_code.unwrap_or(0))
            .ok_or("Unknown picture cadence")?;
        Ok((self.frames * 2 + self.repeat_fields) * u64::from(field) / 8)
    }

    pub(crate) fn timeline(&mut self, path: &Path) -> Result<String, String> {
        let (mut file, len) = self.open(path)?;
        self.scan(&mut file, len, usize::MAX)?;
        let fps = match self.rate_code {
            Some(1) => 24,
            Some(3) => 25,
            Some(4) => 30,
            _ => return Err("No supported DVD MPEG-2 frame rate found.".into()),
        };
        if self.frames == 0 {
            return Err("The video contains no pictures.".into());
        }
        let mut writer = quark_json::JsonWriter::new();
        writer.object(|o| {
            o.field("fps", fps);
            o.field("totalFrames", self.frames);
            o.field_array("starts", |a| {
                for (frame, _) in &self.starts {
                    a.elem(*frame);
                }
            });
        });
        Ok(writer.finish())
    }

    pub(crate) fn snap(&mut self, path: &Path, text: &str) -> Result<String, String> {
        let (mut file, len) = self.open(path)?;
        self.scan(&mut file, len, usize::MAX)?;
        crate::chapter_times::report(&self.starts, self.frames, self.rate_code.unwrap_or(0), text)
    }

    pub(crate) fn preview(&mut self, path: &Path, idx: usize) -> Result<String, String> {
        let (mut file, len) = self.open(path)?;
        self.scan(&mut file, len, idx)?;
        let (header, gop) = self
            .gops
            .get(idx)
            .cloned()
            .ok_or_else(|| format!("No GOP {idx} in title video"))?;
        let mut bytes = Vec::new();
        for span in [header, gop] {
            let count = span.end - span.start;
            if count > 8 * 1024 * 1024 {
                return Err(format!("GOP {idx} exceeds the DVD preview size limit"));
            }
            file.seek(SeekFrom::Start(span.start))
                .map_err(|e| e.to_string())?;
            (&mut file)
                .take(count)
                .read_to_end(&mut bytes)
                .map_err(|e| e.to_string())?;
        }
        let frame =
            quark_es::mpeg2_decode::decode_mpeg2_iframe(&bytes, 0).map_err(|e| e.to_string())?;
        Ok(format!(
            "data:image/bmp;base64,{}",
            encode_base64(&frame.to_bmp_bytes())
        ))
    }

    fn read_span(file: &mut File, span: Range<u64>, out: &mut Vec<u8>) -> Result<(), String> {
        let count = span.end.saturating_sub(span.start);
        if count > 8 * 1024 * 1024 {
            return Err("GOP exceeds the DVD preview size limit".into());
        }
        file.seek(SeekFrom::Start(span.start))
            .map_err(|e| e.to_string())?;
        file.take(count)
            .read_to_end(out)
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    fn decode_gop_cached(
        &mut self,
        file: &mut File,
        gop_idx: usize,
    ) -> Result<Vec<CachedFrame>, String> {
        if let Some(pos) = self.decoded_gops.iter().position(|(g, _)| *g == gop_idx) {
            let entry = self.decoded_gops.remove(pos);
            let frames = entry.1.clone();
            self.decoded_gops.push(entry);
            return Ok(frames);
        }

        let (header, gop) = self
            .gops
            .get(gop_idx)
            .cloned()
            .ok_or_else(|| format!("No GOP {gop_idx} in video"))?;
        let is_closed = self.starts.get(gop_idx).is_none_or(|(_, closed)| *closed);
        let mut bytes = Vec::new();
        let mut drop_prefix = 0usize;

        if !is_closed && gop_idx > 0 {
            // Open GOP: prepend the previous GOP so leading B-frames have valid forward anchors.
            let (prev_hdr, prev_gop) = self.gops[gop_idx - 1].clone();
            Self::read_span(file, prev_hdr, &mut bytes)?;
            Self::read_span(file, prev_gop, &mut bytes)?;
            if header != self.gops[gop_idx - 1].0 {
                Self::read_span(file, header, &mut bytes)?;
            }
            Self::read_span(file, gop, &mut bytes)?;
            drop_prefix = (self.starts[gop_idx]
                .0
                .saturating_sub(self.starts[gop_idx - 1].0)) as usize;
        } else {
            Self::read_span(file, header, &mut bytes)?;
            Self::read_span(file, gop, &mut bytes)?;
        }

        let decoded =
            quark_es::mpeg2_decode::decode_mpeg2_frames(&bytes).map_err(|e| e.to_string())?;
        let slice = if drop_prefix < decoded.len() {
            &decoded[drop_prefix..]
        } else {
            &decoded[..]
        };
        let cached: Vec<CachedFrame> = slice
            .iter()
            .map(|f| CachedFrame {
                width: f.width,
                height: f.height,
                data_url: format!("data:image/bmp;base64,{}", encode_base64(&f.to_bmp_bytes())),
            })
            .collect();
        if cached.is_empty() {
            return Err(format!("GOP {gop_idx} decoded to 0 frames"));
        }

        if self.decoded_gops.len() >= 3 {
            self.decoded_gops.remove(0);
        }
        self.decoded_gops.push((gop_idx, cached.clone()));
        Ok(cached)
    }

    /// Decodes an exact display-order frame (`frame_index`) from an MPEG-1/2 elementary stream,
    /// using an in-memory 3-GOP cache for smooth playback and instant frame-by-frame advance.
    pub(crate) fn decode_frame(
        &mut self,
        path: &Path,
        frame_index: usize,
    ) -> Result<String, String> {
        let (mut file, len) = self.open(path)?;
        self.scan(&mut file, len, usize::MAX)?;
        if self.frames == 0 || self.starts.is_empty() {
            return Err("The video contains no pictures.".into());
        }
        let clamped = (frame_index as u64).min(self.frames - 1);
        let gop_idx = self
            .starts
            .partition_point(|(start, _)| *start <= clamped)
            .saturating_sub(1);
        let gop_start = self.starts[gop_idx].0;
        let offset = (clamped - gop_start) as usize;
        let frames = self.decode_gop_cached(&mut file, gop_idx)?;
        let frame = &frames[offset.min(frames.len() - 1)];
        let fps = match self.rate_code {
            Some(1) => 24000.0 / 1001.0,
            Some(2) => 24.0,
            Some(3) => 25.0,
            Some(5) => 30.0,
            _ => 30000.0 / 1001.0,
        };
        let mut w = quark_json::JsonWriter::new();
        w.object(|o| {
            o.field("frameIndex", clamped);
            o.field("gopIndex", gop_idx);
            o.field("totalFrames", self.frames);
            o.field("fps", fps);
            o.field("width", frame.width);
            o.field("height", frame.height);
            o.field("dataUrl", frame.data_url.as_str());
        });
        Ok(w.finish())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn late_chapter_across_chunk_boundary_uses_its_own_sequence_header() {
        let source =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/01_feature_film_ntsc");
        let mut project =
            quark_project::QuarkProject::load(&source.join("project.quark.json")).unwrap();
        project.resolve_paths(&source);
        let es = std::fs::read(&project.titles[0].video_path).unwrap();
        let path =
            std::env::temp_dir().join(format!("quark-scene-seek-{}.m2v", std::process::id()));
        let mut file = File::create(&path).unwrap();
        file.write_all(&es).unwrap();
        let n = quark_es::mpeg2::analyze_mpeg2_video(&es)
            .unwrap()
            .gops
            .len();
        file.seek(SeekFrom::Start(65 * 1024 * 1024 - 2)).unwrap();
        file.write_all(&es).unwrap();
        drop(file);
        let mut index = ChapterIndex::default();
        let actual = index.preview(&path, n + 2).unwrap();
        let frame = quark_es::mpeg2_decode::decode_mpeg2_iframe(&es, 2).unwrap();
        assert_eq!(
            actual,
            format!(
                "data:image/bmp;base64,{}",
                encode_base64(&frame.to_bmp_bytes())
            )
        );
        assert!(index.preview(&path, n * 2).is_err());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn decode_frame_seeks_and_advances_across_gops() {
        let source =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/01_feature_film_ntsc");
        let mut project =
            quark_project::QuarkProject::load(&source.join("project.quark.json")).unwrap();
        project.resolve_paths(&source);
        let path = Path::new(&project.titles[0].video_path);

        let mut index = ChapterIndex::default();
        let f0 = quark_json::parse_json(&index.decode_frame(path, 0).unwrap()).unwrap();
        let total = f0.get_u64("totalFrames").unwrap() as usize;
        assert!(total > 2, "template video should have multiple frames");
        assert_eq!(f0.get_u64("frameIndex"), Some(0));
        assert!(
            f0.get_str("dataUrl")
                .unwrap()
                .starts_with("data:image/bmp;base64,")
        );

        // Advance to frame 1 (cached GOP hit) and seek to last frame (clamped)
        let f1 = quark_json::parse_json(&index.decode_frame(path, 1).unwrap()).unwrap();
        assert_eq!(f1.get_u64("frameIndex"), Some(1));

        let flast = quark_json::parse_json(&index.decode_frame(path, total + 50).unwrap()).unwrap();
        assert_eq!(flast.get_u64("frameIndex"), Some((total - 1) as u64));
    }
}
