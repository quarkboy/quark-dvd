//! Minimal zero-dependency JSON parser, writer, and serialization traits.

pub mod parser;
pub mod traits;
pub mod writer;

pub use parser::{JsonValue, MAX_JSON_DEPTH, json_escape, parse_json};
pub use traits::{FromJson, ToJson, to_json_pretty, to_json_string};
pub use writer::{ArrayWriter, Fixed, JsonWriter, ObjectWriter};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parser_enforces_depth_limit() {
        let deep = "[".repeat(MAX_JSON_DEPTH + 2) + &"]".repeat(MAX_JSON_DEPTH + 2);
        let err = parse_json(&deep).unwrap_err();
        assert!(err.contains("depth"), "unexpected error: {err}");
    }

    #[test]
    fn parser_decodes_escapes_and_surrogate_pairs() {
        let v = parse_json(r#""a\bb\fc\nd\re\tf\uD83D\uDE00""#).unwrap();
        assert_eq!(v.as_str(), Some("a\u{0008}b\u{000C}c\nd\re\tf\u{1F600}"));
    }

    #[test]
    fn parser_rejects_unescaped_control_and_bad_escape() {
        assert!(parse_json("\"a\nb\"").is_err());
        assert!(parse_json(r#""\x""#).is_err());
        assert!(parse_json(r#""\uD83D""#).is_err());
    }

    #[test]
    fn writer_handles_objects_arrays_fixed_and_non_finite() {
        let mut w = JsonWriter::new();
        w.object(|o| {
            o.field("name", "Quark \"DVD\"");
            o.field("ok", true);
            o.field("count", 42u32);
            o.field("rate", Fixed(1.854, 2));
            o.field("nan", f64::NAN);
            o.field("inf", Fixed(f64::INFINITY, 2));
            o.field("opt_some", Some("hi"));
            o.field("opt_none", None::<&str>);
            o.field("items", &[1u8, 2, 3][..]);
        });
        let s = w.finish();
        assert_eq!(
            s,
            r#"{"name":"Quark \"DVD\"","ok":true,"count":42,"rate":1.85,"nan":null,"inf":null,"opt_some":"hi","opt_none":null,"items":[1,2,3]}"#
        );
        let parsed = parse_json(&s).unwrap();
        assert_eq!(parsed.get_str("name"), Some("Quark \"DVD\""));
        assert_eq!(parsed.get_u64("count"), Some(42));
        assert_eq!(parsed.get("nan"), Some(&JsonValue::Null));
    }

    #[test]
    fn writer_pretty_formats_cleanly_and_roundtrips() {
        let mut w = JsonWriter::new_pretty(2);
        w.object(|o| {
            o.field("a", 1u32);
            o.field_array("b", |a| {
                a.elem("x");
                a.elem("y");
            });
        });
        let s = w.finish();
        assert!(s.contains('\n'));
        let parsed = parse_json(&s).unwrap();
        assert_eq!(parsed.get_u64("a"), Some(1));
        assert_eq!(parsed.get_array("b").map(<[JsonValue]>::len), Some(2));
    }
}
