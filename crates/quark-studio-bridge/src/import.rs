//! Imports an existing DVD-Video `.iso`/`.img` or `VIDEO_TS` directory into a self-contained
//! editable `.quark.json` v2 project with demuxed elementary streams in `<target_dir>/assets/`.

use std::fs;
use std::io::Write as _;
use std::path::Path;

use quark_fs::DiscSource;
use quark_json::JsonWriter;
use quark_mux::demux::{StreamedDemuxManifest, StreamingVobDemuxer};
use quark_project::{
    NamedChapter, NamedScript, ProjectAsset, ProjectButton, ProjectMenu, ProjectMeta,
    ProjectSettings, ProjectTitle, QuarkProject, TrackRef,
};
use quark_spec::ifo::PgciUt;
use quark_spec::types::{AspectRatio, VideoStandard};
use quark_spec::vob::Hli;

use crate::fs_browser::clean_display_path;

fn lang_code_str(code: [u8; 2]) -> String {
    if code.iter().all(u8::is_ascii_alphabetic) {
        code.into_iter()
            .map(|c| char::from(c.to_ascii_lowercase()))
            .collect()
    } else {
        String::new()
    }
}

fn rel_to_target(target_dir: &Path, abs: &Path) -> String {
    abs.strip_prefix(target_dir).map_or_else(
        |_| clean_display_path(abs),
        |r| format!("./{}", r.to_string_lossy().replace('\\', "/")),
    )
}

struct ImportedCells {
    timing: Vec<quark_mux::VobuTiming>,
    streams: StreamedDemuxManifest,
    gop_starts: Vec<usize>,
    highlights: Vec<quark_mux::MenuHighlight>,
}

fn demux_cells(
    src: &mut DiscSource,
    vob_names: &[String],
    target_dir: &Path,
    prefix: &str,
    cells: &[quark_spec::pgc::CellPlayback],
    collect_highlights: bool,
) -> Result<ImportedCells, String> {
    let assets_dir = target_dir.join("assets");
    let mut demuxer = StreamingVobDemuxer::new(
        assets_dir.join("video"),
        assets_dir.join("audio"),
        assets_dir.join("subtitles"),
        prefix,
    );
    let mut timing = Vec::new();
    let mut elapsed = 0u64;
    let mut gop_starts = Vec::with_capacity(cells.len());
    let mut highlights = Vec::new();
    for cell in cells {
        if cell.block_type != 0 {
            return Err(format!(
                "Cannot represent angle block in {prefix} as a single editable clip"
            ));
        }
        gop_starts.push(demuxer.gop_count());
        src.read_cell(vob_names, cell.first_sector, cell.last_sector, |sector| {
            if quark_spec::vob::NavPack::is_nav_pack(sector) {
                let nav = quark_spec::vob::NavPack::parse(sector).map_err(std::io::Error::other)?;
                demuxer.set_project_clock(nav.pci.vobu_s_ptm, elapsed);
                timing.push(quark_mux::VobuTiming {
                    gop: demuxer.gop_count(),
                    cell: gop_starts.len() as u8,
                    ticks: nav.pci.vobu_e_ptm.wrapping_sub(nav.pci.vobu_s_ptm),
                });
                elapsed += u64::from(nav.pci.vobu_e_ptm.wrapping_sub(nav.pci.vobu_s_ptm));
                if collect_highlights {
                    highlights.push(quark_mux::MenuHighlight {
                        gop: demuxer.gop_count(),
                        source_ptm: nav.pci.vobu_s_ptm,
                        hli: nav.pci.hli,
                    });
                }
            }
            demuxer.feed_sector(sector)
        })
        .map_err(|e| format!("demux {prefix}: {e}"))?;
    }
    let streams = demuxer
        .finish()
        .map_err(|e| format!("finish demux {prefix}: {e}"))?;
    Ok(ImportedCells {
        timing,
        streams,
        gop_starts,
        highlights,
    })
}

