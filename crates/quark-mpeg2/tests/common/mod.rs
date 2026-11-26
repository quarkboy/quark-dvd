use std::path::Path;
use std::process::Command;

pub fn reference_y4m(input: &Path, limit: Option<usize>) -> Option<Vec<u8>> {
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-nostdin", "-v", "error", "-xerror", "-i"])
        .arg(input);
    if let Some(n) = limit {
        cmd.arg("-frames:v").arg(n.to_string());
    }
    let output = match cmd
        .args(["-pix_fmt", "yuv420p", "-f", "yuv4mpegpipe", "-"])
        .output()
    {
        Ok(output) => output,
        Err(e)
            if e.kind() == std::io::ErrorKind::NotFound
                && std::env::var("QUARK_REQUIRE_FFMPEG").unwrap_or_default() != "1" =>
        {
            return None;
        }
        Err(e) => panic!("failed to run FFmpeg: {e}"),
    };
    assert!(
        output.status.success(),
        "FFmpeg failed for {}: {}",
        input.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    Some(output.stdout)
}
