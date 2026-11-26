//! Minimal zero-dependency CLI argument cursor with strict missing/invalid value reporting.

use std::str::FromStr;

#[derive(Debug)]
pub struct ArgCursor<'a> {
    args: &'a [String],
    pos: usize,
}

#[allow(dead_code)]
impl<'a> ArgCursor<'a> {
    pub const fn new(args: &'a [String]) -> Self {
        Self { args, pos: 0 }
    }

    pub fn next(&mut self) -> Option<&'a str> {
        let s = self.args.get(self.pos)?.as_str();
        self.pos += 1;
        Some(s)
    }

    pub fn require_value(&mut self, flag: &str) -> Result<&'a str, String> {
        self.next()
            .ok_or_else(|| format!("missing value for `{flag}`"))
    }

    pub fn require_parsed<T: FromStr>(&mut self, flag: &str) -> Result<T, String>
    where
        T::Err: std::fmt::Display,
    {
        let raw = self.require_value(flag)?;
        raw.parse::<T>()
            .map_err(|e| format!("invalid value `{raw}` for `{flag}`: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_reports_missing_and_invalid_values() {
        let args = vec!["--bitrate".to_string(), "not_a_num".to_string()];
        let mut c = ArgCursor::new(&args);
        assert_eq!(c.next(), Some("--bitrate"));
        assert!(c.require_parsed::<u32>("--bitrate").is_err());
        assert!(c.require_value("--out").is_err());
    }
}
