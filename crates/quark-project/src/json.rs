//! Re-exports the shared zero-dependency JSON parser and writer from `quark-json`.

pub use quark_json::{
    Fixed, FromJson, JsonValue, JsonWriter, MAX_JSON_DEPTH, ToJson, json_escape, parse_json,
    to_json_pretty, to_json_string,
};