fn hli_to_buttons(hli: &Hli) -> Vec<ProjectButton> {
    hli.button_group(0)
        .iter()
        .enumerate()
        .map(|(idx, b)| {
            let id = u8::try_from(idx + 1).unwrap_or(36);
            ProjectButton {
                id,
                name: format!("btn_{id}"),
                label: format!("Button {id}"),
                x1: b.x_start,
                y1: b.y_start,
                x2: b.x_end,
                y2: b.y_end,
                scheme: b.color_scheme,
                up: b.up,
                down: b.down,
                left: b.left,
                right: b.right,
                auto_action: b.auto_action,
                command: quark_vm::decompile::decompile_to_qvm(&[b.command], None)
                    .trim()
                    .to_owned(),
                image_path: String::new(),
                notes: String::new(),
            }
        })
        .collect()
}

fn palette_to_clut(palette: &[quark_spec::types::YCbCrColor; 16]) -> [u32; 16] {
    palette.map(|c| u32::from_be_bytes([0, c.y, c.cr, c.cb]))
}

fn hli_color_schemes(hli: &Hli) -> [[u32; 2]; 3] {
    let mut schemes = [
        [0x2130_FF00, 0x5120_FF00],
        [0x3120_FF00, 0x1320_FF00],
        [0xE120_FF00, 0x21E0_FF00],
    ];
    for (i, slot) in schemes.iter_mut().enumerate() {
        slot[0] = hli.color_schemes[i].0;
        slot[1] = hli.color_schemes[i].1;
    }
    schemes
}

