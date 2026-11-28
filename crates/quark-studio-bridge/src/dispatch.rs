//! Table-driven JSON IPC dispatcher for Quark DVD Studio.
//!
//! Allows the Tauri shell to expose a single `bridge(cmd, request_json)` command so adding
//! a new Studio feature only requires one handler entry here—no `src-tauri/src/main.rs` churn.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use quark_json::{FromJson, JsonValue, JsonWriter, parse_json};

use crate::assets::{
    decode_mpeg2_preview_data_url, decode_subtitle_preview_json, probe_asset_json,
    read_file_data_url, scan_asset_folder_json, snap_chapters_json,
};
use crate::disc::{inspect_disc_json, list_verify_rules_json, plan_layer_break_json};
use crate::encoder::{
    StudioEncodeRequest, detect_encoder_tools_json, encode_mpeg2_video_json,
    extract_line21_cc_json, get_quant_matrix_presets_json, inject_line21_cc_json,
};
use crate::error::{BridgeError, BridgeErrorKind};
use crate::fs_browser::{
    get_default_paths_json, list_dir_entries_json, list_templates_json, load_project_resolved,
    save_text_file,
};
use crate::import::import_disc_to_project_json;
use crate::menus::{decode_disc_menu_preview_data_url, extract_menus_json};
use crate::nav_graph::extract_nav_graph_json;
use crate::vm::{StudioVmSession, compile_script_json};

/// Shared backend state managed by Tauri (or tests).
#[derive(Debug, Default)]
pub struct StudioState {
    source_debug: Mutex<std::collections::BTreeMap<String, crate::source_debug::SourceDebug>>,
    pub vm: Mutex<Option<StudioVmSession>>,
    route: Mutex<Option<(String, StudioVmSession)>>,
    pub templates_dir: Option<PathBuf>,
    builds: crate::build_job::BuildJobs,
    media_cache: Mutex<crate::track_preflight::MediaCache>,
    chapters: Mutex<crate::chapter_preview::ChapterIndex>,
}

impl StudioState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_templates_dir(templates_dir: Option<PathBuf>) -> Self {
        Self {
            templates_dir,
            ..Self::default()
        }
    }
}

type Handler = fn(&JsonValue, &StudioState) -> Result<String, BridgeError>;

