//! Minimal YUV4MPEG2 (`.y4m`) 4:2:0 reader and writer for lossless, zero-dependency
//! video ingest and decoder verification.

use std::collections::VecDeque;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use crate::{Mpeg2Error, Mpeg2Result, Yuv420Frame};

/// Scaling mode when transcoding non-DVD resolution inputs via `ffmpeg`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum ScaleMode {
    /// Stretch directly to target DVD dimensions (standard for anamorphic 16:9 / 4:3).
    #[default]
    Stretch,
    /// Preserve source aspect ratio and pad with black bars (letterbox / pillarbox).
    Letterbox,
    /// Preserve source aspect ratio, fill frame, and center-crop overflow.
    Crop,
}

/// Detection status for an external helper tool (`ffmpeg` or `vspipe`).
#[derive(Debug, Clone)]
pub struct ToolStatus {
    pub available: bool,
    pub path: String,
    pub version: String,
}

fn probe_tool(
    binary_name: &str,
    version_flag: &str,
    custom_path: Option<&str>,
    fallbacks: &[&str],
) -> ToolStatus {
    let mut candidates: Vec<String> = Vec::new();
    if let Some(p) = custom_path
        && !p.trim().is_empty()
    {
        candidates.push(p.trim().to_string());
    }
    candidates.push(binary_name.to_string());
    for &fb in fallbacks {
        candidates.push(fb.to_string());
    }
    for cand in candidates {
        if let Ok(out) = Command::new(&cand)
            .arg(version_flag)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            && out.status.success()
        {
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            let first = stdout
                .lines()
                .chain(stderr.lines())
                .find(|l| !l.trim().is_empty())
                .unwrap_or("available")
                .trim()
                .to_string();
            return ToolStatus {
                available: true,
                path: cand,
                version: first,
            };
        }
    }
    ToolStatus {
        available: false,
        path: String::new(),
        version: String::new(),
    }
}

/// Probes for `ffmpeg` (optional custom path override, then `PATH`, then common OS locations).
pub fn probe_ffmpeg(custom_path: Option<&str>) -> ToolStatus {
    let fallbacks: &[&str] = if cfg!(target_os = "windows") {
        &[
            r"C:\ffmpeg\bin\ffmpeg.exe",
            r"C:\Program Files\ffmpeg\bin\ffmpeg.exe",
        ]
    } else {
        &[
            "/usr/bin/ffmpeg",
            "/usr/local/bin/ffmpeg",
            "/opt/homebrew/bin/ffmpeg",
        ]
    };
    probe_tool("ffmpeg", "-version", custom_path, fallbacks)
}

/// Probes for VapourSynth's `vspipe` (optional custom path override, then `PATH`, then common OS locations).
pub fn probe_vspipe(custom_path: Option<&str>) -> ToolStatus {
    let fallbacks: &[&str] = if cfg!(target_os = "windows") {
        &[r"C:\Program Files\VapourSynth\core\vspipe.exe"]
    } else {
        &[
            "/usr/bin/vspipe",
            "/usr/local/bin/vspipe",
            "/opt/homebrew/bin/vspipe",
        ]
    };
    probe_tool("vspipe", "--version", custom_path, fallbacks)
}

fn parse_y4m_header_line(hdr_line: &str) -> Mpeg2Result<(u32, u32, u32, u32)> {
    if !hdr_line.starts_with("YUV4MPEG2") {
        return Err(Mpeg2Error::InvalidInput(
            "missing YUV4MPEG2 magic".to_string(),
        ));
    }
    let mut width = 0u32;
    let mut height = 0u32;
    let mut fps_num = 30_000u32;
    let mut fps_den = 1001u32;
    for tok in hdr_line.split_whitespace().skip(1) {
        if let Some(v) = tok.strip_prefix('W') {
            width = v.parse().unwrap_or(0);
        } else if let Some(v) = tok.strip_prefix('H') {
            height = v.parse().unwrap_or(0);
        } else if let Some(v) = tok.strip_prefix('F')
            && let Some((num, den)) = v.split_once(':')
        {
            fps_num = num.parse().unwrap_or(fps_num);
            fps_den = den.parse().unwrap_or(fps_den).max(1);
        } else if let Some(cs) = tok.strip_prefix('C')
            && !cs.starts_with("420")
        {
            return Err(Mpeg2Error::Unsupported(format!(
                "unsupported Y4M colorspace `C{cs}` (only 4:2:0 `C420*` is supported)"
            )));
        }
    }
    if width == 0 || height == 0 || width > 4096 || height > 4096 {
        return Err(Mpeg2Error::InvalidInput(format!(
            "invalid Y4M dimensions {width}x{height} (must be 1..=4096)"
        )));
    }
    Ok((width, height, fps_num, fps_den))
}

