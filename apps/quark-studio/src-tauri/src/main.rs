//! Thin Tauri v2 desktop shell delegating all IPC commands to `quark-studio-bridge`.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::Path;
use std::sync::Mutex;

use quark_studio_bridge::{
    AuthoringBuildSpec, AuthoringButton, StudioEncodeRequest, StudioFilterConfig, StudioVmSession,
    build_authoring_disc_json, build_project_json, compile_script_json,
    decode_disc_menu_preview_data_url, decode_mpeg2_preview_data_url, decode_subtitle_preview_json,
    detect_encoder_tools_json, encode_mpeg2_video_json, extract_line21_cc_json, extract_menus_json,
    extract_nav_graph_json, get_quant_matrix_presets_json, inject_line21_cc_json,
    inspect_disc_json, list_dir_entries_json, load_text_file, plan_layer_break_json,
    probe_asset_json, read_file_data_url, save_text_file, scan_asset_folder_json,
    snap_chapters_json, verify_disc_json,
};
use tauri::State;

struct AppState {
    vm: Mutex<Option<StudioVmSession>>,
}

#[tauri::command]
fn verify_disc(path: String) -> String {
    verify_disc_json(Path::new(&path))
}

#[tauri::command]
fn inspect_disc(path: String) -> Result<String, String> {
    inspect_disc_json(Path::new(&path))
}

#[tauri::command]
fn probe_asset(path: String) -> Result<String, String> {
    probe_asset_json(Path::new(&path))
}

#[tauri::command]
fn compile_dvd_script(source: String, domain: String) -> Result<String, String> {
    compile_script_json(&source, &domain)
}

#[tauri::command]
fn vm_boot(path: String, state: State<'_, AppState>) -> Result<String, String> {
    let session = StudioVmSession::load_and_boot(Path::new(&path))?;
    let snap = session.snapshot_json();
    *state.vm.lock().map_err(|e| e.to_string())? = Some(session);
    Ok(snap)
}

#[tauri::command]
fn vm_press_dir(dir: String, state: State<'_, AppState>) -> Result<String, String> {
    let mut guard = state.vm.lock().map_err(|e| e.to_string())?;
    let session = guard
        .as_mut()
        .ok_or_else(|| "no active VM session (boot a disc first)".to_string())?;
    session.press_dir(&dir)
}

#[tauri::command]
fn vm_activate(state: State<'_, AppState>) -> Result<String, String> {
    let mut guard = state.vm.lock().map_err(|e| e.to_string())?;
    let session = guard
        .as_mut()
        .ok_or_else(|| "no active VM session".to_string())?;
    session.activate()
}

#[tauri::command]
fn vm_finish_title(state: State<'_, AppState>) -> Result<String, String> {
    let mut guard = state.vm.lock().map_err(|e| e.to_string())?;
    let session = guard
        .as_mut()
        .ok_or_else(|| "no active VM session".to_string())?;
    session.finish_title()
}

#[tauri::command]
fn save_project_file(path: String, content: String) -> Result<(), String> {
    save_text_file(Path::new(&path), &content)
}

#[tauri::command]
fn load_project_file(path: String) -> Result<String, String> {
    load_text_file(Path::new(&path))
}

#[tauri::command]
fn list_dir_entries(path: String) -> Result<String, String> {
    list_dir_entries_json(Path::new(&path))
}

#[tauri::command]
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn build_disc(
    volume_id: String,
    standard: String,
    output_dir: String,
    iso_path: Option<String>,
    video_path: Option<String>,
    audio_path: Option<String>,
    subp_path: Option<String>,
    menu_video_path: Option<String>,
    buttons: Vec<(u16, u16, u16, u16, u8, u8, u8, u8, u8, String)>,
) -> Result<String, String> {
    let spec = AuthoringBuildSpec {
        volume_id,
        standard,
        output_dir,
        iso_path,
        video_path,
        audio_path,
        subp_path,
        menu_video_path,
        buttons: buttons
            .into_iter()
            .map(
                |(x1, y1, x2, y2, scheme, up, down, left, right, command)| AuthoringButton {
                    x1,
                    y1,
                    x2,
                    y2,
                    scheme,
                    up,
                    down,
                    left,
                    right,
                    command,
                },
            )
            .collect(),
    };
    build_authoring_disc_json(&spec)
}

#[tauri::command]
fn extract_nav_graph(path: String) -> Result<String, String> {
    extract_nav_graph_json(Path::new(&path))
}

#[tauri::command]
fn extract_menus(path: String) -> Result<String, String> {
    extract_menus_json(Path::new(&path))
}

#[tauri::command]
fn read_image_data_url(path: String) -> Result<String, String> {
    read_file_data_url(Path::new(&path))
}

#[tauri::command]
fn scan_asset_folder(path: String) -> Result<String, String> {
    scan_asset_folder_json(Path::new(&path))
}

#[tauri::command]
fn build_project(project_json: String) -> Result<String, String> {
    build_project_json(&project_json)
}

#[tauri::command]
fn decode_mpeg2_preview(path: String, iframe_index: usize) -> Result<String, String> {
    decode_mpeg2_preview_data_url(Path::new(&path), iframe_index)
}

#[tauri::command]
fn decode_disc_menu_preview(
    disc_path: String,
    vts_nr: u16,
    vob_id: u16,
    cell_id: u8,
) -> Result<String, String> {
    decode_disc_menu_preview_data_url(Path::new(&disc_path), vts_nr, vob_id, cell_id)
}