fn write_layout(
    target_dir: &Path,
    prefix: &str,
    layout: &quark_ifo::pgc_layout::PgcLayout,
) -> Result<String, String> {
    let dir = target_dir.join("assets/navigation");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file = dir.join(format!("{prefix}.qmn"));
    fs::write(&file, layout.serialize().map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    Ok(rel_to_target(target_dir, &file))
}

fn import_menu_domain(
    domain: &str,
    vts_nr: u16,
    ut: Option<&PgciUt>,
    src: &mut DiscSource,
    target_dir: &Path,
    assets: &mut Vec<ProjectAsset>,
    menus_out: &mut Vec<ProjectMenu>,
) -> Result<(), String> {
    if ut.is_some_and(|u| u.units.len() > 1) {
        return Err(format!(
            "{domain} VTS {vts_nr} contains multiple menu language units; this project format supports one per domain"
        ));
    }
    let Some(lu) = ut.and_then(|u| u.units.first()) else {
        return Ok(());
    };
    for (idx, entry) in lu.pgcit.entries.iter().enumerate() {
        let pgcn = idx + 1;
        let menu_id = if entry.is_entry_pgc() {
            entry.menu_id()
        } else {
            0
        };
        let pre_script =
            quark_vm::decompile::decompile_to_qvm(&entry.pgc.commands.pre_commands, None);
        let post_script =
            quark_vm::decompile::decompile_to_qvm(&entry.pgc.commands.post_commands, None);
        let vob = if vts_nr == 0 {
            "VIDEO_TS.VOB".into()
        } else {
            format!("VTS_{vts_nr:02}_0.VOB")
        };
        let prefix = format!("menu_{vts_nr:02}_{pgcn:02}");
        let media = demux_cells(
            src,
            &[vob],
            target_dir,
            &prefix,
            &entry.pgc.cell_playback,
            true,
        )?;
        let layout = quark_ifo::pgc_layout::PgcLayout {
            timing: media.timing,
            audio_attrs: vec![],
            subp_attrs: vec![],
            pgc: entry.pgc.clone(),
            cell_start_gops: media.gop_starts,
            highlights: media.highlights,
        };
        let navigation_path = write_layout(target_dir, &prefix, &layout)?;
        let hli = layout
            .highlights
            .iter()
            .map(|h| &h.hli)
            .find(|h| h.gi.hli_ss != 0);
        let buttons = hli.map_or_default(hli_to_buttons);
        let video_path = media.streams.video_path.map_or_else(String::new, |vp| {
            let path = rel_to_target(target_dir, &vp);
            assets.push(ProjectAsset {
                id: prefix.clone(),
                name: format!("{domain} PGC {pgcn} video"),
                category: "video".into(),
                path: path.clone(),
                folder: "Menus".into(),
                notes: String::new(),
            });
            path
        });
        let audio_path =
            media
                .streams
                .audio_paths
                .first()
                .map_or_else(String::new, |(_, ext, p)| {
                    let path = rel_to_target(target_dir, p);
                    assets.push(ProjectAsset {
                        id: format!("{prefix}_aud"),
                        name: format!("{domain} PGC {pgcn} audio ({})", ext.to_ascii_uppercase()),
                        category: "audio".into(),
                        path: path.clone(),
                        folder: "Menus".into(),
                        notes: String::new(),
                    });
                    path
                });
        for (spu_idx, (spu_id, spu_p)) in media.streams.spu_paths.iter().enumerate() {
            let path = rel_to_target(target_dir, spu_p);
            assets.push(ProjectAsset {
                id: format!("{prefix}_spu_{spu_idx}"),
                name: format!(
                    "{domain} PGC {pgcn} overlay #{} (stream {})",
                    spu_idx + 1,
                    spu_id & 31
                ),
                category: "spu_overlay".into(),
                path,
                folder: "Menus".into(),
                notes: String::new(),
            });
        }
        let color_schemes = hli.map_or(
            [
                [0x2130_FF00, 0x5120_FF00],
                [0x3120_FF00, 0x1320_FF00],
                [0xE120_FF00, 0x21E0_FF00],
            ],
            hli_color_schemes,
        );
        let name = if vts_nr == 0 {
            format!("VMGM Menu PGC {pgcn}")
        } else if menu_id == 3 {
            format!("VTS {vts_nr} Root Menu")
        } else {
            format!("VTS {vts_nr} Menu PGC {pgcn}")
        };
        menus_out.push(ProjectMenu {
            still_artwork: None,
            bank_chapter_edits: Vec::new(),
            language_unit: Some(u16::from_be_bytes(lu.language_code)),
            alternate_overlays: media
                .streams
                .spu_paths
                .iter()
                .skip(1)
                .map(|(id, path)| (id & 31, rel_to_target(target_dir, path)))
                .collect(),
            id: format!("{}_{}_{}", domain.to_ascii_lowercase(), vts_nr, pgcn),
            name,
            domain: domain.to_string(),
            vts: u8::try_from(vts_nr).unwrap_or(1),
            menu_id,
            still_time: entry.pgc.still_time,
            forced_selected_btn: hli.map_or(0, |h| h.gi.forced_selected_btn),
            forced_activated_btn: hli.map_or(0, |h| h.gi.forced_activated_btn),
            display_modes: match hli.map(|h| (h.gi.btn_md_groups, h.gi.btn_group_types)) {
                Some((3, _)) => "wide_lb_ps",
                Some((2, [_, 4, _])) => "wide_ps",
                Some((2, _)) => "wide_lb",
                _ => "single",
            }
            .to_string(),
            uop_mask: entry.pgc.prohibited_ops.0,
            video_path,
            navigation_path,
            audio_path,
            background_image_path: String::new(),
            overlay_image_path: media
                .streams
                .spu_paths
                .first()
                .map_or_else(String::new, |(_, p)| rel_to_target(target_dir, p)),
            pre_script,
            post_script,
            notes: format!("Imported from {domain} PGC {pgcn}"),
            clut: palette_to_clut(&entry.pgc.palette),
            color_schemes,
            buttons,
        });
    }
    Ok(())
}

pub(crate) fn destination_info(target: &Path) -> String {
    let project = target.join("project.quark.json");
    let occupied = target.is_file()
        || fs::symlink_metadata(&project).is_ok()
        || fs::symlink_metadata(target.join("assets")).is_ok()
        || fs::symlink_metadata(target.join(".quark-import-staging")).is_ok();
    let mut w = JsonWriter::new();
    w.object(|o| {
        o.field("occupied", occupied);
        o.field(
            "projectPath",
            project
                .is_file()
                .then(|| clean_display_path(&project))
                .as_deref(),
        );
    });
    w.finish()
}

/// Imports a DVD-Video `.iso`/`.img` or `VIDEO_TS` directory into `<target_dir>/project.quark.json`
/// with all demuxed elementary streams saved under `<target_dir>/assets/`.
pub fn import_disc_to_project_json(disc_path: &Path, target_dir: &Path) -> Result<String, String> {
    if target_dir.as_os_str().is_empty() {
        return Err("Choose a project destination folder.".into());
    }
    let mut src = DiscSource::open(disc_path)
        .map_err(|e| format!("Open disc {}: {e}", disc_path.display()))?;
    let vmg = src.read_vmg_ifo()?;
    fs::create_dir_all(target_dir).map_err(|e| format!("Create {}: {e}", target_dir.display()))?;
    let project_file = target_dir.join("project.quark.json");
    let assets = target_dir.join("assets");
    for reserved in [&project_file, &assets] {
        if fs::symlink_metadata(reserved).is_ok() {
            return Err(format!(
                "{} already exists. Open the existing project or choose a new destination folder.",
                reserved.display()
            ));
        }
    }
    let staging = target_dir.join(".quark-import-staging");
    fs::create_dir(&staging)
        .map_err(|e| format!("Reserve import folder {}: {e}", staging.display()))?;
    let result = (|| {
        fs::create_dir(staging.join("assets")).map_err(|e| e.to_string())?;
        let project = extract_project(disc_path, &staging, &mut src, &vmg)?;
        // Validate the new project before publishing media. create_new prevents
        // an existing document from being overwritten, even by a racing import.
        let json = project.to_json_pretty();
        let mut resolved = QuarkProject::from_json_str(&json)?;
        fs::rename(staging.join("assets"), &assets).map_err(|e| format!("Publish assets: {e}"))?;
        let write = fs::File::create_new(&project_file).and_then(|mut doc| {
            doc.write_all(json.as_bytes())
                .and_then(|()| doc.sync_all())
                .inspect_err(|_| {
                    drop(doc);
                    let _ = fs::remove_file(&project_file);
                })
        });
        if let Err(error) = write {
            fs::rename(&assets, staging.join("assets")).map_err(|restore| {
                format!(
                    "Could not publish {}: {error}. Imported assets remain in {}: {restore}",
                    project_file.display(),
                    assets.display()
                )
            })?;
            return Err(format!("Write {}: {error}", project_file.display()));
        }
        resolved.resolve_paths(target_dir);
        let mut writer = JsonWriter::new();
        writer.object(|o| {
            o.field("ok", true);
            o.field("projectPath", clean_display_path(&project_file).as_str());
            o.field("assetsDir", clean_display_path(&assets).as_str());
            o.field("menusImported", project.menus.len());
            o.field("titlesImported", project.titles.len());
            o.field("assetsExtracted", project.assets.len());
            o.field("projectJson", resolved.to_json_pretty().as_str());
        });
        Ok(writer.finish())
    })();
    // This reservation was created exclusively by this invocation.
    let cleanup = fs::remove_dir_all(&staging);
    if let Err(e) = cleanup {
        return Err(format!(
            "Could not clear the import staging directory {}: {e}",
            staging.display()
        ));
    }
    result
}

fn extract_project(
    disc_path: &Path,
    target_dir: &Path,
    src: &mut DiscSource,
    vmg: &quark_spec::ifo::VmgIfo,
) -> Result<QuarkProject, String> {
    let volume_id = src
        .volume_id()
        .filter(|s| !s.trim().is_empty())
        .map(ToString::to_string)
        .or_else(|| {
            disc_path
                .file_stem()
                .map(|s| s.to_string_lossy().to_ascii_uppercase())
        })
        .unwrap_or_else(|| "IMPORTED_DVD".to_string());

    let mut standard_str = "NTSC";
    let mut aspect_str = "16:9";
    let mut assets: Vec<ProjectAsset> = Vec::new();
    let mut menus: Vec<ProjectMenu> = Vec::new();
    let mut local_titles = std::collections::BTreeMap::new();
    let menu_language = vmg
        .vmgm_pgci_ut
        .as_ref()
        .and_then(|ut| ut.units.first())
        .map(|lu| lu.language_code);

    // 1. VMGM menu VOB + PGCs
    import_menu_domain(
        "VMGM",
        0,
        vmg.vmgm_pgci_ut.as_ref(),
        src,
        target_dir,
        &mut assets,
        &mut menus,
    )?;

    // 2. Each VTS: menus + title elementary streams
    for vts_nr in 1..=vmg.nr_of_title_sets {
        let vts = src.read_vts_ifo(vts_nr)?;
        if vts_nr == 1 {
            standard_str = match vts.vts_video_attr.standard {
                VideoStandard::Pal => "PAL",
                VideoStandard::Ntsc => "NTSC",
            };
            aspect_str = match vts.vts_video_attr.aspect_ratio {
                AspectRatio::Ratio4x3 => "4:3",
                AspectRatio::Ratio16x9 | AspectRatio::Reserved(_) => "16:9",
            };
        }

        import_menu_domain(
            "VTSM",
            vts_nr,
            vts.vtsm_pgci_ut.as_ref(),
            src,
            target_dir,
            &mut assets,
            &mut menus,
        )?;

        // Title VOB segments VTS_xx_1.VOB .. VTS_xx_9.VOB
        let vob_names: Vec<String> = (1..=9)
            .map(|n| format!("VTS_{vts_nr:02}_{n}.VOB"))
            .filter(|name| src.has_file(name))
            .collect();

        for (title_index, parts) in vts.ptt_srpt.titles.iter().enumerate() {
            let title_nr = title_index + 1;
            let pgcn = parts
                .first()
                .ok_or_else(|| format!("VTS {vts_nr} title {title_nr} has no parts"))?
                .pgcn;
            if parts.iter().any(|part| part.pgcn != pgcn) {
                return Err(format!("VTS {vts_nr} title {title_nr} spans multiple PGCs"));
            }
            let entry = pgcn
                .checked_sub(1)
                .and_then(|i| vts.pgcit.entries.get(usize::from(i)))
                .ok_or_else(|| {
                    format!("VTS {vts_nr} title {title_nr} references missing PGC {pgcn}")
                })?;
            let prefix = format!("vts_{vts_nr:02}_title_{title_nr:02}");
            let media = demux_cells(
                src,
                &vob_names,
                target_dir,
                &prefix,
                &entry.pgc.cell_playback,
                true,
            )?;
            let manifest = media.streams;
            let title_video_rel = manifest.video_path.as_ref().map_or_else(String::new, |vp| {
                let rel = rel_to_target(target_dir, vp);
                assets.push(ProjectAsset {
                    id: format!("{prefix}_vid"),
                    name: format!("VTS {vts_nr} Video"),
                    category: "video".to_string(),
                    path: rel.clone(),
                    folder: format!("VTS {vts_nr}"),
                    notes: format!("Demuxed from {}", vob_names.join(", ")),
                });
                rel
            });

            let mut audio_tracks: Vec<TrackRef> = Vec::new();
            for (idx, (id, ext, ap)) in manifest.audio_paths.iter().enumerate() {
                let rel = rel_to_target(target_dir, ap);
                let logical_slot = entry.pgc.audio_control.iter().position(|&control| {
                    control & 0x8000 != 0 && ((control >> 8) & 7) as u8 == (id & 7)
                });
                let lang = logical_slot
                    .and_then(|slot| vts.vts_audio_attrs.get(slot))
                    .filter(|a| a.language_present)
                    .map_or_else(String::new, |a| lang_code_str(a.language_code));
                assets.push(ProjectAsset {
                    id: format!("{prefix}_aud_{}", idx + 1),
                    name: format!(
                        "VTS {vts_nr} Audio {} ({})",
                        idx + 1,
                        ext.to_ascii_uppercase()
                    ),
                    category: "audio".to_string(),
                    path: rel.clone(),
                    folder: format!("VTS {vts_nr}"),
                    notes: format!("Language: {lang}"),
                });
                let a_attr = vts.vts_audio_attrs.get(idx);
                audio_tracks.push(TrackRef {
                    physical_index: Some(id & 7),
                    label: format!("Audio {} ({})", idx + 1, ext.to_ascii_uppercase()),
                    language: lang,
                    path: rel,
                    code_extension: a_attr.map_or(1, |a| a.code_extension),
                    application_mode: a_attr.map_or(0, |a| a.application_mode),
                    subp_modes: "all".to_string(),
                });
            }

            let mut subtitle_tracks: Vec<TrackRef> = Vec::new();
            for (idx, (sub_id, sp)) in manifest.spu_paths.iter().enumerate() {
                let rel = rel_to_target(target_dir, sp);
                let shift = if matches!(
                    vts.vts_video_attr.aspect_ratio,
                    quark_spec::types::AspectRatio::Ratio16x9
                ) {
                    16
                } else {
                    24
                };
                let logical_slot = [shift, 16, 8, 0, 24].into_iter().find_map(|display_shift| {
                    entry.pgc.subp_control.iter().position(|&control| {
                        control & 0x8000_0000 != 0
                            && ((control >> display_shift) & 31) as u8 == (sub_id & 31)
                    })
                });
                let lang = logical_slot
                    .and_then(|slot| vts.vts_subp_attrs.get(slot))
                    .filter(|s| s.language_present)
                    .map_or_else(String::new, |s| lang_code_str(s.language_code));
                assets.push(ProjectAsset {
                    id: format!("{prefix}_subp_{}", idx + 1),
                    name: format!("VTS {vts_nr} Subtitle {} (.sup)", idx + 1),
                    category: "subp".to_string(),
                    path: rel.clone(),
                    folder: format!("VTS {vts_nr}"),
                    notes: format!("Language: {lang}"),
                });
                let s_code_ext = logical_slot
                    .and_then(|slot| vts.vts_subp_attrs.get(slot))
                    .map_or(1, |s| s.code_extension);
                subtitle_tracks.push(TrackRef {
                    physical_index: Some(sub_id & 31),
                    label: format!("Subtitle {}", idx + 1),
                    language: lang,
                    path: rel,
                    code_extension: s_code_ext,
                    application_mode: 0,
                    subp_modes: "all".to_string(),
                });
            }

            // A PGC may advertise selectable subtitle streams without carrying any
            // SPU packets in its cells (e.g. a short navigation or bonus title).
            // Keep that selection in the project even though there is no .sup asset.
            let shift = if matches!(vts.vts_video_attr.aspect_ratio, AspectRatio::Ratio16x9) {
                16
            } else {
                24
            };
            for (slot, &control) in entry
                .pgc
                .subp_control
                .iter()
                .enumerate()
                .filter(|(_, c)| **c & 0x8000_0000 != 0)
            {
                let physical = ((control >> shift) & 31) as u8;
                if subtitle_tracks
                    .iter()
                    .any(|tr| tr.physical_index == Some(physical))
                {
                    continue;
                }
                let language = vts
                    .vts_subp_attrs
                    .get(slot)
                    .filter(|a| a.language_present)
                    .map_or_else(String::new, |a| lang_code_str(a.language_code));
                let s_code_ext = vts.vts_subp_attrs.get(slot).map_or(1, |a| a.code_extension);
                subtitle_tracks.push(TrackRef {
                    physical_index: Some(physical),
                    label: format!("Subtitle {}", slot + 1),
                    language,
                    path: String::new(),
                    code_extension: s_code_ext,
                    application_mode: 0,
                    subp_modes: "all".to_string(),
                });
            }

            let mut chapters = Vec::new();
            for (idx, part) in parts.iter().enumerate() {
                let gop_index = part
                    .pgn
                    .checked_sub(1)
                    .and_then(|p| entry.pgc.program_map.get(usize::from(p)))
                    .and_then(|c| c.checked_sub(1))
                    .and_then(|c| media.gop_starts.get(usize::from(c)))
                    .ok_or_else(|| {
                        format!(
                            "invalid chapter {} in VTS {vts_nr} title {title_nr}",
                            idx + 1
                        )
                    })?;
                let cell_pb = part
                    .pgn
                    .checked_sub(1)
                    .and_then(|p| entry.pgc.program_map.get(usize::from(p)))
                    .and_then(|c| c.checked_sub(1))
                    .and_then(|c| entry.pgc.cell_playback.get(usize::from(c)));
                chapters.push(NamedChapter {
                    name: format!("Chapter {}", idx + 1),
                    gop_index: *gop_index,
                    still_time: cell_pb.map_or(0, |c| c.cell_still_time),
                    seamless: cell_pb.is_some_and(|c| c.seamless_play),
                    cell_cmd: String::new(),
                });
            }
            let pre_script =
                quark_vm::decompile::decompile_to_qvm(&entry.pgc.commands.pre_commands, None);
            let post_script =
                quark_vm::decompile::decompile_to_qvm(&entry.pgc.commands.post_commands, None);

            local_titles.insert(
                (vts_nr, title_nr),
                ProjectTitle {
                    id: format!("title_vts{vts_nr}_{title_nr}"),
                    name: format!("VTS {vts_nr} Title {title_nr}"),
                    vts: u8::try_from(vts_nr).unwrap_or(1),
                    navigation_path: write_layout(
                        target_dir,
                        &prefix,
                        &quark_ifo::pgc_layout::PgcLayout {
                            timing: media.timing,
                            audio_attrs: vts.vts_audio_attrs.clone(),
                            subp_attrs: vts.vts_subp_attrs.clone(),
                            pgc: entry.pgc.clone(),
                            cell_start_gops: media.gop_starts,
                            highlights: if media.highlights.iter().any(|h| h.hli.gi.hli_ss != 0) {
                                media.highlights
                            } else {
                                Vec::new()
                            },
                        },
                    )?,
                    video_path: title_video_rel,
                    audio_tracks,
                    subtitle_tracks,
                    chapters,
                    clut: palette_to_clut(&entry.pgc.palette),
                    pre_script,
                    post_script,
                    uop_mask: entry.pgc.prohibited_ops.0,
                    still_time: entry.pgc.still_time,
                    pg_playback_mode: entry.pgc.pg_playback_mode,
                    next_pgc_nr: entry.pgc.next_pgc_nr,
                    prev_pgc_nr: entry.pgc.prev_pgc_nr,
                    goup_pgc_nr: entry.pgc.goup_pgc_nr,
                    parental_level: entry
                        .parental_mask
                        .trailing_zeros()
                        .checked_add(1)
                        .filter(|_| entry.parental_mask != 0)
                        .unwrap_or(0)
                        .min(8) as u8,
                    notes: format!("Imported from VTS_{vts_nr:02} PGC {pgcn}"),
                },
            );
        }
    }

    let mut titles = Vec::with_capacity(vmg.titles.len());
    let mut local_numbers = std::collections::BTreeMap::new();
    for tt in &vmg.titles {
        let number = local_numbers.entry(tt.vts_nr).or_insert(0usize);
        *number += 1;
        if *number != usize::from(tt.vts_title_nr) {
            return Err(format!(
                "VTS {} has reordered or aliased local titles which cannot be represented by this project",
                tt.vts_nr
            ));
        }
        let title = local_titles
            .remove(&(u16::from(tt.vts_nr), *number))
            .ok_or_else(|| format!("missing VTS {} title {}", tt.vts_nr, tt.vts_title_nr))?;
        titles.push(title);
    }
    if !local_titles.is_empty() {
        return Err("unlisted local titles cannot be represented in this project".into());
    }
    let fp_script =
        quark_vm::decompile::decompile_to_qvm(&vmg.first_play_pgc.commands.pre_commands, None);
    let slug = volume_id
        .to_ascii_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect::<String>();
    let source_bytes = src.iso_reader().map_or_else(
        || src.list_files().iter().map(|(_, n)| *n).sum(),
        |iso| u64::from(iso.total_sectors) * 2048,
    );
    let capacity = u64::from(quark_fs::layer_break::DVD5_MAX_SECTORS) * 2048;
    let project = QuarkProject {
        schema_version: quark_project::PROJECT_SCHEMA_VERSION,
        meta: ProjectMeta {
            source_disc_path: clean_display_path(
                &disc_path.canonicalize().map_err(|e| e.to_string())?,
            ),
            name: format!("{volume_id} (Imported)"),
            author: String::from_utf8_lossy(&vmg.provider_id).trim().to_string(),
            description: format!("Imported from {}", clean_display_path(disc_path)),
            notes: "Demuxed elementary streams are stored in ./assets/.".to_string(),
        },
        settings: ProjectSettings {
            volume_id: volume_id.clone(),
            provider_id: String::from_utf8_lossy(&vmg.provider_id).trim().to_string(),
            standard: standard_str.to_string(),
            aspect: aspect_str.to_string(),
            target_media: if source_bytes > capacity {
                "DVD-9"
            } else {
                "DVD-5"
            }
            .into(),
            default_language: lang_code_str(
                menu_language
                    .filter(|c| c.iter().all(u8::is_ascii_alphabetic))
                    .unwrap_or(*b"en"),
            ),
            first_play_script: fp_script.clone(),
            output_dir: "./build".to_string(),
            iso_path: format!("./{slug}.iso"),
            layer_break_pad_sectors: 0,
            layer_break_path: "otp".to_string(),
            region_mask: ((vmg.vmg_category >> 16) & 0xFF) as u8,
            nbr_of_volumes: vmg.nbr_of_volumes.max(1),
            volume_number: vmg.volume_number.max(1),
            disc_side: vmg.disc_side.clamp(1, 2),
            parental_country: vmg
                .ptl_mait
                .as_ref()
                .and_then(|p| p.countries.first())
                .map_or_default(|c| String::from_utf8_lossy(&c.country_code).into_owned()),
            permit_letterbox: true,
            permit_pan_scan: false,
            jacket_p_dir: String::new(),
            dvd_rom_dir: String::new(),
        },
        asset_folders: {
            let mut folders = Vec::new();
            for a in &assets {
                if !a.folder.is_empty() && !folders.contains(&a.folder) {
                    folders.push(a.folder.clone());
                }
            }
            folders
        },
        assets,
        scripts: vec![NamedScript {
            id: "script_fp".to_string(),
            name: "First-Play Boot".to_string(),
            domain: "fp".to_string(),
            notes: "Decompiled from VIDEO_TS.IFO FP_PGC".to_string(),
            source: fp_script,
        }],
        menus,
        titles,
        links: Vec::new(),
        playback_routes: None,
    };

    Ok(project)
}