fn read_y4m_frame_from_buf<R: BufRead>(
    reader: &mut R,
    width: u32,
    height: u32,
) -> Mpeg2Result<Option<Yuv420Frame>> {
    let mut fhdr = Vec::with_capacity(16);
    let n = reader
        .read_until(b'\n', &mut fhdr)
        .map_err(|e| Mpeg2Error::InvalidInput(format!("read Y4M frame header: {e}")))?;
    if n == 0 {
        return Ok(None);
    }
    if !fhdr.starts_with(b"FRAME") {
        return Err(Mpeg2Error::InvalidInput(
            "expected Y4M FRAME header".to_string(),
        ));
    }
    let w = width as usize;
    let h = height as usize;
    let y_len = w * h;
    let c_len = (w / 2) * (h / 2);
    let mut y = vec![0u8; y_len];
    let mut cb = vec![0u8; c_len];
    let mut cr = vec![0u8; c_len];
    reader
        .read_exact(&mut y)
        .and_then(|()| reader.read_exact(&mut cb))
        .and_then(|()| reader.read_exact(&mut cr))
        .map_err(|e| Mpeg2Error::InvalidInput(format!("truncated Y4M frame payload: {e}")))?;
    Ok(Some(Yuv420Frame {
        width,
        height,
        y,
        cb,
        cr,
        temporal_ref: 0,
        picture_type: 1,
        top_field_first: true,
        repeat_first_field: false,
    }))
}

/// Streaming, zero-temp-file Y4M subprocess pipe (e.g. `ffmpeg` or `vspipe`) supporting `rewind()`
/// for 2-pass VBR by cleanly respawning the decoder pipe.
#[derive(Debug)]
pub struct ProcessY4mSource {
    program: String,
    args: Vec<String>,
    width: u32,
    height: u32,
    fps_num: u32,
    fps_den: u32,
    child: Option<Child>,
    reader: Option<BufReader<ChildStdout>>,
    stderr_buf: Arc<Mutex<VecDeque<u8>>>,
    stderr_thread: Option<JoinHandle<()>>,
}

impl ProcessY4mSource {
    /// Opens an `ffmpeg` streaming pipe decoding any supported media container/codec (`.mp4`,
    /// `.mkv`, `.mov`, `.avi`, `.avs`, etc.) into DVD-resolution 4:2:0 Y4M with zero temp disk usage.
    pub fn open_ffmpeg(
        input: &Path,
        target_w: u32,
        target_h: u32,
        scale_mode: ScaleMode,
        bt709_to_bt601: bool,
        custom_ffmpeg: Option<&str>,
    ) -> Mpeg2Result<Self> {
        let status = probe_ffmpeg(custom_ffmpeg);
        if !status.available {
            return Err(Mpeg2Error::InvalidInput(
                "ffmpeg not found on PATH (required to decode non-.y4m video files; install ffmpeg or set its path in Setup)".to_string(),
            ));
        }
        let cm = if bt709_to_bt601 {
            ":in_color_matrix=bt709:out_color_matrix=bt601"
        } else {
            ""
        };
        let vf = match scale_mode {
            ScaleMode::Stretch => format!("scale={target_w}:{target_h}:flags=lanczos{cm}"),
            ScaleMode::Letterbox => format!(
                "scale={target_w}:{target_h}:force_original_aspect_ratio=decrease:flags=lanczos{cm},pad={target_w}:{target_h}:(ow-iw)/2:(oh-ih)/2:black"
            ),
            ScaleMode::Crop => format!(
                "scale={target_w}:{target_h}:force_original_aspect_ratio=increase:flags=lanczos{cm},crop={target_w}:{target_h}"
            ),
        };
        let args = vec![
            "-hide_banner".to_string(),
            "-loglevel".to_string(),
            "error".to_string(),
            "-i".to_string(),
            input.to_string_lossy().into_owned(),
            "-vf".to_string(),
            vf,
            "-pix_fmt".to_string(),
            "yuv420p".to_string(),
            "-f".to_string(),
            "yuv4mpegpipe".to_string(),
            "-".to_string(),
        ];
        Self::open_command(status.path, args)
    }

