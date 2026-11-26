//! Imports an existing DVD-Video `.iso`/`.img` or `VIDEO_TS` directory into a self-contained
//! editable `.quark.json` v2 project with demuxed elementary streams in `<target_dir>/assets/`.

use std::fs;
use std::path::Path;

use quark_fs::DiscSource;
use quark_json::JsonWriter;
use quark_mux::demux::{StreamedDemuxManifest, StreamingVobDemuxer};
use quark_project::{
    DEFAULT_PGC_CLUT, NamedChapter, NamedScript, ProjectAsset, ProjectButton, ProjectMenu,
    ProjectMeta, ProjectSettings, ProjectTitle, QuarkProject, TrackRef,
};
use quark_spec::ifo::PgciUt;
use quark_spec::types::{AspectRatio, VideoStandard};
use quark_spec::vob::Hli;

use crate::fs_browser::{clean_display_path, load_project_resolved};
use crate::util::disasm_cmd;

fn lang_code_str(code: [u8; 2]) -> String {
    let s: String = code
        .iter()
        .copied()
        .filter(u8::is_ascii_alphabetic)
        .map(|b| (b as char).to_ascii_lowercase())
        .collect();
    if s.len() == 2 { s } else { "en".to_string() }
}

fn rel_to_target(target_dir: &Path, abs: &Path) -> String {
    abs.strip_prefix(target_dir).map_or_else(
        |_| clean_display_path(abs),
        |r| format!("./{}", r.to_string_lossy().replace('\\', "/")),
    )
}

fn demux_vob_list(
    src: &mut DiscSource,
    vob_names: &[String],
    target_dir: &Path,
    prefix: &str,
) -> Result<StreamedDemuxManifest, String> {
    let assets_dir = target_dir.join("assets");
    let mut demuxer = StreamingVobDemuxer::new(
        assets_dir.join("video"),
        assets_dir.join("audio"),
        assets_dir.join("subtitles"),
        prefix,
    );
    let mut io_err: Option<std::io::Error> = None;
    src.for_each_vob_sector(vob_names, |_sec_idx, sector| {
        if io_err.is_none()
            && let Err(e) = demuxer.feed_sector(sector)
        {
            io_err = Some(e);
        }
    })
    .map_err(|e| format!("stream VOBs {vob_names:?}: {e}"))?;
    if let Some(e) = io_err {
        return Err(format!("demux {prefix}: {e}"));
    }
    demuxer
        .finish()
        .map_err(|e| format!("finish demux {prefix}: {e}"))
}

fn hli_to_buttons(hli: &Hli) -> Vec<ProjectButton> {
    hli.buttons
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
                scheme: b.color_scheme.clamp(1, 3),
                up: b.up.max(1),
                down: b.down.max(1),
                left: b.left.max(1),
                right: b.right.max(1),
                command: disasm_cmd(b.command),
                image_path: String::new(),
                notes: String::new(),
            }
        })
        .collect()
}

fn palette_to_clut(palette: &[quark_spec::types::YCbCrColor; 16]) -> [u32; 16] {
    let mut out = [0u32; 16];
    for (i, c) in palette.iter().enumerate() {
        out[i] = (u32::from(c.y) << 16) | (u32::from(c.cr) << 8) | u32::from(c.cb);
    }
    if out.iter().any(|&v| v != 0) {
        out
    } else {
        DEFAULT_PGC_CLUT
    }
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

fn import_menu_domain(
    domain: &str,
    vts_nr: u16,
    ut: Option<&PgciUt>,
    menu_video_rel: &str,
    hli: Option<&Hli>,
    menus_out: &mut Vec<ProjectMenu>,
) {
    let Some(lu) = ut.and_then(|u| u.units.first()) else {
        return;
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
        let buttons = if idx == 0 {
            hli.map_or_default(hli_to_buttons)
        } else {
            Vec::new()
        };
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
            id: format!("{}_{}_{}", domain.to_ascii_lowercase(), vts_nr, pgcn),
            name,
            domain: domain.to_string(),
            vts: u8::try_from(vts_nr).unwrap_or(1),
            menu_id,
            still_time: entry.pgc.still_time,
            video_path: if idx == 0 {
                menu_video_rel.to_string()
            } else {
                String::new()
            },
            background_image_path: String::new(),
            overlay_image_path: String::new(),
            pre_script,
            post_script,
            notes: format!("Imported from {domain} PGC {pgcn}"),
            clut: palette_to_clut(&entry.pgc.palette),
            color_schemes,
            buttons,
        });
    }
}

