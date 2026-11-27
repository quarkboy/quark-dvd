//! JSON IPC bridge for `quark-studio` (Tauri v2 desktop frontend).
//!
//! Organized by Studio feature (`disc`, `assets`, `menus`, `nav_graph`, `vm`, `encoder`,
//! `import`, `fs_browser`, `debug_navigation`, `subpicture_prep`, `dispatch`, etc.) so the
//! Tauri v2 `src-tauri` shell stays a thin wrapper around tested Rust core logic.

pub mod assets;
mod build_job;
mod build_record;
mod chapter_preview;
mod chapter_times;
mod debug_navigation;
pub mod disc;
pub mod dispatch;
pub mod encoder;
pub mod error;
pub mod fs_browser;
pub mod import;
pub mod menus;
pub mod nav_graph;
mod overlay;
mod scene_art;
mod source_debug;
mod subpicture_prep;
mod track_preflight;
pub mod util;
pub mod vm;

pub use quark_mpeg2::filters::FilterConfig as StudioFilterConfig;
pub use quark_project::DEFAULT_PGC_CLUT;

pub use assets::{
    decode_mpeg2_preview_data_url, decode_subtitle_preview_json, probe_asset_json,
    read_file_data_url, scan_asset_folder_json, snap_chapters_json,
};
pub use disc::{
    build_project_json, inspect_disc_json, list_verify_rules_json, plan_layer_break_json,
    verify_disc_json,
};
pub use dispatch::{StudioState, dispatch, list_commands};
pub use encoder::{
    StudioEncodeRequest, detect_encoder_tools_json, encode_mpeg2_video_json,
    extract_line21_cc_json, get_quant_matrix_presets_json, inject_line21_cc_json,
};
pub use error::{BridgeError, BridgeErrorKind};
pub use fs_browser::{
    clean_display_path, default_user_dir, get_default_paths_json, list_dir_entries_json,
    list_templates_json, load_project_resolved, load_text_file, save_text_file,
};
pub use import::import_disc_to_project_json;
pub use menus::{decode_disc_menu_preview_data_url, extract_menus_json};
pub use nav_graph::extract_nav_graph_json;
pub use vm::{StudioVmSession, compile_script_json};
