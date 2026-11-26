//! Navigation data accompanying an editable, demultiplexed program chain.
//! QMN1 stores a length-prefixed DVD PGC, a big-endian GOP index for each cell,
//! then (GOP index, source PTM, DVD highlight table) records through EOF.
//! QMN2 inserts the original stream attributes and VOBU timing table before the highlights.
use quark_mux::MenuHighlight;
use quark_spec::io::{Reader, Writer};
use quark_spec::pgc::Pgc;
use quark_spec::vob::Hli;
use quark_spec::{SpecError, SpecResult};

#[derive(Debug, Clone)]
pub struct PgcLayout {
    pub timing: Vec<quark_mux::VobuTiming>,
    pub audio_attrs: Vec<quark_spec::types::AudioAttributes>,
    pub subp_attrs: Vec<quark_spec::types::SubpictureAttributes>,
    pub pgc: Pgc,
    pub cell_start_gops: Vec<usize>,
    pub highlights: Vec<MenuHighlight>,
}

impl PgcLayout {
    pub fn validate_cells(&self, gops: usize) -> SpecResult<()> {
        if self.cell_start_gops.first() != Some(&0)
            || self.cell_start_gops.len() != self.pgc.cell_playback.len()
            || !self.cell_start_gops.windows(2).all(|p| p[0] < p[1])
            || self.cell_start_gops.last().is_some_and(|&g| g >= gops)
        {
            return Err(SpecError::InvalidField {
                context: "cell layout",
                message: "cell boundaries do not match video GOPs".into(),
            });
        }
        Ok(())
    }

    pub fn serialize(&self) -> SpecResult<Vec<u8>> {
        if self.cell_start_gops.len() != self.pgc.cell_playback.len() {
            return Err(SpecError::InvalidField {
                context: "cell layout",
                message: "one GOP offset is required for each cell".into(),
            });
        }
        if self.audio_attrs.len() > 8 || self.subp_attrs.len() > 32 {
            return Err(SpecError::InvalidField {
                context: "stream attributes",
                message: "DVD stream count exceeded".into(),
            });
        }
        let mut w = Writer::new();
        w.write_bytes(b"QMN2");
        let pgc = self.pgc.serialize()?;
        w.write_u32(pgc.len() as u32);
        w.write_bytes(&pgc);
        for &gop in &self.cell_start_gops {
            w.write_u32(gop as u32);
        }
        w.write_u8(self.audio_attrs.len() as u8);
        for a in &self.audio_attrs {
            a.write(&mut w);
        }
        w.write_u8(self.subp_attrs.len() as u8);
        for a in &self.subp_attrs {
            a.write(&mut w);
        }
        w.write_u32(self.timing.len() as u32);
        for v in &self.timing {
            w.write_u32(v.gop as u32);
            w.write_u8(v.cell);
            w.write_u32(v.ticks);
        }
        for h in &self.highlights {
            w.write_u32(h.gop as u32);
            w.write_u32(h.source_ptm);
            h.hli.write(&mut w);
        }
        Ok(w.into_vec())
    }

    pub fn parse(data: &[u8]) -> SpecResult<Self> {
        let mut r = Reader::new(data);
        let version = r.read_bytes(4, "PGC layout")?;
        if version != b"QMN1" && version != b"QMN2" {
            return Err(SpecError::InvalidField {
                context: "menu layout",
                message: "unknown format".into(),
            });
        }
        let len = r.read_u32("PGC length")? as usize;
        let pgc = Pgc::parse(r.read_bytes(len, "menu PGC")?)?;
        let cell_start_gops = (0..pgc.cell_playback.len())
            .map(|_| r.read_u32("cell GOP").map(|g| g as usize))
            .collect::<SpecResult<Vec<_>>>()?;
        let mut timing = Vec::new();
        let mut audio_attrs = Vec::new();
        let mut subp_attrs = Vec::new();
        if version == b"QMN2" {
            for _ in 0..r.read_u8("audio attributes")? {
                audio_attrs.push(quark_spec::types::AudioAttributes::parse(&mut r)?);
            }
            for _ in 0..r.read_u8("subtitle attributes")? {
                subp_attrs.push(quark_spec::types::SubpictureAttributes::parse(&mut r)?);
            }
            for _ in 0..r.read_u32("VOBU count")? {
                timing.push(quark_mux::VobuTiming {
                    gop: r.read_u32("VOBU GOP")? as usize,
                    cell: r.read_u8("VOBU cell")?,
                    ticks: r.read_u32("VOBU duration")?,
                });
            }
        }
        let mut highlights = Vec::new();
        while r.remaining() > 0 {
            highlights.push(MenuHighlight {
                gop: r.read_u32("highlight GOP")? as usize,
                source_ptm: r.read_u32("source PTM")?,
                hli: Hli::parse(&mut r)?,
            });
        }
        if !highlights.windows(2).all(|p| p[0].gop <= p[1].gop) {
            return Err(SpecError::InvalidField {
                context: "menu layout",
                message: "unordered highlight GOPs".into(),
            });
        }
        Ok(Self {
            timing,
            audio_attrs,
            subp_attrs,
            pgc,
            cell_start_gops,
            highlights,
        })
    }
}
