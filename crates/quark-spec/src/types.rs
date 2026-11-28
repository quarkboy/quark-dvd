//! Primitive DVD-Video types: BCD timecodes, Video/Audio/Subpicture attributes, CLUT, PUO.

use std::fmt;

use crate::io::{Reader, Writer, bcd_to_u8, u8_to_bcd};
use crate::{SpecError, SpecResult};

/// Frame rate encoded in the upper 2 bits of `DvdTime::frame_u`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameRate {
    /// 25 fps (PAL / 625-line) — bits `01` (`0x40`).
    Pal25,
    /// 29.97 fps (NTSC / 525-line) — bits `11` (`0xC0`).
    Ntsc2997,
    /// Illegal/unknown frame rate code.
    Unknown(u8),
}

impl FrameRate {
    pub fn from_bits(bits: u8) -> Self {
        match bits & 0x03 {
            1 => Self::Pal25,
            3 => Self::Ntsc2997,
            other => Self::Unknown(other),
        }
    }

    pub fn to_bits(self) -> u8 {
        match self {
            Self::Pal25 => 1,
            Self::Ntsc2997 => 3,
            Self::Unknown(v) => v & 0x03,
        }
    }
}

/// 4-byte DVD BCD playback time (`hour:minute:second.frame` + frame rate).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DvdTime {
    pub hours: u8,
    pub minutes: u8,
    pub seconds: u8,
    pub frames: u8,
    pub frame_rate: FrameRate,
}

impl DvdTime {
    pub const ZERO_NTSC: Self = Self {
        hours: 0,
        minutes: 0,
        seconds: 0,
        frames: 0,
        frame_rate: FrameRate::Ntsc2997,
    };

    pub const ZERO_PAL: Self = Self {
        hours: 0,
        minutes: 0,
        seconds: 0,
        frames: 0,
        frame_rate: FrameRate::Pal25,
    };

    pub fn parse(r: &mut Reader<'_>) -> SpecResult<Self> {
        let raw = r.read_array::<4>("DvdTime")?;
        let hours = bcd_to_u8(raw[0], "DvdTime.hours")?;
        let minutes = bcd_to_u8(raw[1], "DvdTime.minutes")?;
        let seconds = bcd_to_u8(raw[2], "DvdTime.seconds")?;
        let frame_rate = FrameRate::from_bits(raw[3] >> 6);
        let frames = bcd_to_u8(raw[3] & 0x3F, "DvdTime.frames")?;
        Ok(Self {
            hours,
            minutes,
            seconds,
            frames,
            frame_rate,
        })
    }

    pub fn write(&self, w: &mut Writer) {
        w.write_u8(u8_to_bcd(self.hours));
        w.write_u8(u8_to_bcd(self.minutes));
        w.write_u8(u8_to_bcd(self.seconds));
        w.write_u8((self.frame_rate.to_bits() << 6) | (u8_to_bcd(self.frames) & 0x3F));
    }

    /// Total duration in integer milliseconds (approximate for 29.97 fps).
    pub fn total_millis(&self) -> u64 {
        let secs =
            u64::from(self.hours) * 3600 + u64::from(self.minutes) * 60 + u64::from(self.seconds);
        let frame_ms = match self.frame_rate {
            FrameRate::Pal25 => u64::from(self.frames) * 40,
            FrameRate::Ntsc2997 => (u64::from(self.frames) * 1001) / 30,
            FrameRate::Unknown(_) => 0,
        };
        secs * 1000 + frame_ms
    }
}

impl fmt::Display for DvdTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let fps = match self.frame_rate {
            FrameRate::Pal25 => "25fps",
            FrameRate::Ntsc2997 => "29.97fps",
            FrameRate::Unknown(_) => "?fps",
        };
        write!(
            f,
            "{:02}:{:02}:{:02}.{:02} ({fps})",
            self.hours, self.minutes, self.seconds, self.frames
        )
    }
}

/// Television video standard (NTSC 525/60 or PAL 625/50).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoStandard {
    Ntsc,
    Pal,
}

/// Display aspect ratio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AspectRatio {
    Ratio4x3,
    Ratio16x9,
    Reserved(u8),
}

/// MPEG video compression mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoCodingMode {
    Mpeg1,
    Mpeg2,
    Reserved(u8),
}

/// Picture resolution code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PictureSize {
    /// 720x480 (NTSC) or 720x576 (PAL)
    Full720,
    /// 704x480 (NTSC) or 704x576 (PAL)
    Cropped704,
    /// 352x480 (NTSC) or 352x576 (PAL)
    HalfD1,
    /// 352x240 (NTSC) or 352x288 (PAL)
    Sif352,
}