/// Imports a DVD-Video `.iso`/`.img` or `VIDEO_TS` directory into `<target_dir>/project.quark.json`
/// with all demuxed elementary streams saved under `<target_dir>/assets/`.
pub fn import_disc_to_project_json(disc_path: &Path, target_dir: &Path) -> Result<String, String> {
    let mut src = DiscSource::open(disc_path)
        .map_err(|e| format!("open disc {}: {e}", disc_path.display()))?;
    let vmg = src.read_vmg_ifo()?;

    fs::create_dir_all(target_dir)
        .map_err(|e| format!("create target dir {}: {e}", target_dir.display()))?;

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
    let mut titles: Vec<ProjectTitle> = Vec::new();

    // 1. VMGM menu VOB + PGCs
    let vmgm_video_rel = if src.has_file("VIDEO_TS.VOB") {
        let m = demux_vob_list(
            &mut src,
            &["VIDEO_TS.VOB".to_string()],
            target_dir,
            "vmgm_menu",
        )?;
        if let Some(vp) = &m.video_path {
            let rel = rel_to_target(target_dir, vp);
            assets.push(ProjectAsset {
                id: "vmgm_menu_vid".to_string(),
                name: "VMGM Menu Video".to_string(),
                category: "video".to_string(),
                path: rel.clone(),
                notes: "Demuxed from VIDEO_TS.VOB".to_string(),
            });
            rel
        } else {
            String::new()
        }
    } else {
        String::new()
    };
    let vmgm_hli = src.first_hli("VIDEO_TS.VOB");
    import_menu_domain(
        "VMGM",
        0,
        vmg.vmgm_pgci_ut.as_ref(),
        &vmgm_video_rel,
        vmgm_hli.as_ref(),
        &mut menus,
    );

    // 2. Each VTS: menus + title elementary streams
    for vts_nr in 1..=vmg.nr_of_title_sets {
        let Ok(vts) = src.read_vts_ifo(vts_nr) else {
            continue;
        };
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

        // VTSM menu VOB
        let menu_vob = format!("VTS_{vts_nr:02}_0.VOB");
        let vtsm_video_rel = if src.has_file(&menu_vob) {
            let m = demux_vob_list(
                &mut src,
                std::slice::from_ref(&menu_vob),
                target_dir,
                &format!("vts_{vts_nr:02}_menu"),
            )?;
            if let Some(vp) = &m.video_path {
                let rel = rel_to_target(target_dir, vp);
                assets.push(ProjectAsset {
                    id: format!("vts_{vts_nr:02}_menu_vid"),
                    name: format!("VTS {vts_nr} Menu Video"),
                    category: "video".to_string(),
                    path: rel.clone(),
                    notes: format!("Demuxed from {menu_vob}"),
                });
                rel
            } else {
                String::new()
            }
        } else {
            String::new()
        };
        let vtsm_hli = src.first_hli(&menu_vob);
        import_menu_domain(
            "VTSM",
            vts_nr,
            vts.vtsm_pgci_ut.as_ref(),
            &vtsm_video_rel,
            vtsm_hli.as_ref(),
            &mut menus,
        );

        // Title VOB segments VTS_xx_1.VOB .. VTS_xx_9.VOB
        let vob_names: Vec<String> = (1..=9)
            .map(|n| format!("VTS_{vts_nr:02}_{n}.VOB"))
            .filter(|name| src.has_file(name))
            .collect();

        let manifest = if vob_names.is_empty() {
            StreamedDemuxManifest::default()
        } else {
            demux_vob_list(
                &mut src,
                &vob_names,
                target_dir,
                &format!("vts_{vts_nr:02}_title"),
            )?
        };

        let title_video_rel = manifest.video_path.as_ref().map_or_else(String::new, |vp| {
            let rel = rel_to_target(target_dir, vp);
            assets.push(ProjectAsset {
                id: format!("vts_{vts_nr:02}_vid"),
                name: format!("VTS {vts_nr} Video"),
                category: "video".to_string(),
                path: rel.clone(),
                notes: format!("Demuxed from {}", vob_names.join(", ")),
            });
            rel
        });

        let mut audio_tracks: Vec<TrackRef> = Vec::new();
        for (idx, (_id, ext, ap)) in manifest.audio_paths.iter().enumerate() {
            let rel = rel_to_target(target_dir, ap);
            let lang = vts
                .vts_audio_attrs
                .get(idx)
                .map_or_else(|| "en".to_string(), |a| lang_code_str(a.language_code));
            assets.push(ProjectAsset {
                id: format!("vts_{vts_nr:02}_aud_{}", idx + 1),
                name: format!(
                    "VTS {vts_nr} Audio {} ({})",
                    idx + 1,
                    ext.to_ascii_uppercase()
                ),
                category: "audio".to_string(),
                path: rel.clone(),
                notes: format!("Language: {lang}"),
            });
            audio_tracks.push(TrackRef {
                label: format!("Audio {} ({})", idx + 1, ext.to_ascii_uppercase()),
                language: lang,
                path: rel,
            });
        }

        let mut subtitle_tracks: Vec<TrackRef> = Vec::new();
        for (idx, (_sub_id, sp)) in manifest.spu_paths.iter().enumerate() {
            let rel = rel_to_target(target_dir, sp);
            let lang = vts
                .vts_subp_attrs
                .get(idx)
                .map_or_else(|| "en".to_string(), |s| lang_code_str(s.language_code));
            assets.push(ProjectAsset {
                id: format!("vts_{vts_nr:02}_subp_{}", idx + 1),
                name: format!("VTS {vts_nr} Subtitle {} (.sup)", idx + 1),
                category: "subp".to_string(),
                path: rel.clone(),
                notes: format!("Language: {lang}"),
            });
            subtitle_tracks.push(TrackRef {
                label: format!("Subtitle {}", idx + 1),
                language: lang,
                path: rel,
            });
        }

        let vobu_sectors = &vts.vts_vobu_admap.vobu_start_sectors;
        for (pgc_idx, entry) in vts.pgcit.entries.iter().enumerate() {
            let pgcn = pgc_idx + 1;
            let mut chapters: Vec<NamedChapter> = Vec::new();
            for (ch_idx, cell) in entry.pgc.cell_playback.iter().enumerate() {
                let gop_idx = vobu_sectors
                    .binary_search(&cell.first_sector)
                    .unwrap_or_else(|i| i);
                chapters.push(NamedChapter {
                    name: format!("Chapter {}", ch_idx + 1),
                    gop_index: gop_idx,
                });
            }
            if chapters.is_empty() {
                chapters.push(NamedChapter {
                    name: "Chapter 1".to_string(),
                    gop_index: 0,
                });
            }
            let pre_script =
                quark_vm::decompile::decompile_to_qvm(&entry.pgc.commands.pre_commands, None);
            let post_script =
                quark_vm::decompile::decompile_to_qvm(&entry.pgc.commands.post_commands, None);

            titles.push(ProjectTitle {
                id: format!("title_vts{vts_nr}_pgc{pgcn}"),
                name: format!("VTS {vts_nr} Title {pgcn}"),
                vts: u8::try_from(vts_nr).unwrap_or(1),
                video_path: title_video_rel.clone(),
                audio_tracks: audio_tracks.clone(),
                subtitle_tracks: subtitle_tracks.clone(),
                chapters,
                clut: palette_to_clut(&entry.pgc.palette),
                pre_script,
                post_script,
                notes: format!("Imported from VTS_{vts_nr:02} PGC {pgcn}"),
            });
        }
    }

    let fp_script =
        quark_vm::decompile::decompile_to_qvm(&vmg.first_play_pgc.commands.pre_commands, None);
    let slug = volume_id.to_ascii_lowercase();
    let project = QuarkProject {
        schema_version: quark_project::PROJECT_SCHEMA_VERSION,
        meta: ProjectMeta {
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
            target_media: "DVD-5".to_string(),
            default_language: "en".to_string(),
            first_play_script: fp_script.clone(),
            output_dir: "./build".to_string(),
            iso_path: format!("./{slug}.iso"),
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
    };

    let project_file = target_dir.join("project.quark.json");
    fs::write(&project_file, project.to_json_pretty())
        .map_err(|e| format!("write {}: {e}", project_file.display()))?;

    // Return the resolved JSON so Quark Studio can open it immediately with valid OS paths
    let resolved_json = load_project_resolved(&project_file, false)?;
    let proj_path_str = clean_display_path(&project_file);
    let assets_dir_str = clean_display_path(&target_dir.join("assets"));

    let mut w = JsonWriter::new();
    w.object(|o| {
        o.field("ok", true);
        o.field("projectPath", proj_path_str.as_str());
        o.field("assetsDir", assets_dir_str.as_str());
        o.field("menusImported", project.menus.len());
        o.field("titlesImported", project.titles.len());
        o.field("assetsExtracted", project.assets.len());
        o.field("projectJson", resolved_json.as_str());
    });
    Ok(w.finish())
}
