//! Streaming zero-dependency JSON writer (compact or pretty-printed).

use std::fmt::Write as _;

use crate::parser::write_escaped_str;
use crate::traits::ToJson;

/// Formats an `f64` with a fixed number of decimal places (emitting `null` if non-finite).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fixed(pub f64, pub usize);

/// Compact or pretty-printed JSON writer backed by a single `String` buffer.
#[derive(Debug, Default, Clone)]
pub struct JsonWriter {
    buf: String,
    indent_step: usize,
    depth: usize,
}

impl JsonWriter {
    pub fn new() -> Self {
        Self {
            buf: String::with_capacity(256),
            indent_step: 0,
            depth: 0,
        }
    }

    pub fn new_pretty(indent_step: usize) -> Self {
        Self {
            buf: String::with_capacity(512),
            indent_step,
            depth: 0,
        }
    }

    pub fn with_capacity(cap: usize) -> Self {
        Self {
            buf: String::with_capacity(cap),
            indent_step: 0,
            depth: 0,
        }
    }

    pub fn finish(self) -> String {
        self.buf
    }

    pub fn as_str(&self) -> &str {
        &self.buf
    }

    pub fn null(&mut self) {
        self.buf.push_str("null");
    }

    pub fn bool(&mut self, v: bool) {
        self.buf.push_str(if v { "true" } else { "false" });
    }

    pub fn i64(&mut self, v: i64) {
        let _ = write!(self.buf, "{v}");
    }

    pub fn u64(&mut self, v: u64) {
        let _ = write!(self.buf, "{v}");
    }

    pub fn f64(&mut self, v: f64) {
        if v.is_finite() {
            let _ = write!(self.buf, "{v}");
        } else {
            self.buf.push_str("null");
        }
    }

    pub fn fixed(&mut self, v: f64, decimals: usize) {
        if v.is_finite() {
            let _ = write!(self.buf, "{v:.decimals$}");
        } else {
            self.buf.push_str("null");
        }
    }

    pub fn str(&mut self, s: &str) {
        self.buf.push('"');
        write_escaped_str(&mut self.buf, s);
        self.buf.push('"');
    }

    /// Writes raw already-valid JSON directly into the output buffer.
    pub fn raw(&mut self, raw_json: &str) {
        self.buf.push_str(raw_json);
    }

    pub fn value<T: ToJson + ?Sized>(&mut self, v: &T) {
        v.write_json(self);
    }

    pub fn object(&mut self, f: impl FnOnce(&mut ObjectWriter<'_>)) {
        self.buf.push('{');
        self.depth += 1;
        let mut ow = ObjectWriter {
            w: self,
            first: true,
        };
        f(&mut ow);
        let had_entries = !ow.first;
        self.depth -= 1;
        if had_entries && self.indent_step > 0 {
            self.newline_indent();
        }
        self.buf.push('}');
    }

    pub fn array(&mut self, f: impl FnOnce(&mut ArrayWriter<'_>)) {
        self.buf.push('[');
        self.depth += 1;
        let mut aw = ArrayWriter {
            w: self,
            first: true,
        };
        f(&mut aw);
        let had_entries = !aw.first;
        self.depth -= 1;
        if had_entries && self.indent_step > 0 {
            self.newline_indent();
        }
        self.buf.push(']');
    }

    fn newline_indent(&mut self) {
        self.buf.push('\n');
        let spaces = self.depth * self.indent_step;
        for _ in 0..spaces {
            self.buf.push(' ');
        }
    }
}

/// Scoped writer for JSON object key-value pairs.
#[derive(Debug)]
pub struct ObjectWriter<'a> {
    w: &'a mut JsonWriter,
    first: bool,
}

impl ObjectWriter<'_> {
    fn begin_key(&mut self, key: &str) {
        if !self.first {
            self.w.buf.push(',');
        }
        self.first = false;
        if self.w.indent_step > 0 {
            self.w.newline_indent();
        }
        self.w.str(key);
        self.w.buf.push(':');
        if self.w.indent_step > 0 {
            self.w.buf.push(' ');
        }
    }

    pub fn field<T: ToJson>(&mut self, key: &str, value: T) {
        self.begin_key(key);
        value.write_json(self.w);
    }

    pub fn field_raw(&mut self, key: &str, raw_json: &str) {
        self.begin_key(key);
        self.w.raw(raw_json);
    }

    pub fn field_object(&mut self, key: &str, f: impl FnOnce(&mut ObjectWriter<'_>)) {
        self.begin_key(key);
        self.w.object(f);
    }

    pub fn field_array(&mut self, key: &str, f: impl FnOnce(&mut ArrayWriter<'_>)) {
        self.begin_key(key);
        self.w.array(f);
    }
}

/// Scoped writer for JSON array elements.
#[derive(Debug)]
pub struct ArrayWriter<'a> {
    w: &'a mut JsonWriter,
    first: bool,
}

impl ArrayWriter<'_> {
    fn begin_elem(&mut self) {
        if !self.first {
            self.w.buf.push(',');
        }
        self.first = false;
        if self.w.indent_step > 0 {
            self.w.newline_indent();
        }
    }

    pub fn elem<T: ToJson>(&mut self, value: T) {
        self.begin_elem();
        value.write_json(self.w);
    }

    pub fn elem_object(&mut self, f: impl FnOnce(&mut ObjectWriter<'_>)) {
        self.begin_elem();
        self.w.object(f);
    }

    pub fn elem_array(&mut self, f: impl FnOnce(&mut ArrayWriter<'_>)) {
        self.begin_elem();
        self.w.array(f);
    }
}