impl PictureSize {
    pub fn dimensions(self, std: VideoStandard) -> (u16, u16) {
        let h_full = match std {
            VideoStandard::Ntsc => 480,
            VideoStandard::Pal => 576,
        };
        match self {
            Self::Full720 => (720, h_full),
            Self::Cropped704 => (704, h_full),
            Self::HalfD1 => (352, h_full),
            Self::Sif352 => (352, h_full / 2),
        }
    }
}

/// 2-byte DVD Video Attributes (`V_ATR`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoAttributes {
    pub coding_mode: VideoCodingMode,
    pub standard: VideoStandard,
    pub aspect_ratio: AspectRatio,
    pub permit_pan_scan: bool,
    pub permit_letterbox: bool,
    pub line21_cc_field1: bool,
    pub line21_cc_field2: bool,
    pub cbr: bool,
    pub picture_size: PictureSize,
    pub letterboxed: bool,
    pub film_mode: bool,
}

impl VideoAttributes {
    pub fn ntsc_16x9_mpeg2() -> Self {
        Self {
            coding_mode: VideoCodingMode::Mpeg2,
            standard: VideoStandard::Ntsc,
            aspect_ratio: AspectRatio::Ratio16x9,
            permit_pan_scan: false,
            permit_letterbox: true,
            line21_cc_field1: false,
            line21_cc_field2: false,
            cbr: false,
            picture_size: PictureSize::Full720,
            letterboxed: false,
            film_mode: false,
        }
    }

    pub fn pal_16x9_mpeg2() -> Self {
        Self {
            standard: VideoStandard::Pal,
            ..Self::ntsc_16x9_mpeg2()
        }
    }

    pub fn from_u16(raw: u16) -> Self {
        let coding_mode = match (raw >> 14) & 0x03 {
            0 => VideoCodingMode::Mpeg1,
            1 => VideoCodingMode::Mpeg2,
            other => VideoCodingMode::Reserved(other as u8),
        };
        let standard = if ((raw >> 12) & 0x03) == 1 {
            VideoStandard::Pal
        } else {
            VideoStandard::Ntsc
        };
        let aspect_ratio = match (raw >> 10) & 0x03 {
            0 => AspectRatio::Ratio4x3,
            3 => AspectRatio::Ratio16x9,
            other => AspectRatio::Reserved(other as u8),
        };
        // Note: in DVD spec, bit=0 means permitted, bit=1 means prohibited!
        let permit_pan_scan = ((raw >> 9) & 1) == 0;
        let permit_letterbox = ((raw >> 8) & 1) == 0;
        let line21_cc_field1 = ((raw >> 7) & 1) != 0;
        let line21_cc_field2 = ((raw >> 6) & 1) != 0;
        // Bit 5 is reserved in DVD-Video Book B V_ATR.
        let cbr = ((raw >> 4) & 1) != 0;
        let picture_size = match (raw >> 2) & 0x03 {
            0 => PictureSize::Full720,
            1 => PictureSize::Cropped704,
            2 => PictureSize::HalfD1,
            _ => PictureSize::Sif352,
        };
        let letterboxed = ((raw >> 1) & 1) != 0;
        let film_mode = (raw & 1) != 0;

        Self {
            coding_mode,
            standard,
            aspect_ratio,
            permit_pan_scan,
            permit_letterbox,
            line21_cc_field1,
            line21_cc_field2,
            cbr,
            picture_size,
            letterboxed,
            film_mode,
        }
    }

    pub fn to_u16(self) -> u16 {
        let mut raw = 0u16;
        let cm = match self.coding_mode {
            VideoCodingMode::Mpeg1 => 0,
            VideoCodingMode::Mpeg2 => 1,
            VideoCodingMode::Reserved(v) => u16::from(v & 3),
        };
        raw |= cm << 14;
        if self.standard == VideoStandard::Pal {
            raw |= 1 << 12;
        }
        let ar = match self.aspect_ratio {
            AspectRatio::Ratio4x3 => 0,
            AspectRatio::Ratio16x9 => 3,
            AspectRatio::Reserved(v) => u16::from(v & 3),
        };
        raw |= ar << 10;
        if !self.permit_pan_scan {
            raw |= 1 << 9;
        }
        if !self.permit_letterbox {
            raw |= 1 << 8;
        }
        if self.line21_cc_field1 {
            raw |= 1 << 7;
        }
        if self.line21_cc_field2 {
            raw |= 1 << 6;
        }
        if self.cbr {
            raw |= 1 << 4;
        }
        let ps = match self.picture_size {
            PictureSize::Full720 => 0,
            PictureSize::Cropped704 => 1,
            PictureSize::HalfD1 => 2,
            PictureSize::Sif352 => 3,
        };
        raw |= ps << 2;
        if self.letterboxed {
            raw |= 1 << 1;
        }
        if self.film_mode {
            raw |= 1;
        }
        raw
    }

