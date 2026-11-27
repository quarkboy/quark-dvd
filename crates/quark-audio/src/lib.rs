//! DVD audio encoding from prepared 48 kHz integer PCM WAVE.
mod wave;

use oxideav_core::{AudioFrame, CodecId, CodecParameters, Encoder, Error, Frame, SampleFormat};
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::Path;
use wave::Wave;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    Ac3,
    Mp2,
}

impl Codec {
    pub fn from_output(path: &Path) -> Result<Self, String> {
        match path
            .extension()
            .and_then(|s| s.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("ac3") => Ok(Self::Ac3),
            Some("mp2" | "mpa") => Ok(Self::Mp2),
            _ => Err("use .ac3 or .mp2 for the output file".into()),
        }
    }

    fn bitrate(self, channels: usize, requested: Option<u32>) -> io::Result<u32> {
        let default = match (self, channels) {
            (Self::Ac3, 1) => 96,
            (Self::Ac3, 2) => 192,
            (Self::Ac3, 6) => 448,
            (Self::Mp2, 1) => 128,
            (Self::Mp2, 2) => 256,
            _ => {
                return Err(io::Error::other(
                    "MP2 accepts mono or stereo. Use AC-3 for 5.1.",
                ));
            }
        };
        let rate = requested.unwrap_or(default);
        let valid = match self {
            Self::Ac3 => [
                32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 448,
            ]
            .contains(&rate),
            Self::Mp2 if channels == 1 => {
                [32, 48, 56, 64, 80, 96, 112, 128, 160, 192].contains(&rate)
            }
            Self::Mp2 => [64, 96, 112, 128, 160, 192, 224, 256, 320, 384].contains(&rate),
        };
        if valid {
            Ok(rate)
        } else {
            Err(io::Error::other(format!(
                "unsupported DVD {self:?} bitrate {rate} kb/s for {channels} channels"
            )))
        }
    }

    fn frame(self, wav: &Wave, input: &[u8]) -> Frame {
        let stride = wav.channels * wav.sample_bytes;
        let samples = input.len() / stride;
        let mut planes = match self {
            Self::Ac3 => vec![Vec::with_capacity(samples * wav.channels * 4)],
            Self::Mp2 => (0..wav.channels)
                .map(|_| Vec::with_capacity(samples * 2))
                .collect(),
        };
        for row in input.chunks_exact(stride) {
            for ch in 0..wav.channels {
                // WAVE FL FR FC LFE SL SR -> classic AC-3 L C R SL SR LFE.
                let slot = if wav.channels == 6 {
                    [0, 2, 1, 4, 5, 3][ch]
                } else {
                    ch
                };
                let start = slot * wav.sample_bytes;
                let mut word = [0; 4];
                word[4 - wav.sample_bytes..].copy_from_slice(&row[start..start + wav.sample_bytes]);
                let sample = i32::from_le_bytes(word);
                match self {
                    Self::Ac3 => {
                        // The codec accepts normalized f32 PCM (24 significant bits).
                        #[allow(clippy::cast_precision_loss)]
                        let normalized = sample as f32 / 2_147_483_648.0;
                        planes[0].extend_from_slice(&normalized.to_le_bytes());
                    }
                    Self::Mp2 => {
                        planes[ch].extend_from_slice(&((sample >> 16) as i16).to_le_bytes());
                    }
                }
            }
        }
        Frame::Audio(AudioFrame {
            samples: samples as u32,
            pts: None,
            data: planes,
        })
    }
}

#[derive(Debug)]
pub struct Report {
    pub channels: usize,
    pub bitrate_kbps: u32,
    pub samples: usize,
    pub bytes: u64,
}

fn drain(encoder: &mut dyn Encoder, output: &mut impl Write) -> io::Result<u64> {
    let mut bytes = 0;
    loop {
        match encoder.receive_packet() {
            Ok(packet) => {
                output.write_all(&packet.data)?;
                bytes += packet.data.len() as u64;
            }
            Err(Error::NeedMore | Error::Eof) => return Ok(bytes),
            Err(err) => return Err(io::Error::other(err)),
        }
    }
}

/// Encode into a sibling temporary file and publish only a complete stream.
pub fn encode(input: &Path, output: &Path, bitrate: Option<u32>) -> Result<Report, String> {
    let codec = Codec::from_output(output)?;
    encode_file(input, output, codec, bitrate).map_err(|err| err.to_string())
}

fn encode_file(
    input: &Path,
    output: &Path,
    codec: Codec,
    bitrate: Option<u32>,
) -> io::Result<Report> {
    if output.exists() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "output already exists. Choose a new filename",
        ));
    }
    let mut reader = BufReader::new(File::open(input)?);
    let wav = Wave::read(&mut reader)?;
    let rate = codec.bitrate(wav.channels, bitrate)?;
    let mut params = CodecParameters::audio(CodecId::new(if codec == Codec::Ac3 {
        "ac3"
    } else {
        "mp2"
    }));
    params.sample_rate = Some(48_000);
    params.channels = Some(wav.channels as u16);
    params.sample_format = Some(if codec == Codec::Ac3 {
        SampleFormat::F32
    } else {
        SampleFormat::S16
    });
    params.bit_rate = Some(u64::from(rate) * 1000);
    let mut encoder = match codec {
        Codec::Ac3 => oxideav_ac3::encoder::make_encoder(&params),
        Codec::Mp2 => oxideav_mp2::make_encoder(&params),
    }
    .map_err(io::Error::other)?;
    let folder = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut staged = tempfile::NamedTempFile::new_in(folder)?;
    let stride = wav.channels * wav.sample_bytes;
    let unit = if codec == Codec::Ac3 { 1536 } else { 1152 };
    let mut buf = vec![0; unit * stride];
    let mut remaining = wav.samples;
    let mut writer = BufWriter::new(staged.as_file_mut());
    let mut bytes = 0;
    while remaining > 0 {
        let n = remaining.min(unit);
        let chunk = &mut buf[..n * stride];
        reader.read_exact(chunk)?;
        encoder
            .send_frame(&codec.frame(&wav, chunk))
            .map_err(io::Error::other)?;
        bytes += drain(&mut *encoder, &mut writer)?;
        remaining -= n;
    }
    // Raw DVD streams carry no gapless trim metadata. Feed the analysis delay
    // through the filter bank before flush pads the last partial syncframe.
    let delay = if codec == Codec::Ac3 { 256 } else { 481 };
    buf[..delay * stride].fill(0);
    encoder
        .send_frame(&codec.frame(&wav, &buf[..delay * stride]))
        .map_err(io::Error::other)?;
    encoder.flush().map_err(io::Error::other)?;
    bytes += drain(&mut *encoder, &mut writer)?;
    writer.flush()?;
    drop(writer);
    staged.persist_noclobber(output)?;
    Ok(Report {
        channels: wav.channels,
        bitrate_kbps: rate,
        samples: wav.samples,
        bytes,
    })
}
