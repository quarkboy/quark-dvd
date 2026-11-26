//! `ToJson` and `FromJson` serialization traits and standard implementations.

use crate::parser::JsonValue;
use crate::writer::{Fixed, JsonWriter};

/// Types that can serialize themselves into a `JsonWriter`.
pub trait ToJson {
    fn write_json(&self, w: &mut JsonWriter);
}

/// Types that can deserialize themselves from a parsed `JsonValue`.
pub trait FromJson: Sized {
    fn from_json(v: &JsonValue) -> Result<Self, String>;
}

/// Serializes any `ToJson` value into a compact JSON string.
pub fn to_json_string<T: ToJson + ?Sized>(v: &T) -> String {
    let mut w = JsonWriter::new();
    v.write_json(&mut w);
    w.finish()
}

/// Serializes any `ToJson` value into a 2-space pretty-printed JSON string.
pub fn to_json_pretty<T: ToJson + ?Sized>(v: &T) -> String {
    let mut w = JsonWriter::new_pretty(2);
    v.write_json(&mut w);
    w.finish()
}

impl<T: ToJson + ?Sized> ToJson for &T {
    fn write_json(&self, w: &mut JsonWriter) {
        (*self).write_json(w);
    }
}

impl ToJson for bool {
    fn write_json(&self, w: &mut JsonWriter) {
        w.bool(*self);
    }
}

impl ToJson for u8 {
    fn write_json(&self, w: &mut JsonWriter) {
        w.u64(u64::from(*self));
    }
}

impl ToJson for u16 {
    fn write_json(&self, w: &mut JsonWriter) {
        w.u64(u64::from(*self));
    }
}

impl ToJson for u32 {
    fn write_json(&self, w: &mut JsonWriter) {
        w.u64(u64::from(*self));
    }
}

impl ToJson for u64 {
    fn write_json(&self, w: &mut JsonWriter) {
        w.u64(*self);
    }
}

impl ToJson for usize {
    fn write_json(&self, w: &mut JsonWriter) {
        w.u64(*self as u64);
    }
}

impl ToJson for i8 {
    fn write_json(&self, w: &mut JsonWriter) {
        w.i64(i64::from(*self));
    }
}

impl ToJson for i16 {
    fn write_json(&self, w: &mut JsonWriter) {
        w.i64(i64::from(*self));
    }
}

impl ToJson for i32 {
    fn write_json(&self, w: &mut JsonWriter) {
        w.i64(i64::from(*self));
    }
}

impl ToJson for i64 {
    fn write_json(&self, w: &mut JsonWriter) {
        w.i64(*self);
    }
}

impl ToJson for isize {
    fn write_json(&self, w: &mut JsonWriter) {
        w.i64(*self as i64);
    }
}

impl ToJson for f32 {
    fn write_json(&self, w: &mut JsonWriter) {
        w.f64(f64::from(*self));
    }
}

impl ToJson for f64 {
    fn write_json(&self, w: &mut JsonWriter) {
        w.f64(*self);
    }
}

impl ToJson for Fixed {
    fn write_json(&self, w: &mut JsonWriter) {
        w.fixed(self.0, self.1);
    }
}

impl ToJson for str {
    fn write_json(&self, w: &mut JsonWriter) {
        w.str(self);
    }
}

impl ToJson for String {
    fn write_json(&self, w: &mut JsonWriter) {
        w.str(self);
    }
}

impl<T: ToJson> ToJson for Option<T> {
    fn write_json(&self, w: &mut JsonWriter) {
        match self {
            Some(v) => v.write_json(w),
            None => w.null(),
        }
    }
}

impl<T: ToJson> ToJson for [T] {
    fn write_json(&self, w: &mut JsonWriter) {
        w.array(|a| {
            for item in self {
                a.elem(item);
            }
        });
    }
}

impl<T: ToJson> ToJson for Vec<T> {
    fn write_json(&self, w: &mut JsonWriter) {
        self.as_slice().write_json(w);
    }
}

impl ToJson for JsonValue {
    fn write_json(&self, w: &mut JsonWriter) {
        match self {
            Self::Null => w.null(),
            Self::Bool(b) => w.bool(*b),
            Self::Number(n) => w.f64(*n),
            Self::String(s) => w.str(s),
            Self::Array(arr) => w.array(|a| {
                for item in arr {
                    a.elem(item);
                }
            }),
            Self::Object(map) => w.object(|o| {
                for (k, v) in map {
                    o.field(k, v);
                }
            }),
        }
    }
}