    /// Opens a VapourSynth `.vpy` script via `vspipe -c y4m <script.vpy> -`.
    pub fn open_vspipe(input: &Path, custom_vspipe: Option<&str>) -> Mpeg2Result<Self> {
        let status = probe_vspipe(custom_vspipe);
        if !status.available {
            return Err(Mpeg2Error::InvalidInput(
                "vspipe not found on PATH (required for VapourSynth .vpy scripts; install VapourSynth or set vspipe path in Setup)".to_string(),
            ));
        }
        let args = vec![
            "-c".to_string(),
            "y4m".to_string(),
            input.to_string_lossy().into_owned(),
            "-".to_string(),
        ];
        Self::open_command(status.path, args)
    }

    fn open_command(program: String, args: Vec<String>) -> Mpeg2Result<Self> {
        let mut src = Self {
            program,
            args,
            width: 0,
            height: 0,
            fps_num: 30_000,
            fps_den: 1001,
            child: None,
            reader: None,
            stderr_buf: Arc::new(Mutex::new(VecDeque::new())),
            stderr_thread: None,
        };
        src.spawn_stream()?;
        Ok(src)
    }

    fn stderr_tail(&mut self) -> String {
        if let Some(h) = self.stderr_thread.take() {
            let _ = h.join();
        }
        let guard = self
            .stderr_buf
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let bytes: Vec<u8> = guard.iter().copied().collect();
        String::from_utf8_lossy(&bytes).trim().to_string()
    }

    fn stop_child(&mut self) {
        self.reader = None;
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        if let Some(h) = self.stderr_thread.take() {
            let _ = h.join();
        }
    }

    fn spawn_stream(&mut self) -> Mpeg2Result<()> {
        self.stop_child();
        {
            let mut guard = self
                .stderr_buf
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.clear();
        }
        let mut child = Command::new(&self.program)
            .args(&self.args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                Mpeg2Error::InvalidInput(format!("spawn `{}` failed: {e}", self.program))
            })?;
        // Drain stderr concurrently into a 16 KiB ring buffer so the child can never deadlock on a full pipe.
        if let Some(mut stderr) = child.stderr.take() {
            let buf = Arc::clone(&self.stderr_buf);
            self.stderr_thread = Some(std::thread::spawn(move || {
                const MAX_STDERR_BYTES: usize = 16 * 1024;
                let mut tmp = [0u8; 4096];
                while let Ok(n) = stderr.read(&mut tmp) {
                    if n == 0 {
                        break;
                    }
                    let mut guard = buf
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    for &b in &tmp[..n] {
                        if guard.len() >= MAX_STDERR_BYTES {
                            guard.pop_front();
                        }
                        guard.push_back(b);
                    }
                }
            }));
        }
        let stdout = child.stdout.take().ok_or_else(|| {
            Mpeg2Error::InvalidInput(format!("failed to capture stdout from `{}`", self.program))
        })?;
        let mut reader = BufReader::with_capacity(1 << 20, stdout);
        let mut hdr_line = String::new();
        let n = reader
            .read_line(&mut hdr_line)
            .map_err(|e| Mpeg2Error::InvalidInput(format!("read piped Y4M header: {e}")))?;
        if n == 0 || !hdr_line.starts_with("YUV4MPEG2") {
            let _ = child.kill();
            let _ = child.wait();
            let detail = self.stderr_tail();
            return Err(Mpeg2Error::InvalidInput(if detail.is_empty() {
                format!("`{}` did not output a valid YUV4MPEG2 stream", self.program)
            } else {
                format!("`{}` error: {detail}", self.program)
            }));
        }
        let (w, h, fn_, fd) = parse_y4m_header_line(&hdr_line)?;
        self.width = w;
        self.height = h;
        self.fps_num = fn_;
        self.fps_den = fd;
        self.child = Some(child);
        self.reader = Some(reader);
        Ok(())
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn rewind(&mut self) -> Mpeg2Result<()> {
        self.spawn_stream()
    }