#[tauri::command]
fn decode_subtitle_preview(
    sub_path: String,
    event_index: usize,
    clut: Vec<u32>,
) -> Result<String, String> {
    let mut arr = quark_studio_bridge::DEFAULT_PGC_CLUT;
    for (i, v) in clut.into_iter().take(16).enumerate() {
        arr[i] = v;
    }
    decode_subtitle_preview_json(Path::new(&sub_path), event_index, &arr)
}

#[tauri::command]
fn snap_chapters(
    video_path: String,
    celltimes_text: String,
    standard: String,
) -> Result<String, String> {
    snap_chapters_json(Path::new(&video_path), &celltimes_text, &standard)
}

#[tauri::command]
fn plan_layer_break(disc_path: String) -> Result<String, String> {
    plan_layer_break_json(Path::new(&disc_path))
}

#[tauri::command]
fn get_quant_matrix_presets() -> String {
    get_quant_matrix_presets_json()
}

#[tauri::command]
fn detect_encoder_tools(custom_ffmpeg: Option<String>, custom_vspipe: Option<String>) -> String {
    detect_encoder_tools_json(custom_ffmpeg.as_deref(), custom_vspipe.as_deref())
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn encode_mpeg2_video(
    input_path: String,
    output_path: String,
    standard: String,
    aspect: String,
    target_bitrate_kbps: u32,
    max_bitrate_kbps: u32,
    gop_size: usize,
    b_frames: usize,
    closed_gop: bool,
    tune: String,
    interlace: String,
    matrix: String,
    custom_intra_matrix: Option<Vec<u8>>,
    custom_non_intra_matrix: Option<Vec<u8>>,
    aq_strength: f32,
    two_pass: bool,
    trellis: bool,
    intra_vlc: String,
    adaptive_b_frames: bool,
    adaptive_matrix: bool,
    intra_dc_precision: u8,
    scene_change_threshold: f32,
    search_range: i32,
    chapter_frames: Vec<usize>,
    zones: Vec<(usize, usize, f32)>,
    profile: bool,
    scale_mode: String,
    bt709_to_bt601: bool,
    ffmpeg_path: Option<String>,
    vspipe_path: Option<String>,
    scc_path: Option<String>,
    stab_enabled: bool,
    stab_max_shift: i32,
    despot_enabled: bool,
    despot_threshold: u8,
    degrain_enabled: bool,
    degrain_th_sad: u32,
    sharpen_strength: f32,
    sharpen_overshoot: u8,
    deband_enabled: bool,
    deband_threshold: u8,
    deband_range: usize,
    deband_grain: u8,
    brightness: i32,
    contrast: f32,
    gamma: f32,
    saturation: f32,
    broadcast_limiter: bool,
    chroma_shift_x: i32,
    chroma_shift_y: i32,
) -> Result<String, String> {
    let req = StudioEncodeRequest {
        input_path,
        output_path,
        standard,
        aspect,
        target_bitrate_kbps,
        max_bitrate_kbps,
        gop_size,
        b_frames,
        closed_gop,
        tune,
        interlace,
        matrix,
        custom_intra_matrix,
        custom_non_intra_matrix,
        aq_strength,
        two_pass,
        trellis,
        intra_vlc,
        adaptive_b_frames,
        adaptive_matrix,
        intra_dc_precision,
        scene_change_threshold,
        search_range,
        chapter_frames,
        zones,
        profile,
        scale_mode,
        bt709_to_bt601,
        ffmpeg_path,
        vspipe_path,
        scc_path,
        filters: StudioFilterConfig {
            stab_enabled,
            stab_max_shift,
            despot_enabled,
            despot_threshold,
            degrain_enabled,
            degrain_th_sad,
            sharpen_strength,
            sharpen_overshoot,
            deband_enabled,
            deband_threshold,
            deband_range,
            deband_grain,
            brightness,
            contrast,
            gamma,
            saturation,
            broadcast_limiter,
            chroma_shift_x,
            chroma_shift_y,
        },
    };
    tauri::async_runtime::spawn_blocking(move || encode_mpeg2_video_json(&req))
        .await
        .map_err(|e| format!("encoder worker task failed: {e}"))?
}

#[tauri::command]
async fn inject_line21_cc(
    m2v_path: String,
    scc_path: String,
    output_path: String,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        inject_line21_cc_json(
            Path::new(&m2v_path),
            Path::new(&scc_path),
            Path::new(&output_path),
        )
    })
    .await
    .map_err(|e| format!("CC inject worker failed: {e}"))?
}

#[tauri::command]
async fn extract_line21_cc(m2v_path: String, output_scc_path: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        extract_line21_cc_json(Path::new(&m2v_path), Path::new(&output_scc_path))
    })
    .await
    .map_err(|e| format!("CC extract worker failed: {e}"))?
}

fn main() {
    tauri::Builder::default()
        .manage(AppState {
            vm: Mutex::new(None),
        })
        .invoke_handler(tauri::generate_handler![
            verify_disc,
            inspect_disc,
            probe_asset,
            compile_dvd_script,
            vm_boot,
            vm_press_dir,
            vm_activate,
            vm_finish_title,
            save_project_file,
            load_project_file,
            list_dir_entries,
            build_disc,
            build_project,
            extract_nav_graph,
            extract_menus,
            read_image_data_url,
            scan_asset_folder,
            decode_mpeg2_preview,
            decode_disc_menu_preview,
            decode_subtitle_preview,
            snap_chapters,
            plan_layer_break,
            get_quant_matrix_presets,
            detect_encoder_tools,
            encode_mpeg2_video,
            inject_line21_cc,
            extract_line21_cc
        ])
        .run(tauri::generate_context!())
        .expect("error while running Quark DVD Studio");
}
