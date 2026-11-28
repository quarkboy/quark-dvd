use quark_audio::encode;
use quark_es::audio::analyze_audio_auto;
use quark_es::mpeg2::{analyze_mpeg2_video, build_synthetic_mpeg2_stream};
use quark_mux::{DEFAULT_INITIAL_PTM, MuxAudioTrack, MuxJob, mux_vob};
use quark_spec::types::{PuoMask, VideoStandard};
use std::{fs, path::Path, process::Command};

const N: usize = 18_432; // exact multiple of both 1,152 and 1,536 samples
const HZ: [f64; 6] = [300., 440., 560., 60., 740., 860.];

fn master(channels: u16, mask: u32) -> Vec<u8> {
    let stride = 3 * channels;
    let mut wav = b"RIFF".to_vec();
    wav.extend((60 + N as u32 * u32::from(stride)).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(40_u32.to_le_bytes());
    wav.extend(0xfffe_u16.to_le_bytes());
    wav.extend(channels.to_le_bytes());
    wav.extend(48_000_u32.to_le_bytes());
    wav.extend((48_000 * u32::from(stride)).to_le_bytes());
    wav.extend(stride.to_le_bytes());
    wav.extend(24_u16.to_le_bytes());
    wav.extend(22_u16.to_le_bytes());
    wav.extend(24_u16.to_le_bytes());
    wav.extend(mask.to_le_bytes());
    wav.extend([1, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113]);
    wav.extend(b"data");
    wav.extend((N as u32 * u32::from(stride)).to_le_bytes());
    for n in 0..N {
        for &freq in &HZ[..usize::from(channels)] {
            let value = if n < N - 1024 {
                0.4 * (std::f64::consts::TAU * freq * f64::from(n as u32) / 48_000.).sin()
            } else if n >= N - 32 {
                0.75
            } else {
                0.
            };
            wav.extend_from_slice(&((value * 8_388_607.) as i32).to_le_bytes()[..3]);
        }
    }
    wav
}

fn decoder_check(file: &Path, channels: usize, delay: usize) {
    let run = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-xerror",
            "-err_detect",
            "crccheck+explode",
            "-i",
        ])
        .arg(file)
        .args(["-f", "f32le", "-"])
        .output();
    if matches!(&run, Err(e) if e.kind() == std::io::ErrorKind::NotFound)
        && std::env::var("QUARK_REQUIRE_FFMPEG").unwrap_or_default() != "1"
    {
        return;
    }
    let run = run.unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let pcm: Vec<_> = run
        .stdout
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&b| f32::from_le_bytes(b))
        .collect();
    for ch in 0..channels {
        let strength = |freq| {
            let (mut x, mut y) = (0., 0.);
            for i in 0..4800 {
                let sample = f64::from(pcm[(4800 + i) * channels + ch]);
                let phase: f64 = std::f64::consts::TAU * freq * f64::from(i as u32) / 48_000.;
                x += sample * phase.cos();
                y += sample * phase.sin();
            }
            x.hypot(y)
        };
        let expected = strength(HZ[ch]);
        assert!(expected > 200., "quiet channel {ch}");
        for (other_ch, &other) in HZ[..channels].iter().enumerate() {
            if other_ch != ch {
                assert!(strength(other) < 0.1 * expected, "misrouted channel {ch}");
            }
        }
    }
    // After the last input sample's time, the first channel must still carry the delayed final burst.
    assert!(
        pcm[(N + delay - 32) * channels..(N + delay) * channels]
            .iter()
            .step_by(channels)
            .any(|x| x.abs() > 0.12)
    );
}

#[test]
fn prepared_audio_survives_encoding_muxing_and_independent_decoding() {
    let dir = tempfile::tempdir().unwrap();
    for (ch, mask, ext, rate, delay, unit) in [
        (6, 0x60f, "ac3", 448, 256, 1536),
        (2, 3, "ac3", 192, 256, 1536),
        (1, 4, "ac3", 96, 256, 1536),
        (2, 3, "mp2", 256, 481, 1152),
        (1, 4, "mp2", 128, 481, 1152),
    ] {
        let input = dir.path().join("master.wav");
        fs::write(&input, master(ch, mask)).unwrap();
        let output = dir.path().join(format!("test{ch}.{ext}"));
        let report = encode(&input, &output, None).unwrap();
        assert_eq!(report.samples, N);
        let es = fs::read(&output).unwrap();
        let info = analyze_audio_auto(&es).unwrap();
        assert!(info.is_dvd_compliant());
        assert_eq!(
            (info.channels, info.bitrate_kbps, info.sample_rate_hz),
            (ch as u8, rate, 48_000)
        );
        assert_eq!(info.frames.len(), (N + delay).div_ceil(unit));
        decoder_check(&output, usize::from(ch), delay);

        let video = build_synthetic_mpeg2_stream(VideoStandard::Pal, 2, 12);
        let mux = mux_vob(&MuxJob {
            video_data: &video,
            video_info: analyze_mpeg2_video(&video).unwrap(),
            audio_tracks: vec![MuxAudioTrack { data: &es, info }],
            spu_events: vec![],
            vob_id: 1,
            cell_start_gops: vec![0],
            hli: None,
            uop_ctl: PuoMask(0),
            initial_ptm: DEFAULT_INITIAL_PTM,
        })
        .unwrap();
        let demux = quark_mux::demux::demux_vob(&mux.vob_bytes).unwrap();
        let track = if ext == "ac3" {
            &demux.ac3_tracks[&0x80]
        } else {
            &demux.mp2_tracks[&0xc0]
        };
        assert_eq!(track, &es);
    }
}

#[test]
fn invalid_inputs_and_existing_outputs_are_preserved() {
    let dir = tempfile::tempdir().unwrap();
    let wav = dir.path().join("source.wav");
    let ac3 = dir.path().join("result.ac3");
    for (ch, mask) in [(6, 0), (6, 0x37), (4, 0x33)] {
        fs::write(&wav, master(ch, mask)).unwrap();
        assert!(encode(&wav, &ac3, None).is_err());
        assert!(!ac3.exists());
    }
    fs::write(&wav, master(6, 0x3f)).unwrap();
    assert!(encode(&wav, &dir.path().join("six.mp2"), None).is_err());
    assert!(encode(&wav, &ac3, Some(640)).is_err());
    fs::write(&ac3, b"keep existing track").unwrap();
    assert!(encode(&wav, &ac3, None).is_err());
    assert_eq!(fs::read(&ac3).unwrap(), b"keep existing track");
}