    pub fn next_frame(&mut self) -> Mpeg2Result<Option<Yuv420Frame>> {
        let Some(reader) = self.reader.as_mut() else {
            return Ok(None);
        };
        let frame = read_y4m_frame_from_buf(reader, self.width, self.height)?;
        if frame.is_none() {
            self.reader = None;
            if let Some(mut c) = self.child.take()
                && let Ok(status) = c.wait()
                && !status.success()
            {
                let detail = self.stderr_tail();
                return Err(Mpeg2Error::InvalidInput(if detail.is_empty() {
                    format!("`{}` exited with status {status}", self.program)
                } else {
                    format!("`{}` exited with status {status}: {detail}", self.program)
                }));
            }
            if let Some(h) = self.stderr_thread.take() {
                let _ = h.join();
            }
        }
        Ok(frame)
    }
}

impl Drop for ProcessY4mSource {
    fn drop(&mut self) {
        self.stop_child();
    }
}

/// Unified streaming frame source supporting native `.y4m`, VapourSynth `.vpy`, and any media
/// file decoded on-the-fly via `ffmpeg` (`.mp4`, `.mkv`, `.mov`, `.avi`, `.avs`, etc.).
#[derive(Debug)]
pub enum AutoFrameSource {
    Y4m(Y4mStreamReader<BufReader<File>>),
    Pipe(ProcessY4mSource),
}

impl AutoFrameSource {
    /// Opens `input` using native Y4M reading for `.y4m`, `vspipe` for `.vpy`, or `ffmpeg` for all
    /// other video formats.
    pub fn open_auto(
        input: &Path,
        target_w: u32,
        target_h: u32,
        scale_mode: ScaleMode,
        bt709_to_bt601: bool,
        custom_ffmpeg: Option<&str>,
        custom_vspipe: Option<&str>,
    ) -> Mpeg2Result<Self> {
        let ext = input
            .extension()
            .and_then(|e| e.to_str())
            .map_or_default(str::to_ascii_lowercase);
        match ext.as_str() {
            "y4m" => Ok(Self::Y4m(Y4mStreamReader::open_path(input)?)),
            "vpy" => Ok(Self::Pipe(ProcessY4mSource::open_vspipe(
                input,
                custom_vspipe,
            )?)),
            _ => Ok(Self::Pipe(ProcessY4mSource::open_ffmpeg(
                input,
                target_w,
                target_h,
                scale_mode,
                bt709_to_bt601,
                custom_ffmpeg,
            )?)),
        }
    }

    pub fn width(&self) -> u32 {
        match self {
            Self::Y4m(r) => r.width(),
            Self::Pipe(p) => p.width(),
        }
    }

    pub fn height(&self) -> u32 {
        match self {
            Self::Y4m(r) => r.height(),
            Self::Pipe(p) => p.height(),
        }
    }

    pub fn rewind(&mut self) -> Mpeg2Result<()> {
        match self {
            Self::Y4m(r) => r.rewind(),
            Self::Pipe(p) => p.rewind(),
        }
    }

    pub fn next_frame(&mut self) -> Mpeg2Result<Option<Yuv420Frame>> {
        match self {
            Self::Y4m(r) => r.next_frame(),
            Self::Pipe(p) => p.next_frame(),
        }
    }
}

/// Streaming, constant-memory YUV4MPEG2 (`.y4m`) 4:2:0 reader supporting `rewind()` for 2-pass VBR.
#[derive(Debug)]
pub struct Y4mStreamReader<R: BufRead + Seek> {
    reader: R,
    first_frame_offset: u64,
    width: u32,
    height: u32,
    fps_num: u32,
    fps_den: u32,
}