    pub fn parse(r: &mut Reader<'_>) -> SpecResult<Self> {
        Ok(Self::from_u16(r.read_u16("VideoAttributes")?))
    }

    pub fn write(self, w: &mut Writer) {
        w.write_u16(self.to_u16());
    }
}

/// Audio coding format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioCodingMode {
    Ac3,
    Mpeg1,
    Mpeg2Ext,
    Lpcm,
    Dts,
    Unknown(u8),
}

/// 8-byte DVD Audio Stream Attributes (`AST_ATR`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioAttributes {
    pub coding_mode: AudioCodingMode,
    pub multichannel_ext: bool,
    pub language_present: bool,
    pub application_mode: u8,
    pub quantization: u8,
    pub sample_rate_khz: u8,
    pub channels: u8,
    pub language_code: [u8; 2],
    pub code_extension: u8,
    pub application_info: u8,
}

impl AudioAttributes {
    /// VTS-wide attributes that must agree for a shared logical audio slot.
    pub fn compatible_slot(&self, other: &Self) -> bool {
        self.coding_mode == other.coding_mode
            && self.language_code == other.language_code
            && self.quantization == other.quantization
            && self.sample_rate_khz == other.sample_rate_khz
    }
    pub fn ac3_stereo(lang: [u8; 2]) -> Self {
        Self {
            coding_mode: AudioCodingMode::Ac3,
            multichannel_ext: false,
            language_present: true,
            application_mode: 0,
            quantization: 0,
            sample_rate_khz: 48,
            channels: 2,
            language_code: lang,
            code_extension: 1,
            application_info: 0,
        }
    }

    pub fn parse(r: &mut Reader<'_>) -> SpecResult<Self> {
        let b = r.read_array::<8>("AudioAttributes")?;
        let coding_mode = match (b[0] >> 5) & 0x07 {
            0 => AudioCodingMode::Ac3,
            2 => AudioCodingMode::Mpeg1,
            3 => AudioCodingMode::Mpeg2Ext,
            4 => AudioCodingMode::Lpcm,
            6 => AudioCodingMode::Dts,
            other => AudioCodingMode::Unknown(other),
        };
        let multichannel_ext = ((b[0] >> 4) & 1) != 0;
        let language_present = ((b[0] >> 2) & 0x03) == 1;
        let application_mode = b[0] & 0x03;
        let quantization = (b[1] >> 6) & 0x03;
        let sample_rate_khz = if ((b[1] >> 4) & 0x03) == 1 { 96 } else { 48 };
        let channels = (b[1] & 0x07) + 1;
        let language_code = [b[2], b[3]];
        let code_extension = b[5];
        let application_info = b[7];

        Ok(Self {
            coding_mode,
            multichannel_ext,
            language_present,
            application_mode,
            quantization,
            sample_rate_khz,
            channels,
            language_code,
            code_extension,
            application_info,
        })
    }

    pub fn write(&self, w: &mut Writer) {
        let cm = match self.coding_mode {
            AudioCodingMode::Ac3 => 0,
            AudioCodingMode::Mpeg1 => 2,
            AudioCodingMode::Mpeg2Ext => 3,
            AudioCodingMode::Lpcm => 4,
            AudioCodingMode::Dts => 6,
            AudioCodingMode::Unknown(v) => v & 7,
        };
        let b0 = (cm << 5)
            | (u8::from(self.multichannel_ext) << 4)
            | (u8::from(self.language_present) << 2)
            | (self.application_mode & 0x03);
        let sr = u8::from(self.sample_rate_khz == 96);
        let ch = self.channels.saturating_sub(1) & 0x07;
        let b1 = ((self.quantization & 0x03) << 6) | (sr << 4) | ch;
        w.write_bytes(&[
            b0,
            b1,
            self.language_code[0],
            self.language_code[1],
            0,
            self.code_extension,
            0,
            self.application_info,
        ]);
    }
}

/// 6-byte DVD Subpicture Stream Attributes (`SPST_ATR`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubpictureAttributes {
    pub coding_mode: u8,
    pub language_present: bool,
    pub language_code: [u8; 2],
    pub code_extension: u8,
}