const COMMANDS: &[(&str, Handler)] = &[
    ("prepare_subpictures", |req, _| {
        crate::subpicture_prep::prepare(req).map_err(BridgeError::from)
    }),
    ("read_subpicture_source", |req, _| {
        crate::subpicture_prep::read_source(req).map_err(BridgeError::from)
    }),
    ("title_overlay_proof", |req, _| {
        crate::overlay::title_proof(req).map_err(BridgeError::from)
    }),
    ("menu_overlay_proof", |req, _| {
        crate::overlay::proof(req).map_err(BridgeError::from)
    }),
    ("verify_disc", |req, _| {
        Ok(crate::disc::verify_disc_json_mode(
            Path::new(req_str(req, "path")?),
            req.get_bool("deep").unwrap_or(false),
        ))
    }),
    ("list_verify_rules", |_, _| Ok(list_verify_rules_json())),
    ("export_ddp", |req, _| {
        let mds = req
            .get_str("mdsPath")
            .filter(|s| !s.trim().is_empty())
            .map(Path::new);
        crate::disc::export_ddp_json(
            Path::new(req_str(req, "isoPath")?),
            Path::new(req_str(req, "outputDir")?),
            req.get_str("volumeId").unwrap_or("QUARK_DVD"),
            req.get_str("trackPath").unwrap_or("otp"),
            req.get_u64("layer0Sectors").unwrap_or(0) as u32,
            mds,
        )
        .map_err(BridgeError::from)
    }),
    ("mux_angles", |req, _| {
        let paths: Vec<PathBuf> = req
            .get_array("anglePaths")
            .ok_or_else(|| BridgeError::invalid("missing anglePaths array"))?
            .iter()
            .filter_map(|v| v.as_str().map(PathBuf::from))
            .collect();
        crate::disc::mux_angles_json(&paths, Path::new(req_str(req, "outputPath")?))
            .map_err(BridgeError::from)
    }),
    ("inject_bov", |req, _| {
        let rect = (
            req.get_u64("x1").unwrap_or(100) as u16,
            req.get_u64("y1").unwrap_or(100) as u16,
            req.get_u64("x2").unwrap_or(300) as u16,
            req.get_u64("y2").unwrap_or(160) as u16,
        );
        crate::disc::inject_bov_json(
            Path::new(req_str(req, "inputPath")?),
            Path::new(req_str(req, "outputPath")?),
            req.get_u64("startPtm").unwrap_or(45_000) as u32,
            req.get_u64("selectEndPtm").map(|v| v as u32),
            req.get_u64("endPtm").unwrap_or(450_000) as u32,
            rect,
            req.get_str("command").unwrap_or("call_ss_vtsm(3, 1);"),
        )
        .map_err(BridgeError::from)
    }),
    ("prepare_lpcm", |req, _| {
        crate::disc::prepare_lpcm_wav_json(
            Path::new(req_str(req, "inputPath")?),
            Path::new(req_str(req, "outputPath")?),
        )
        .map_err(BridgeError::from)
    }),
    ("inspect_disc", |req, _| {
        inspect_disc_json(Path::new(req_str(req, "path")?)).map_err(BridgeError::from)
    }),
    ("probe_asset", |req, _| {
        probe_asset_json(Path::new(req_str(req, "path")?)).map_err(BridgeError::from)
    }),
    ("check_title_asset", |req, _| {
        crate::assets::check_title_asset(
            Path::new(req_str(req, "path")?),
            req_str(req, "standard")?,
            req.get_bool("complete").unwrap_or(true),
        )
        .map_err(BridgeError::from)
    }),
    ("compile_dvd_script", |req, _| {
        compile_script_json(req_str(req, "source")?, req_str(req, "domain")?)
            .map_err(BridgeError::from)
    }),
    ("inspect_qvm", |req, _| {
        crate::vm::script_report(
            req_str(req, "source")?,
            req_str(req, "domain")?,
            req.get_bool("button").unwrap_or(false),
            true,
        )
        .map_err(BridgeError::from)
    }),
    ("navigation_starts", |req, _| {
        let bytes =
            std::fs::read(req_str(req, "path")?).map_err(|e| BridgeError::io(e.to_string()))?;
        let layout = quark_ifo::pgc_layout::PgcLayout::parse(&bytes)
            .map_err(|e| BridgeError::invalid(e.to_string()))?;
        let programs = layout
            .pgc
            .program_map
            .iter()
            .map(|cell| {
                cell.checked_sub(1)
                    .and_then(|i| layout.cell_start_gops.get(usize::from(i)))
                    .copied()
                    .ok_or_else(|| BridgeError::invalid("Program references a missing cell"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut w = JsonWriter::new();
        w.object(|o| {
            o.field("cells", layout.cell_start_gops.as_slice());
            o.field("programs", programs.as_slice());
        });
        Ok(w.finish())
    }),
    ("test_title_end", |req, _| {
        let number = |name| {
            req.get_u64(name)
                .and_then(|n| u8::try_from(n).ok())
                .filter(|&n| n != 0)
                .ok_or_else(|| BridgeError::invalid(format!("Invalid {name}")))
        };
        StudioVmSession::test_title_end(
            Path::new(req_str(req, "path")?),
            number("vts")?,
            number("title")?,
        )
        .map_err(BridgeError::from)
    }),
    ("test_built_button", |req, _| {
        let number = |name| {
            req.get_u64(name)
                .ok_or_else(|| BridgeError::invalid(format!("Missing {name}")))
        };
        let vts = u8::try_from(number("vts")?).map_err(|_| BridgeError::invalid("Invalid VTS"))?;
        let pgc =
            u16::try_from(number("pgcn")?).map_err(|_| BridgeError::invalid("Invalid PGC"))?;
        let id =
            u8::try_from(number("button")?).map_err(|_| BridgeError::invalid("Invalid button"))?;
        StudioVmSession::test_button(Path::new(req_str(req, "path")?), vts, pgc, id)
            .map_err(BridgeError::from)
    }),
    ("debug_qvm", |req, state| {
        let id = req_str(req, "session")?;
        let action = req_str(req, "action")?;
        let mut guard = state
            .source_debug
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if action == "close" {
            guard.remove(id);
            return Ok("{}".into());
        }
        if action == "highlight" {
            let project = quark_project::QuarkProject::from_json_str(req_str(req, "projectJson")?)?;
            let position = req
                .get_u64("playerPosition")
                .ok_or_else(|| BridgeError::invalid("Missing player position"))?;
            let run = state
                .vm
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .as_ref()
                .ok_or_else(|| BridgeError::invalid("Boot the disc in VM Debugger first."))?
                .step_into_highlight(project, position)?;
            let snapshot = run.ready();
            guard.insert(id.to_owned(), run);
            return Ok(snapshot);
        }
        if action == "start" {
            let regs = if req.get_bool("fromPlayer") == Some(true) {
                state
                    .vm
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .as_ref()
                    .ok_or_else(|| BridgeError::invalid("Boot the disc in VM Debugger first."))?
                    .registers()
            } else {
                quark_vm::registers::Registers::default()
            };
            let mut run = crate::source_debug::SourceDebug::start(
                req_str(req, "source")?,
                req_str(req, "domain")?,
                req.get_bool("button").unwrap_or(false),
                regs,
                req.get("initial")
                    .ok_or_else(|| BridgeError::invalid("Missing initial registers"))?,
            )?;
            if let Some(project) = req.get_str("projectJson") {
                run.follow(
                    quark_project::QuarkProject::from_json_str(project)?,
                    req_str(req, "scriptKey")?,
                    req_str(req, "source")?,
                    req.get("initial")
                        .ok_or_else(|| BridgeError::invalid("Missing initial registers"))?,
                    req.get_bool("fromPlayer") != Some(true),
                )?;
            }
            let snapshot = run.ready();
            guard.insert(id.to_owned(), run);
            return Ok(snapshot);
        }
        let run = guard
            .get_mut(id)
            .ok_or_else(|| BridgeError::invalid("Debug session ended. Restart the script."))?;
        if req
            .get_u64("revision")
            .is_some_and(|n| n != run.revision as u64)
        {
            return Err(BridgeError::invalid(
                "Debugger position changed. Refresh the session.",
            ));
        }
        let expected = req
            .get_u64("steps")
            .and_then(|v| usize::try_from(v).ok())
            .ok_or_else(|| BridgeError::invalid("Missing instruction count"))?;
        if action == "finishCell" {
            return Ok(run.finish_cell(expected)?);
        }
        if action == "activate" {
            let n = req
                .get_u64("button")
                .and_then(|n| u8::try_from(n).ok())
                .ok_or_else(|| BridgeError::invalid("Invalid menu button"))?;
            return Ok(run.activate(n, expected)?);
        }
        let single = match action {
            "step" => true,
            "continue" => false,
            _ => return Err(BridgeError::invalid("Unknown debugger action")),
        };
        let points = req
            .get("breakpoints")
            .and_then(JsonValue::as_array)
            .ok_or_else(|| BridgeError::invalid("Missing breakpoints"))?
            .iter()
            .map(|p| {
                p.as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or_else(|| BridgeError::invalid("Invalid breakpoint"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        if let Some(map) = req.get("scriptBreakpoints").and_then(JsonValue::as_object) {
            let mut scoped = std::collections::BTreeMap::new();
            for (key, lines) in map {
                let lines = lines
                    .as_array()
                    .ok_or_else(|| BridgeError::invalid("Invalid breakpoint list"))?
                    .iter()
                    .map(|l| {
                        l.as_u64()
                            .and_then(|n| usize::try_from(n).ok())
                            .ok_or_else(|| BridgeError::invalid("Invalid source line"))
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                scoped.insert(key.clone(), lines);
            }
            return Ok(run.run(single, &points, &scoped, expected)?);
        }
        run.advance(single, &points, expected)
            .map_err(BridgeError::from)
    }),
    ("route_close", |req, state| {
        let id = req_str(req, "session")?;
        let mut guard = state
            .route
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.as_ref().is_some_and(|(owner, _)| owner == id) {
            *guard = None;
        }
        Ok("{}".into())
    }),
    ("route_step", |req, state| {
        let id = req_str(req, "session")?;
        let action = req_str(req, "action")?;
        let mut guard = state
            .route
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if action == "boot" {
            let session = StudioVmSession::load_and_boot(Path::new(req_str(req, "path")?))?;
            let snapshot = session.snapshot_json();
            *guard = Some((id.to_owned(), session));
            return Ok(snapshot);
        }
        let session = guard
            .as_mut()
            .filter(|(owner, _)| owner == id)
            .ok_or_else(|| {
                BridgeError::invalid("This route session has ended. Start again at First play.")
            })?;
        session.1.route_action(action).map_err(BridgeError::from)
    }),
    ("vm_boot", |req, state| {
        let session = StudioVmSession::load_and_boot(Path::new(req_str(req, "path")?))
            .map_err(BridgeError::from)?;
        let snap = session.snapshot_json();
        *state
            .vm
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(session);
        Ok(snap)
    }),
    ("vm_press_dir", |req, state| {
        let mut guard = state
            .vm
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let session = guard
            .as_mut()
            .ok_or_else(|| BridgeError::invalid("no active VM session (boot a disc first)"))?;
        session
            .press_dir(req_str(req, "dir")?)
            .map_err(BridgeError::from)
    }),
    ("vm_activate", |_, state| {
        let mut guard = state
            .vm
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let session = guard
            .as_mut()
            .ok_or_else(|| BridgeError::invalid("no active VM session"))?;
        session.activate().map_err(BridgeError::from)
    }),
    ("vm_advance_menu", |_, state| {
        let mut guard = state
            .vm
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard
            .as_mut()
            .ok_or_else(|| BridgeError::invalid("no active VM session"))?
            .advance_menu()
            .map_err(BridgeError::from)
    }),
    ("vm_finish_title", |_, state| {
        let mut guard = state
            .vm
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let session = guard
            .as_mut()
            .ok_or_else(|| BridgeError::invalid("no active VM session"))?;
        session.finish_title().map_err(BridgeError::from)
    }),
    ("save_project_file", |req, _| {
        save_text_file(Path::new(req_str(req, "path")?), req_str(req, "content")?)
            .map_err(BridgeError::io)?;
        Ok("{\"ok\":true}".to_string())
    }),
    ("load_project_file", |req, _| {
        let content = load_project_resolved(Path::new(req_str(req, "path")?), false)
            .map_err(BridgeError::io)?;
        let mut w = JsonWriter::new();
        w.object(|o| o.field("content", content.as_str()));
        Ok(w.finish())
    }),
    ("list_templates", |_, state| {
        Ok(list_templates_json(state.templates_dir.as_deref()))
    }),
    ("load_template", |req, _| {
        let content = load_project_resolved(Path::new(req_str(req, "path")?), true)
            .map_err(BridgeError::io)?;
        let mut w = JsonWriter::new();
        w.object(|o| o.field("content", content.as_str()));
        Ok(w.finish())
    }),
    ("import_destination", |req, _| {
        Ok(crate::import::destination_info(Path::new(req_str(
            req, "path",
        )?)))
    }),
    ("menu_bank_chapters", |req, _| {
        let jumps = quark_project::bank_chapters::read(Path::new(req_str(req, "path")?))
            .map_err(BridgeError::from)?;
        let mut w = JsonWriter::new();
        w.object(|o| {
            o.field_array("jumps", |a| {
                for j in jumps {
                    a.elem_object(|o| {
                        o.field("group", j.group);
                        o.field("button", j.button);
                        o.field("title", j.title);
                        o.field("part", j.part);
                    });
                }
            });
        });
        Ok(w.finish())
    }),
    ("import_disc", |req, _| {
        import_disc_to_project_json(
            Path::new(req_str(req, "discPath")?),
            Path::new(req_str(req, "targetDir")?),
        )
        .map_err(BridgeError::from)
    }),
    ("list_dir_entries", |req, _| {
        list_dir_entries_json(Path::new(req.get_str("path").unwrap_or(""))).map_err(BridgeError::io)
    }),
    ("find_relink_candidates", |req, _| {
        let values = req
            .get_array("paths")
            .ok_or_else(|| BridgeError::invalid("Missing paths"))?;
        let paths = values
            .iter()
            .map(|v| {
                v.as_str()
                    .ok_or_else(|| BridgeError::invalid("Invalid media path"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        crate::fs_browser::find_relink_candidates(Path::new(req_str(req, "folder")?), &paths)
            .map_err(BridgeError::from)
    }),
    ("get_default_paths", |_, _| Ok(get_default_paths_json())),
    ("inspect_build_outputs", |req, _| {
        Ok(crate::build_record::inspect_outputs(
            Path::new(req_str(req, "folder")?),
            req.get_str("iso").filter(|p| !p.is_empty()).map(Path::new),
        ))
    }),
    ("preflight_project", |req, state| {
        let project = quark_project::QuarkProject::from_json_str(req_str(req, "projectJson")?)
            .map_err(BridgeError::from)?;
        let mut cache = state
            .media_cache
            .lock()
            .map_err(|_| BridgeError::from("Media cache unavailable".to_owned()))?;
        Ok(crate::disc::preflight_project_json(
            &project,
            &mut cache,
            req.get_str("reference").map(Path::new),
            req.get_str("document").map(Path::new),
        ))
    }),
    ("build_status", |_, state| {
        state.builds.status().map_err(BridgeError::from)
    }),
    ("cancel_build", |req, state| {
        state
            .builds
            .cancel(req_str(req, "id")?)
            .map_err(BridgeError::from)
    }),
    ("build_project", |req, state| {
        let json = req_str(req, "projectJson")?;
        let project =
            quark_project::QuarkProject::from_json_str(json).map_err(BridgeError::from)?;
        quark_project::preflight::check_output_paths(
            &project,
            Path::new(project.settings.output_dir.trim()),
            project.iso_target(),
            req.get_str("reference").map(Path::new),
            req.get_str("document").map(Path::new),
        )
        .map_err(BridgeError::from)?;
        state
            .builds
            .run(req.get_str("jobId").unwrap_or("legacy"), |progress| {
                crate::disc::build_parsed_project_json(&project, progress)
            })
            .map_err(BridgeError::from)
    }),
    ("extract_nav_graph", |req, _| {
        extract_nav_graph_json(Path::new(req_str(req, "path")?)).map_err(BridgeError::from)
    }),
    ("extract_menus", |req, _| {
        extract_menus_json(Path::new(req_str(req, "path")?)).map_err(BridgeError::from)
    }),
    ("read_image_data_url", |req, _| {
        let url =
            read_file_data_url(Path::new(req_str(req, "path")?)).map_err(BridgeError::from)?;
        let mut w = JsonWriter::new();
        w.object(|o| o.field("dataUrl", url.as_str()));
        Ok(w.finish())
    }),
    ("scan_asset_folder", |req, _| {
        scan_asset_folder_json(Path::new(req_str(req, "path")?)).map_err(BridgeError::from)
    }),
    ("write_scene_pages", |req, _| {
        crate::scene_art::write_pages(req).map_err(BridgeError::from)
    }),
    ("decode_chapter_still", |req, state| {
        let path = Path::new(req_str(req, "path")?);
        let idx = req.get_u64("gopIndex").unwrap_or(0) as usize;
        let mut index = state
            .chapters
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let url = index.preview(path, idx).map_err(BridgeError::from)?;
        let mut w = JsonWriter::new();
        w.object(|o| o.field("dataUrl", url.as_str()));
        Ok(w.finish())
    }),
    ("decode_video_frame", |req, state| {
        let path = Path::new(req_str(req, "path")?);
        let frame_idx = req.get_u64("frameIndex").unwrap_or(0) as usize;
        let mut index = state
            .chapters
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        index
            .decode_frame(path, frame_idx)
            .map_err(BridgeError::from)
    }),
    ("read_audio_data_url", |req, _| {
        let url = crate::assets::read_audio_data_url(Path::new(req_str(req, "path")?))
            .map_err(BridgeError::from)?;
        let mut w = JsonWriter::new();
        w.object(|o| o.field("dataUrl", url.as_str()));
        Ok(w.finish())
    }),
    ("decode_mpeg2_preview", |req, _| {
        let idx = req.get_u64("iframeIndex").unwrap_or(0) as usize;
        let url = decode_mpeg2_preview_data_url(Path::new(req_str(req, "path")?), idx)
            .map_err(BridgeError::from)?;
        let mut w = JsonWriter::new();
        w.object(|o| o.field("dataUrl", url.as_str()));
        Ok(w.finish())
    }),
    ("decode_flow_still", |req, _| {
        let number = |key| {
            req.get_u64(key)
                .and_then(|v| u32::try_from(v).ok())
                .ok_or_else(|| BridgeError::invalid("Missing or invalid sector address"))
        };
        let url = crate::menus::disc_flow_still(
            Path::new(req_str(req, "discPath")?),
            req_str(req, "domain")?,
            u16::try_from(number("vts")?).map_err(|_| BridgeError::invalid("Invalid title set"))?,
            number("firstSector")?,
            number("lastSector")?,
        )
        .map_err(BridgeError::from)?;
        let mut w = JsonWriter::new();
        w.object(|o| o.field("dataUrl", url.as_str()));
        Ok(w.finish())
    }),
    ("decode_disc_menu_preview", |req, _| {
        let vts_nr = req.get_u64("vtsNr").unwrap_or(0) as u16;
        let vob_id = req.get_u64("vobId").unwrap_or(1) as u16;
        let cell_id = req.get_u64("cellId").unwrap_or(1) as u8;
        let url = decode_disc_menu_preview_data_url(
            Path::new(req_str(req, "discPath")?),
            vts_nr,
            vob_id,
            cell_id,
        )
        .map_err(BridgeError::from)?;
        let mut w = JsonWriter::new();
        w.object(|o| o.field("dataUrl", url.as_str()));
        Ok(w.finish())
    }),
    ("decode_subtitle_preview", |req, _| {
        let idx = req.get_u64("eventIndex").unwrap_or(0) as usize;
        let mut clut = quark_project::DEFAULT_PGC_CLUT;
        if let Some(arr) = req.get_array("clut") {
            for (i, v) in arr.iter().take(16).enumerate() {
                if let Some(n) = v.as_u64() {
                    clut[i] = n as u32;
                }
            }
        }
        decode_subtitle_preview_json(Path::new(req_str(req, "subPath")?), idx, &clut)
            .map_err(BridgeError::from)
    }),
    ("subtitle_timeline", |req, _| {
        crate::assets::subtitle_timeline_json(Path::new(req_str(req, "subPath")?))
            .map_err(BridgeError::from)
    }),
    ("chapter_timeline", |req, state| {
        state
            .chapters
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .timeline(Path::new(req_str(req, "path")?))
            .map_err(BridgeError::from)
    }),
    ("snap_chapters", |req, state| {
        let path = Path::new(req.get_str("videoPath").unwrap_or(""));
        let input = req.get_str("celltimesText").unwrap_or("");
        if !path.as_os_str().is_empty() {
            return state
                .chapters
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .snap(path, input)
                .map_err(BridgeError::from);
        }
        snap_chapters_json(
            Path::new(req.get_str("videoPath").unwrap_or("")),
            req.get_str("celltimesText").unwrap_or(""),
            req.get_str("standard").unwrap_or("NTSC"),
        )
        .map_err(BridgeError::from)
    }),
    ("plan_layer_break", |req, _| {
        plan_layer_break_json(Path::new(req_str(req, "discPath")?)).map_err(BridgeError::from)
    }),
    ("get_quant_matrix_presets", |_, _| {
        Ok(get_quant_matrix_presets_json())
    }),
    ("detect_encoder_tools", |req, _| {
        Ok(detect_encoder_tools_json(
            req.get_str("customFfmpeg"),
            req.get_str("customVspipe"),
        ))
    }),
    ("encode_audio", |req, _| {
        let input = Path::new(req_str(req, "inputPath")?);
        let output = Path::new(req_str(req, "outputPath")?);
        let bitrate = req
            .get("bitrateKbps")
            .map(|n| {
                n.as_u64()
                    .and_then(|r| u32::try_from(r).ok())
                    .ok_or_else(|| BridgeError::invalid("bitrateKbps must be an unsigned integer"))
            })
            .transpose()?;
        let report = quark_audio::encode(input, output, bitrate).map_err(BridgeError::encode)?;
        let mut json = JsonWriter::new();
        json.object(|o| {
            o.field("outputPath", output.to_string_lossy().as_ref());
            o.field("channels", report.channels);
            o.field("bitrateKbps", report.bitrate_kbps);
            o.field("samples", report.samples);
            o.field("bytes", report.bytes);
        });
        Ok(json.finish())
    }),
    ("encode_mpeg2_video", |req, _| {
        let enc_req = StudioEncodeRequest::from_json(req).map_err(BridgeError::invalid)?;
        encode_mpeg2_video_json(&enc_req).map_err(BridgeError::encode)
    }),
    ("inject_line21_cc", |req, _| {
        inject_line21_cc_json(
            Path::new(req_str(req, "m2vPath")?),
            Path::new(req_str(req, "sccPath")?),
            Path::new(req_str(req, "outputPath")?),
        )
        .map_err(BridgeError::from)
    }),
    ("extract_line21_cc", |req, _| {
        extract_line21_cc_json(
            Path::new(req_str(req, "m2vPath")?),
            Path::new(req_str(req, "outputSccPath")?),
        )
        .map_err(BridgeError::from)
    }),
];

fn req_str<'a>(req: &'a JsonValue, key: &str) -> Result<&'a str, BridgeError> {
    req.get_str(key)
        .ok_or_else(|| BridgeError::invalid(format!("missing required string field `{key}`")))
}

/// Dispatches a named Studio IPC command with a JSON request payload.
pub fn dispatch(cmd: &str, request_json: &str, state: &StudioState) -> Result<String, BridgeError> {
    let payload = if request_json.trim().is_empty() {
        JsonValue::Object(std::collections::BTreeMap::new())
    } else {
        parse_json(request_json).map_err(BridgeError::parse)?
    };
    let (_, handler) = COMMANDS
        .iter()
        .find(|(name, _)| *name == cmd)
        .ok_or_else(|| {
            BridgeError::new(
                BridgeErrorKind::NotFound,
                format!("unknown bridge command `{cmd}`"),
            )
        })?;
    handler(&payload, state)
}

/// Lists all registered bridge command names.
pub fn list_commands() -> Vec<&'static str> {
    COMMANDS.iter().map(|(name, _)| *name).collect()
}