impl Y4mStreamReader<BufReader<File>> {
    /// Opens a `.y4m` file from disk for streaming frame-by-frame reading.
    pub fn open_path(path: &Path) -> Mpeg2Result<Self> {
        let file = File::open(path)
            .map_err(|e| Mpeg2Error::InvalidInput(format!("open Y4M `{}`: {e}", path.display())))?;
        Self::open(BufReader::with_capacity(1 << 20, file))
    }
}

impl<R: BufRead + Seek> Y4mStreamReader<R> {
    /// Parses the `YUV4MPEG2` stream header and positions the reader at frame 0.
    pub fn open(mut reader: R) -> Mpeg2Result<Self> {
        let mut hdr_line = String::new();
        let n = reader
            .read_line(&mut hdr_line)
            .map_err(|e| Mpeg2Error::InvalidInput(format!("read Y4M header: {e}")))?;
        if n == 0 || !hdr_line.starts_with("YUV4MPEG2") {
            return Err(Mpeg2Error::InvalidInput(
                "missing YUV4MPEG2 magic".to_string(),
            ));
        }
        let mut width = 0u32;
        let mut height = 0u32;
        let mut fps_num = 30_000u32;
        let mut fps_den = 1001u32;
        for tok in hdr_line.split_whitespace().skip(1) {
            if let Some(v) = tok.strip_prefix('W') {
                width = v.parse().unwrap_or(0);
            } else if let Some(v) = tok.strip_prefix('H') {
                height = v.parse().unwrap_or(0);
            } else if let Some(v) = tok.strip_prefix('F')
                && let Some((num, den)) = v.split_once(':')
            {
                fps_num = num.parse().unwrap_or(fps_num);
                fps_den = den.parse().unwrap_or(fps_den).max(1);
            }
        }
        if width == 0 || height == 0 {
            return Err(Mpeg2Error::InvalidInput(format!(
                "invalid Y4M dimensions {width}x{height}"
            )));
        }
        let first_frame_offset = reader
            .stream_position()
            .map_err(|e| Mpeg2Error::InvalidInput(format!("seek Y4M header: {e}")))?;
        Ok(Self {
            reader,
            first_frame_offset,
            width,
            height,
            fps_num,
            fps_den,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn fps_num(&self) -> u32 {
        self.fps_num
    }

    pub fn fps_den(&self) -> u32 {
        self.fps_den
    }

    /// Rewinds the stream back to frame 0 (used between Pass 1 and Pass 2).
    pub fn rewind(&mut self) -> Mpeg2Result<()> {
        self.reader
            .seek(SeekFrom::Start(self.first_frame_offset))
            .map_err(|e| Mpeg2Error::InvalidInput(format!("rewind Y4M: {e}")))?;
        Ok(())
    }

    /// Reads the next 4:2:0 frame, returning `Ok(None)` cleanly at EOF.
    pub fn next_frame(&mut self) -> Mpeg2Result<Option<Yuv420Frame>> {
        let mut fhdr = Vec::with_capacity(16);
        let n = self
            .reader
            .read_until(b'\n', &mut fhdr)
            .map_err(|e| Mpeg2Error::InvalidInput(format!("read Y4M frame header: {e}")))?;
        if n == 0 {
            return Ok(None);
        }
        if !fhdr.starts_with(b"FRAME") {
            return Err(Mpeg2Error::InvalidInput(
                "expected Y4M FRAME header".to_string(),
            ));
        }
        let w = self.width as usize;
        let h = self.height as usize;
        let y_len = w * h;
        let c_len = (w / 2) * (h / 2);
        let mut y = vec![0u8; y_len];
        let mut cb = vec![0u8; c_len];
        let mut cr = vec![0u8; c_len];
        if self.reader.read_exact(&mut y).is_err()
            || self.reader.read_exact(&mut cb).is_err()
            || self.reader.read_exact(&mut cr).is_err()
        {
            return Ok(None);
        }
        Ok(Some(Yuv420Frame {
            width: self.width,
            height: self.height,
            y,
            cb,
            cr,
            temporal_ref: 0,
            picture_type: 1,
            top_field_first: true,
            repeat_first_field: false,
        }))
    }
}

/// Writes a sequence of `Yuv420Frame`s into standard `YUV4MPEG2` (`.y4m`, `C420mpeg2`) bytes.
pub fn write_y4m(frames: &[Yuv420Frame], fps_num: u32, fps_den: u32) -> Vec<u8> {
    let Some(first) = frames.first() else {
        return Vec::new();
    };
    let header = format!(
        "YUV4MPEG2 W{} H{} F{fps_num}:{fps_den} Ip A1:1 C420mpeg2\n",
        first.width, first.height
    );
    let frame_bytes = first.y.len() + first.cb.len() + first.cr.len();
    let mut out = Vec::with_capacity(header.len() + frames.len() * (6 + frame_bytes));
    out.extend_from_slice(header.as_bytes());
    for f in frames {
        out.extend_from_slice(b"FRAME\n");
        out.extend_from_slice(&f.y);
        out.extend_from_slice(&f.cb);
        out.extend_from_slice(&f.cr);
    }
    out
}

/// Parses a `YUV4MPEG2` (`.y4m`) 4:2:0 stream into `Vec<Yuv420Frame>`.
pub fn read_y4m(data: &[u8]) -> Mpeg2Result<(Vec<Yuv420Frame>, u32, u32)> {
    let Some(nl) = data.iter().position(|&b| b == b'\n') else {
        return Err(Mpeg2Error::InvalidInput(
            "missing Y4M header newline".to_string(),
        ));
    };
    let hdr = std::str::from_utf8(&data[..nl])
        .map_err(|_| Mpeg2Error::InvalidInput("non-UTF8 Y4M header".to_string()))?;
    if !hdr.starts_with("YUV4MPEG2") {
        return Err(Mpeg2Error::InvalidInput(
            "missing YUV4MPEG2 magic".to_string(),
        ));
    }

    let mut width = 0usize;
    let mut height = 0usize;
    let mut fps_num = 30_000u32;
    let mut fps_den = 1001u32;

    for tok in hdr.split_whitespace().skip(1) {
        if let Some(v) = tok.strip_prefix('W') {
            width = v.parse().unwrap_or(0);
        } else if let Some(v) = tok.strip_prefix('H') {
            height = v.parse().unwrap_or(0);
        } else if let Some(v) = tok.strip_prefix('F')
            && let Some((n, d)) = v.split_once(':')
        {
            fps_num = n.parse().unwrap_or(fps_num);
            fps_den = d.parse().unwrap_or(fps_den).max(1);
        }
    }
    if width == 0 || height == 0 {
        return Err(Mpeg2Error::InvalidInput(format!(
            "invalid Y4M dimensions {width}x{height}"
        )));
    }

    let y_len = width * height;
    let c_len = (width / 2) * (height / 2);
    let mut pos = nl + 1;
    let mut frames = Vec::new();
    while pos < data.len() {
        let Some(rel_nl) = data[pos..].iter().position(|&b| b == b'\n') else {
            break;
        };
        let fhdr = &data[pos..pos + rel_nl];
        if !fhdr.starts_with(b"FRAME") {
            return Err(Mpeg2Error::InvalidInput(
                "expected Y4M FRAME header".to_string(),
            ));
        }
        pos += rel_nl + 1;
        if pos + y_len + c_len * 2 > data.len() {
            break;
        }
        let y = data[pos..pos + y_len].to_vec();
        pos += y_len;
        let cb = data[pos..pos + c_len].to_vec();
        pos += c_len;
        let cr = data[pos..pos + c_len].to_vec();
        pos += c_len;
        frames.push(Yuv420Frame {
            width: width as u32,
            height: height as u32,
            y,
            cb,
            cr,
            temporal_ref: 0,
            picture_type: 1,
            top_field_first: true,
            repeat_first_field: false,
        });
    }
    Ok((frames, fps_num, fps_den))
}