impl SubpictureAttributes {
    pub fn rle(lang: [u8; 2]) -> Self {
        Self {
            coding_mode: 0,
            language_present: lang[0] != 0 || lang[1] != 0,
            language_code: lang,
            code_extension: 1,
        }
    }

    pub fn parse(r: &mut Reader<'_>) -> SpecResult<Self> {
        let b = r.read_array::<6>("SubpictureAttributes")?;
        Ok(Self {
            coding_mode: (b[0] >> 5) & 0x07,
            language_present: (b[0] & 0x03) == 1,
            language_code: [b[2], b[3]],
            code_extension: b[5],
        })
    }

    pub fn write(&self, w: &mut Writer) {
        let b0 = ((self.coding_mode & 0x07) << 5) | u8::from(self.language_present);
        w.write_bytes(&[
            b0,
            0,
            self.language_code[0],
            self.language_code[1],
            0,
            self.code_extension,
        ]);
    }
}

/// 32-bit Prohibited User Operations (`UOP_CTL` / `PUO`) bitmask.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PuoMask(pub u32);

impl PuoMask {
    pub const TIME_OR_PTT_PLAY_SEARCH: u32 = 1 << 0;
    pub const PTT_PLAY_OR_SEARCH: u32 = 1 << 1;
    pub const TITLE_PLAY: u32 = 1 << 2;
    pub const STOP: u32 = 1 << 3;
    pub const GO_UP: u32 = 1 << 4;
    pub const TIME_OR_PTT_SEARCH: u32 = 1 << 5;
    pub const PREV_OR_TOP_PG_SEARCH: u32 = 1 << 6;
    pub const NEXT_PG_SEARCH: u32 = 1 << 7;
    pub const FORWARD_SCAN: u32 = 1 << 8;
    pub const BACKWARD_SCAN: u32 = 1 << 9;
    pub const MENU_CALL_TITLE: u32 = 1 << 10;
    pub const MENU_CALL_ROOT: u32 = 1 << 11;
    pub const MENU_CALL_SUBPICTURE: u32 = 1 << 12;
    pub const MENU_CALL_AUDIO: u32 = 1 << 13;
    pub const MENU_CALL_ANGLE: u32 = 1 << 14;
    pub const MENU_CALL_PTT: u32 = 1 << 15;
    pub const RESUME: u32 = 1 << 16;
    pub const BUTTON_SELECT_OR_ACTIVATE: u32 = 1 << 17;
    pub const STILL_OFF: u32 = 1 << 18;
    pub const PAUSE_ON: u32 = 1 << 19;
    pub const AUDIO_STREAM_CHANGE: u32 = 1 << 20;
    pub const SUBPICTURE_STREAM_CHANGE: u32 = 1 << 21;
    pub const ANGLE_CHANGE: u32 = 1 << 22;
    pub const KARAOKE_AUDIO_PRES_MODE_CHANGE: u32 = 1 << 23;
    pub const VIDEO_PRES_MODE_CHANGE: u32 = 1 << 24;

    pub fn is_prohibited(self, bit: u32) -> bool {
        (self.0 & bit) != 0
    }

    pub fn has_reserved_bits(self) -> bool {
        (self.0 & 0xFE00_0000) != 0
    }
}

/// DVD 4-byte CLUT entry (`0x00, Y, Cr, Cb`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct YCbCrColor {
    pub y: u8,
    pub cr: u8,
    pub cb: u8,
}

impl YCbCrColor {
    pub const BLACK: Self = Self {
        y: 16,
        cr: 128,
        cb: 128,
    };
    pub const WHITE: Self = Self {
        y: 235,
        cr: 128,
        cb: 128,
    };
    pub const YELLOW: Self = Self {
        y: 210,
        cr: 146,
        cb: 16,
    };
    pub const CYAN: Self = Self {
        y: 170,
        cr: 16,
        cb: 166,
    };

    pub fn parse(r: &mut Reader<'_>) -> SpecResult<Self> {
        let b = r.read_array::<4>("YCbCrColor")?;
        if b[0] != 0 {
            return Err(SpecError::InvalidField {
                context: "YCbCrColor",
                message: format!("leading byte must be 0x00, got 0x{:02X}", b[0]),
            });
        }
        Ok(Self {
            y: b[1],
            cr: b[2],
            cb: b[3],
        })
    }

    pub fn write(self, w: &mut Writer) {
        w.write_bytes(&[0, self.y, self.cr, self.cb]);
    }
}
