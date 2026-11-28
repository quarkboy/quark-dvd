use quark_fs::DiscSource;
use quark_project::bank_chapters::{BankChapter, BankChapterEdit};
use quark_project::{QuarkProject, build_project};
use quark_studio_bridge::import_disc_to_project_json;
use std::{fs, path::Path};

#[test]
fn feature_iso_import_preserves_titles_chapters_menu_buttons_and_subtitle_clock() {
    let template =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/01_feature_film_ntsc");
    let mut source = QuarkProject::load(&template.join("project.quark.json")).unwrap();
    source.resolve_paths(&template);
    let tmp = std::env::temp_dir().join(format!("quark_feature_roundtrip_{}", std::process::id()));
    let iso = tmp.join("source.iso");
    build_project(&source, Some(&tmp.join("source")), Some(&iso)).unwrap();
    let mut disc = DiscSource::open(&iso).unwrap();
    let vts = disc.read_vts_ifo(1).unwrap();
    let pgc = &vts.pgcit.entries[0].pgc;
    assert_eq!(pgc.cell_playback.len(), 4);
    let duration: u64 = pgc
        .cell_playback
        .iter()
        .map(|cell| cell.playback_time.total_millis())
        .sum();
    assert!(duration.abs_diff(12_000) < 60);
    for cell in &pgc.cell_playback {
        let last = vts
            .vts_vobu_admap
            .vobu_start_sectors
            .iter()
            .copied()
            .take_while(|&s| s <= cell.last_sector)
            .last()
            .unwrap();
        assert_eq!(last, cell.last_vobu_start_sector);
    }
    assert_eq!(vts.vts_subp_attrs[1].language_code, *b"es");
    assert_eq!(pgc.subp_control[1], 0x8101_0101);
    let map = &vts.tmapti.as_ref().unwrap().maps[0];
    let start = 45_000;
    let names = ["VTS_01_1.VOB".to_string()];
    assert!((11..=12).contains(&map.entries.len()));
    for (i, &sector) in map.entries.iter().enumerate() {
        let bytes = disc.read_vob_sector(&names, sector).unwrap();
        let nav = quark_spec::vob::NavPack::parse(&bytes).unwrap();
        assert!(
            (nav.pci.vobu_s_ptm..nav.pci.vobu_e_ptm).contains(&(start + (i as u32 + 1) * 90_000))
        );
    }
    // A timestamp belongs to the first picture beginning in that PES.
    let vob = disc.read_file("VTS_01_1.VOB").unwrap();
    let mut stamped = 0;
    let mut reorder = 0;
    let mut continuations = 0;
    for pack in vob.as_chunks::<2048>().0 {
        let pes = 14 + usize::from(pack[13] & 7);
        if pack[pes..pes + 4] != [0, 0, 1, 0xe0] {
            continue;
        }
        let flags = pack[pes + 7] >> 6;
        let end = pes + 6 + usize::from(u16::from_be_bytes([pack[pes + 4], pack[pes + 5]]));
        let payload = &pack[pes + 9 + usize::from(pack[pes + 8])..end];
        let picture = payload.windows(4).any(|code| code == [0, 0, 1, 0]);
        assert_eq!(flags >= 2, picture);
        stamped += usize::from(picture);
        reorder += usize::from(flags == 3);
        continuations += usize::from(flags == 0);
    }
    assert!(stamped > 350 && reorder > 0 && continuations > 0);
    let raw_vmg = disc.read_file("VIDEO_TS.IFO").unwrap();
    let raw_vts = disc.read_file("VTS_01_0.IFO").unwrap();
    let be = |b: &[u8]| u32::from_be_bytes(b.try_into().unwrap()) as usize;
    let table = be(&raw_vmg[0xd0..0xd4]) * 2048;
    let attr = table + be(&raw_vmg[table + 8..table + 12]);
    assert_eq!(raw_vmg[attr + 8..attr + 8 + 0x310], raw_vts[0x100..0x410]);

    let imported_dir = tmp.join("imported");
    import_disc_to_project_json(&iso, &imported_dir).unwrap();
    let document = imported_dir.join("project.quark.json");
    let previous = fs::read(&document).unwrap();
    assert!(
        import_disc_to_project_json(&iso, &imported_dir)
            .unwrap_err()
            .contains("already exists")
    );
    assert_eq!(fs::read(&document).unwrap(), previous);
    assert!(!imported_dir.join(".quark-import-staging").exists());
    let mut imported = QuarkProject::load(&imported_dir.join("project.quark.json")).unwrap();
    imported.resolve_paths(&imported_dir);
    assert_eq!(source.titles.len(), imported.titles.len());
    for (original, extracted) in source.titles.iter().zip(&imported.titles) {
        assert_eq!(
            original
                .chapters
                .iter()
                .map(|c| c.gop_index)
                .collect::<Vec<_>>(),
            extracted
                .chapters
                .iter()
                .map(|c| c.gop_index)
                .collect::<Vec<_>>()
        );
        let video =
            |path: &str| quark_es::mpeg2::analyze_mpeg2_video(&fs::read(path).unwrap()).unwrap();
        assert_eq!(
            video(&original.video_path).total_frames,
            video(&extracted.video_path).total_frames
        );
        assert_eq!(
            original.subtitle_tracks.len(),
            extracted.subtitle_tracks.len()
        );
        for (a, b) in original
            .subtitle_tracks
            .iter()
            .zip(&extracted.subtitle_tracks)
        {
            assert_eq!(a.language, b.language);
            assert_eq!(fs::read(&a.path).unwrap(), fs::read(&b.path).unwrap());
        }
    }
    let menus: Vec<_> = imported
        .menus
        .iter()
        .filter(|m| m.domain == "VTSM")
        .collect();
    assert_eq!(source.menus.len(), menus.len());
    for (a, b) in source.menus.iter().zip(menus) {
        assert_eq!(a.buttons.len(), b.buttons.len());
        assert_eq!(
            fs::read(&a.video_path).unwrap(),
            fs::read(&b.video_path).unwrap()
        );
    }
    let rebuilt = tmp.join("rebuilt.iso");
    build_project(&imported, Some(&tmp.join("rebuilt")), Some(&rebuilt)).unwrap();
    let other = DiscSource::open(&rebuilt).unwrap().read_vts_ifo(1).unwrap();
    assert_eq!(
        vts.pgcit.entries[0].pgc.cell_playback,
        other.pgcit.entries[0].pgc.cell_playback
    );
    drop(disc);
    // Damage a payload pack, retaining all IFO and NAV data inspected by the quick check.
    let mut image = fs::read(&rebuilt).unwrap();
    let reader = quark_fs::reader::IsoReader::open(&rebuilt).unwrap();
    let extent = reader.find_file("VTS_01_1.VOB").unwrap().lba as usize * 2048;
    drop(reader);
    let pos = vob.as_chunks::<2048>().0.iter().position(|p| p[17] == 0xe0);
    image[extent + pos.unwrap() * 2048] = 0xff;
    fs::write(&rebuilt, image).unwrap();
    assert!(quark_verify::verify_iso_image(&rebuilt).is_ok());
    assert!(!quark_verify::verify_iso_image_mode(&rebuilt, true).is_ok());
    fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn lpcm_import_rebuild_preserves_packed_samples_and_global_title_order() {
    use quark_es::lpcm::LpcmFormat;
    use quark_project::TrackRef;
    let dir = std::env::temp_dir().join(format!("quark_pcm_rebuild_{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let mut source = QuarkProject::default();
    let format = LpcmFormat {
        rate: 48000,
        bits: 20,
        channels: 2,
    };
    let samples: Vec<_> = (0usize..80 * 2 * 3 * 12)
        .map(|i| if i % 3 == 0 { i as u8 & 0xf0 } else { i as u8 })
        .collect();
    let mut wave = format.wave_header(samples.len() as u32).unwrap();
    wave.extend_from_slice(&samples);
    let path = dir.join("samples.wav");
    fs::write(&path, &wave).unwrap();
    source.titles[0].audio_tracks = vec![TrackRef {
        physical_index: None,
        label: "PCM".into(),
        language: "fr".into(),
        path: path.to_string_lossy().into_owned(),
        code_extension: 1,
        application_mode: 0,
        subp_modes: "all".into(),
    }];
    let mut second = source.titles[0].clone();
    second.vts = 2;
    source.titles.insert(0, second);
    let iso = dir.join("disc.iso");
    build_project(&source, Some(&dir.join("original")), Some(&iso)).unwrap();
    let imported = dir.join("import");
    import_disc_to_project_json(&iso, &imported).unwrap();
    let mut project = QuarkProject::load(&imported.join("project.quark.json")).unwrap();
    project.resolve_paths(&imported);
    assert_eq!(
        project.titles.iter().map(|t| t.vts).collect::<Vec<_>>(),
        [2, 1]
    );
    for title in &project.titles {
        assert_eq!(title.audio_tracks[0].language, "fr");
        assert_eq!(fs::read(&title.audio_tracks[0].path).unwrap(), wave);
    }
    let rebuilt = dir.join("rebuilt.iso");
    build_project(&project, Some(&dir.join("rebuilt")), Some(&rebuilt)).unwrap();
    assert_eq!(
        DiscSource::open(&rebuilt)
            .unwrap()
            .read_vmg_ifo()
            .unwrap()
            .titles[0]
            .vts_nr,
        2
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn studio_roundtrip_preserves_compound_buttons_per_program_and_resume_cells() {
    use quark_es::mpeg2::build_synthetic_mpeg2_stream;
    use quark_ifo::pgc_layout::PgcLayout;
    use quark_mux::MenuHighlight;
    use quark_spec::pgc::{CellPlayback, CellPosition, Pgc};
    use quark_spec::types::{DvdTime, VideoStandard};
    use quark_spec::vm::VmCommand;
    use quark_spec::vob::{ButtonInfo, Hli, HliGi, NavPack};

    let dir = std::env::temp_dir().join(format!("quark_menu_layout_{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let video = dir.join("cells.m2v");
    fs::write(
        &video,
        build_synthetic_mpeg2_stream(VideoStandard::Ntsc, 4, 12),
    )
    .unwrap();
    let duration = DvdTime {
        frames: 12,
        ..DvdTime::ZERO_NTSC
    };
    let mut pgc = Pgc::dummy(duration);
    pgc.program_map = vec![1, 3];
    for cell_id in 1..=4 {
        pgc.cell_playback.push(CellPlayback::simple(0, 0, duration));
        pgc.cell_position.push(CellPosition { vob_id: 1, cell_id });
    }
    pgc.commands.cell_commands.push(VmCommand::NOP);
    pgc.cell_playback[3].cell_cmd_nr = 1;
    let language = VmCommand(0x5106_0081_8000_0002_u64.to_be_bytes());
    let return_button = VmCommand(0x5604_0000_0400_0001_u64.to_be_bytes());
    let mut layout = PgcLayout {
        timing: vec![],
        audio_attrs: vec![],
        subp_attrs: vec![],
        pgc,
        cell_start_gops: vec![0, 1, 2, 3],
        highlights: vec![],
    };
    let title_file = dir.join("title.qmn");
    for gop in 0..4 {
        let source_ptm = 170_000 + gop as u32 * 36_036;
        let btn = ButtonInfo {
            color_scheme: 1,
            x_start: 40,
            x_end: 180,
            y_start: 100,
            y_end: 140,
            up: 1,
            down: 1,
            left: 1,
            right: 1,
            auto_action: false,
            command: if gop < 2 { language } else { return_button },
        };
        layout.highlights.push(MenuHighlight {
            gop,
            source_ptm,
            hli: Hli {
                gi: HliGi {
                    hli_ss: 1,
                    hli_s_ptm: source_ptm,
                    hli_e_ptm: u32::MAX,
                    btn_se_e_ptm: u32::MAX,
                    btn_md_groups: 2,
                    btn_group_types: [1, 2, 0],
                    nr_of_buttons: 1,
                    ..HliGi::default()
                },
                buttons: {
                    let mut slots = vec![ButtonInfo::default(); 36];
                    slots[0] = btn;
                    slots[18] = ButtonInfo {
                        y_start: 120,
                        y_end: 160,
                        ..btn
                    };
                    slots
                },
                ..Hli::default()
            },
        });
    }
    let mut title_layout = layout.clone();
    for record in &mut title_layout.highlights {
        record.hli.gi.forced_selected_btn = 1;
    }
    fs::write(&title_file, title_layout.serialize().unwrap()).unwrap();
    let menu_file = dir.join("menu.qmn");
    fs::write(&menu_file, layout.serialize().unwrap()).unwrap();
    let mut project = QuarkProject::default();
    let menu = &mut project.menus[0];
    menu.video_path = video.to_string_lossy().into_owned();
    menu.navigation_path = menu_file.to_string_lossy().into_owned();
    let mut expected_overlays = Vec::new();
    for stream in 0..2u8 {
        use quark_es::spu::{SpuEncodeConfig, SupEvent, encode_spu_packet, write_sup_stream};
        let packet = encode_spu_packet(
            &[1; 32],
            &SpuEncodeConfig {
                x_start: 40,
                y_start: 100 + 20 * u16::from(stream),
                width: 8,
                height: 4,
                colors: [3, 2, 1, 0],
                contrast: [15, 15, 15, 0],
                forced: true,
                duration_ticks: Some(9_000),
            },
        )
        .unwrap();
        let path = dir.join(format!("overlay-{stream}.sup"));
        let sup = write_sup_stream(&[SupEvent {
            pts_90khz: 0,
            packet: packet.clone(),
        }]);
        fs::write(&path, sup).unwrap();
        if stream == 0 {
            menu.overlay_image_path = path.to_string_lossy().into_owned();
        } else {
            menu.alternate_overlays
                .push((stream, path.to_string_lossy().into_owned()));
        }
        expected_overlays.push(packet);
    }
    menu.buttons.truncate(1);
    let button = &mut menu.buttons[0];
    (button.x1, button.x2, button.y1, button.y2) = (40, 180, 100, 140);
    (button.up, button.down, button.left, button.right) = (1, 1, 1, 1);
    button.command = quark_vm::decompile::decompile_to_qvm(&[language], None);
    menu.pre_script = "link_pgn(2);".into();
    let title = &mut project.titles[0];
    title.video_path = video.to_string_lossy().into_owned();
    title.navigation_path = title_file.to_string_lossy().into_owned();
    title.post_script = "call_ss_vtsm(3, 4);".into();
    let source = dir.join("source.iso");
    build_project(&project, Some(&dir.join("source")), Some(&source)).unwrap();
    let imported = dir.join("import");
    import_disc_to_project_json(&source, &imported).unwrap();
    let mut project = QuarkProject::load(&imported.join("project.quark.json")).unwrap();
    project.resolve_paths(&imported);
    for edited in [false, true] {
        if edited {
            project
                .menus
                .iter_mut()
                .find(|m| m.domain == "VTSM")
                .unwrap()
                .buttons[0]
                .command = "nop;".into();
        }
        let iso = dir.join("rebuilt.iso");
        build_project(&project, Some(&dir.join("build")), Some(&iso)).unwrap();
        let mut disc = DiscSource::open(&iso).unwrap();
        let vts = disc.read_vts_ifo(1).unwrap();
        let menu_vob = disc.read_file("VTS_01_0.VOB").unwrap();
        let overlays = quark_mux::demux::demux_vob(&menu_vob).unwrap().spu_tracks;
        for (id, expected) in expected_overlays.iter().enumerate() {
            assert_eq!(&overlays[&(0x20 + id as u8)][0].packet, expected);
        }
        let menu = &vts.vtsm_pgci_ut.unwrap().units[0].pgcit.entries[0].pgc;
        let title = &vts.pgcit.entries[0].pgc;
        for pgc in [title, menu] {
            assert_eq!(pgc.program_map, [1, 3]);
            assert_eq!(pgc.cell_playback.len(), 4);
            assert_eq!(pgc.cell_playback[3].cell_cmd_nr, 1);
            assert_eq!(pgc.commands.cell_commands, [VmCommand::NOP]);
        }
        let sector = disc
            .read_vob_sector(
                &["VTS_01_1.VOB".into()],
                title.cell_playback[0].first_sector,
            )
            .unwrap();
        let hli = NavPack::parse(&sector).unwrap().pci.hli;
        assert_eq!(hli.gi.forced_selected_btn, 1);
        assert_eq!(hli.button_group(1)[0].command, language);
        for (i, c) in menu.cell_playback.iter().enumerate() {
            let sector = disc
                .read_vob_sector(&["VTS_01_0.VOB".into()], c.first_sector)
                .unwrap();
            let pci = NavPack::parse(&sector).unwrap().pci;
            assert_eq!(pci.hli.gi.forced_selected_btn, 0);
            assert_eq!(pci.hli.gi.hli_s_ptm, pci.vobu_s_ptm);
            let alternate = pci.hli.button_group(1);
            assert_eq!(alternate.len(), 1);
            assert_eq!((alternate[0].y_start, alternate[0].y_end), (120, 160));
            assert_eq!(alternate[0].command, pci.hli.buttons[0].command);
            assert_eq!(
                pci.hli.buttons[0].command,
                if i >= 2 {
                    return_button
                } else if edited {
                    VmCommand::NOP
                } else {
                    language
                }
            );
        }
    }
    // Independent display groups and later button banks can point to a
    // different chapter at the same button number.
    let menu = project
        .menus
        .iter_mut()
        .find(|m| m.domain == "VTSM")
        .unwrap();
    let path = std::path::Path::new(&menu.navigation_path);
    let mut nav = PgcLayout::parse(&fs::read(path).unwrap()).unwrap();
    let chapter = |n| VmCommand([0x30, 5, 0, n, 0, 1, 0, 0]);
    for record in &mut nav.highlights {
        record.hli.buttons[18].command = chapter(1);
        if record.gop >= 2 {
            record.hli.buttons[0].command = chapter(2);
        }
    }
    fs::write(path, nav.serialize().unwrap()).unwrap();
    let extra = quark_project::bank_chapters::read(path).unwrap();
    let alternate = BankChapter {
        group: 2,
        button: 1,
        title: 1,
        part: 1,
    };
    assert!(extra.contains(&alternate));
    assert!(extra.contains(&BankChapter {
        group: 1,
        button: 1,
        title: 1,
        part: 2
    }));
    menu.buttons[0].command = "jump_vts_ptt(1, 1);".into();
    menu.bank_chapter_edits.push(BankChapterEdit {
        source: alternate,
        target: 2,
    });
    project.titles[0].chapters = [0, 1]
        .map(|g| quark_project::NamedChapter {
            name: format!("Scene {g}"),
            gop_index: g,
            still_time: 0,
            seamless: false,
            cell_cmd: String::new(),
        })
        .to_vec();
    let restored = QuarkProject::from_json_str(&project.to_json_pretty()).unwrap();
    let iso = dir.join("bank-chapter.iso");
    build_project(&restored, Some(&dir.join("bank-build")), Some(&iso)).unwrap();
    let mut disc = DiscSource::open(&iso).unwrap();
    let sectors = disc.read_vts_ifo(1).unwrap().vtsm_pgci_ut.unwrap().units[0]
        .pgcit
        .entries[0]
        .pgc
        .cell_playback
        .clone();
    for (i, cell) in sectors.iter().enumerate() {
        let sector = disc
            .read_vob_sector(&["VTS_01_0.VOB".into()], cell.first_sector)
            .unwrap();
        let hli = NavPack::parse(&sector).unwrap().pci.hli;
        assert_eq!(hli.button_group(1)[0].command, chapter(2));
        assert_eq!(
            hli.button_group(0)[0].command,
            chapter(if i < 2 { 1 } else { 2 })
        );
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn studio_keeps_raw_domain_languages_and_unlabelled_audio() {
    use quark_es::audio::build_synthetic_ac3_stream;
    use quark_project::TrackRef;
    let dir = std::env::temp_dir().join(format!("quark_domain_languages_{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let mut project = QuarkProject::default();
    let mut top = project.menus[0].clone();
    top.domain = "VMGM".into();
    top.vts = 0;
    top.menu_id = 2;
    top.language_unit = Some(0xffff);
    top.buttons.clear();
    top.pre_script = "jump_ss_vtsm(1, 1, 3);".into();
    top.post_script = String::new();
    project.menus[0].language_unit = Some(u16::from_be_bytes(*b"en"));
    project.menus.push(top);
    let audio = dir.join("unspecified.ac3");
    fs::write(&audio, build_synthetic_ac3_stream(10)).unwrap();
    project.titles[0].audio_tracks = vec![TrackRef {
        physical_index: None,
        label: "Stereo".into(),
        language: String::new(),
        path: audio.to_string_lossy().into_owned(),
        code_extension: 1,
        application_mode: 0,
        subp_modes: "all".into(),
    }];
    project.titles[0].subtitle_tracks = vec![TrackRef {
        physical_index: Some(0),
        language: "fr".into(),
        path: String::new(),
        label: "French".into(),
        code_extension: 1,
        application_mode: 0,
        subp_modes: "all".into(),
    }];
    let source = dir.join("source.iso");
    build_project(&project, Some(&dir.join("source")), Some(&source)).unwrap();
    let imported = dir.join("import");
    import_disc_to_project_json(&source, &imported).unwrap();
    let mut project = QuarkProject::load(&imported.join("project.quark.json")).unwrap();
    assert_eq!(project.titles[0].audio_tracks[0].language, "");
    let subtitle = &project.titles[0].subtitle_tracks[0];
    assert_eq!(
        (subtitle.language.as_str(), subtitle.path.as_str()),
        ("fr", "")
    );
    project.resolve_paths(&imported);
    let rebuilt = dir.join("rebuilt.iso");
    build_project(&project, Some(&dir.join("build")), Some(&rebuilt)).unwrap();
    let mut disc = DiscSource::open(&rebuilt).unwrap();
    assert_eq!(
        disc.read_vmg_ifo().unwrap().vmgm_pgci_ut.unwrap().units[0].language_code,
        [255, 255]
    );
    let vts = disc.read_vts_ifo(1).unwrap();
    assert_eq!(vts.vtsm_pgci_ut.unwrap().units[0].language_code, *b"en");
    assert_eq!(vts.vts_subp_attrs[0].language_code, *b"fr");
    assert_ne!(vts.pgcit.entries[0].pgc.subp_control[0] >> 31, 0);
    assert!(!vts.vts_audio_attrs[0].language_present);
    assert_eq!(vts.vts_audio_attrs[0].language_code, [0, 0]);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn selected_button_test_executes_the_selected_physical_pgc_on_iso_and_folder() {
    use quark_studio_bridge::StudioVmSession;
    let dir = std::env::temp_dir().join(format!("quark-test-built-button-{}", std::process::id()));
    let template =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/01_feature_film_ntsc");
    let mut p = QuarkProject::load(&template.join("project.quark.json")).unwrap();
    p.resolve_paths(&template);
    p.menus[1].buttons[0].command = "jump_vts_ptt(1, 3);".into();
    let iso = dir.join("result.iso");
    build_project(&p, Some(&dir), Some(&iso)).unwrap();
    for path in [&dir, &iso] {
        let snapshot = StudioVmSession::test_button(path, 1, 2, 1).unwrap();
        let snap = quark_json::parse_json(&snapshot).unwrap();
        assert_eq!(snap.get("status").unwrap().get_str("kind"), Some("title"));
        assert_eq!(snap.get_array("sprm").unwrap()[7].as_u64(), Some(3));
        let snap =
            quark_json::parse_json(&StudioVmSession::test_button(path, 1, 1, 2).unwrap()).unwrap();
        assert_eq!(snap.get("status").unwrap().get_u64("pgcn"), Some(2));
        assert!(StudioVmSession::test_button(path, 1, 2, 36).is_err());
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn title_endings_on_built_iso_and_folder_follow_the_two_episode_chain() {
    use quark_studio_bridge::StudioVmSession;
    let dir = std::env::temp_dir().join(format!("quark-title-endings-{}", std::process::id()));
    let template =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/03_tv_series_boxset_ntsc");
    let mut project = QuarkProject::load(&template.join("project.quark.json")).unwrap();
    project.resolve_paths(&template);
    project.titles.truncate(2);
    project.titles[0].post_script = "jump_vts_tt(2);".into();
    project.titles[1].post_script = "call_ss_vtsm(3, 1);".into();
    let iso = dir.join("episodes.iso");
    build_project(&project, Some(&dir), Some(&iso)).unwrap();
    for path in [&dir, &iso] {
        let first =
            quark_json::parse_json(&StudioVmSession::test_title_end(path, 1, 1).unwrap()).unwrap();
        let status = first.get("status").unwrap();
        assert_eq!(status.get_str("kind"), Some("title"));
        assert_eq!(status.get_u64("title"), Some(2));
        assert_eq!(first.get_array("sprm").unwrap()[7].as_u64(), Some(1));
        let second =
            quark_json::parse_json(&StudioVmSession::test_title_end(path, 1, 2).unwrap()).unwrap();
        let status = second.get("status").unwrap();
        assert_eq!(status.get_str("kind"), Some("menu"));
        assert_eq!(status.get_u64("vts"), Some(1));
        assert_eq!(status.get_u64("pgcn"), Some(1));
        assert!(StudioVmSession::test_title_end(path, 1, 3).is_err());
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn recorded_routes_boot_independently_and_keep_play_all_registers_across_title_end() {
    use quark_json::{JsonValue, JsonWriter, parse_json};
    use quark_studio_bridge::{StudioState, dispatch};
    let dir = std::env::temp_dir().join(format!("quark-recorded-routes-{}", std::process::id()));
    let base =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/03_tv_series_boxset_ntsc");
    let mut p = QuarkProject::load(&base.join("project.quark.json")).unwrap();
    p.resolve_paths(&base);
    let iso = dir.join("routes.iso");
    build_project(&p, Some(&dir), Some(&iso)).unwrap();
    let state = StudioState::new();
    let step = |id: &str, action: &str| {
        let mut w = JsonWriter::new();
        w.object(|o| {
            o.field("session", id);
            o.field("action", action);
            o.field("path", iso.to_str().unwrap());
        });
        dispatch("route_step", &w.finish(), &state).map(|s| parse_json(&s).unwrap())
    };
    for (id, individual) in [("play-all", false), ("individual", true)] {
        let start = step(id, "boot").unwrap();
        assert_eq!(start.get_u64("highlightedButton"), Some(1));
        if individual {
            assert!(step("play-all", "activate").is_err());
            assert_eq!(
                step(id, "down").unwrap().get_u64("highlightedButton"),
                Some(2)
            );
        }
        let first = step(id, "activate").unwrap();
        assert_eq!(
            first.get("status").and_then(|s| s.get_u64("title")),
            Some(1)
        );
        let end = step(id, "finish").unwrap();
        let status = end.get("status").unwrap();
        if individual {
            assert_eq!(status.get_str("kind"), Some("menu"));
            assert_eq!(status.get_u64("pgcn"), Some(1));
        } else {
            assert_eq!(status.get_u64("title"), Some(2));
            assert_eq!(end.get_array("sprm").unwrap()[7].as_u64(), Some(1));
        }
    }
    let mut raw = parse_json(&p.to_json_pretty()).unwrap();
    let JsonValue::Object(ref mut fields) = raw else {
        unreachable!()
    };
    let routes =
        parse_json(r#"[{"id":"all","name":"Play All","steps":[{"action":"boot","expect":{"focus":{"key":"1","label":"Button 1"}}}]}]"#)
            .unwrap();
    fields.insert("playbackRoutes".into(), routes.clone());
    let with_routes = QuarkProject::from_json_str(&quark_json::to_json_string(&raw)).unwrap();
    assert_eq!(with_routes.disc_inputs_json(), p.disc_inputs_json());
    assert_eq!(
        parse_json(&with_routes.to_json_pretty())
            .unwrap()
            .get("playbackRoutes"),
        Some(&routes)
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn scrambled_cell_does_not_publish_a_partial_editable_project() {
    let template =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/01_feature_film_ntsc");
    let mut source = QuarkProject::load(&template.join("project.quark.json")).unwrap();
    source.resolve_paths(&template);
    let tmp = std::env::temp_dir().join(format!("quark_scrambled_cell_{}", std::process::id()));
    let folder = tmp.join("source");
    let iso = tmp.join("source.iso");
    build_project(&source, Some(&folder), Some(&iso)).unwrap();
    let mut disc = DiscSource::open(&iso).unwrap();
    let vts = disc.read_vts_ifo(1).unwrap();
    let second_cell = vts.pgcit.entries[0].pgc.cell_playback[1].first_sector as usize;
    let vob = folder.join("VIDEO_TS/VTS_01_1.VOB");
    let mut data = fs::read(&vob).unwrap();
    let sector = data
        .as_chunks_mut::<2048>()
        .0
        .iter_mut()
        .skip(second_cell)
        .find(|s| s[17] == 0xe0)
        .unwrap();
    sector[20] |= 0x10;
    fs::write(&vob, data).unwrap();
    let dest = tmp.join("import");
    let error = import_disc_to_project_json(&folder, &dest).unwrap_err();
    assert!(error.contains("scrambled DVD media"), "{error}");
    assert!(!dest.join("assets").exists());
    assert!(!dest.join("project.quark.json").exists());
    assert!(!dest.join(".quark-import-staging").exists());
    fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn p1_p2_commercial_spec_roundtrip_and_verification() {
    use quark_es::audio::build_synthetic_ac3_stream;
    use quark_es::mpeg2::build_synthetic_mpeg2_stream;
    use quark_project::{NamedChapter, TrackRef};
    use quark_spec::types::VideoStandard;

    let tmp = std::env::temp_dir().join(format!("quark_p1_p2_e2e_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    let video_path = tmp.join("movie.m2v");
    let audio_path = tmp.join("commentary.ac3");
    let jacket_dir = tmp.join("jacket_p");
    let rom_dir = tmp.join("dvd_rom");
    fs::create_dir_all(&jacket_dir).unwrap();
    fs::create_dir_all(&rom_dir).unwrap();
    fs::write(
        &video_path,
        build_synthetic_mpeg2_stream(VideoStandard::Ntsc, 4, 12),
    )
    .unwrap();
    fs::write(&audio_path, build_synthetic_ac3_stream(40)).unwrap();
    fs::write(jacket_dir.join("J00___5L.MP2"), vec![0x5Au8; 1024]).unwrap();
    fs::write(rom_dir.join("README.TXT"), b"Hybrid DVD-ROM readme").unwrap();

    let mut proj = QuarkProject::default();
    proj.settings.volume_id = "COMMERCIAL_P2".into();
    proj.settings.provider_id = "QUARK QA LABS".into();
    proj.settings.region_mask = 0xFE; // Region 1 only
    proj.settings.nbr_of_volumes = 2;
    proj.settings.volume_number = 2;
    proj.settings.disc_side = 2;
    proj.settings.parental_country = "US".into();
    proj.settings.permit_letterbox = true;
    proj.settings.permit_pan_scan = true;
    proj.settings.jacket_p_dir = jacket_dir.to_string_lossy().into_owned();
    proj.settings.dvd_rom_dir = rom_dir.to_string_lossy().into_owned();

    // Menu: 2-mode 16:9 + 4:3 LB, auto-action button, forced selection, PUO mask
    proj.menus[0].display_modes = "wide_lb".into();
    proj.menus[0].forced_selected_btn = 2;
    proj.menus[0].uop_mask = 0x0000_0005;
    proj.menus[0].buttons[0].auto_action = true;

    // Title: 2 chapters with per-cell still time, Random playback, Parental Level 3, PUO, Audio/SPU extensions
    let t = &mut proj.titles[0];
    t.video_path = video_path.to_string_lossy().into_owned();
    t.uop_mask = 0x0000_0003;
    t.pg_playback_mode = 2; // Random (valid for 2+ programs)
    t.still_time = 0;
    t.parental_level = 3;
    t.chapters = vec![
        NamedChapter {
            name: "Intro".into(),
            gop_index: 0,
            still_time: 5,
            seamless: false,
            cell_cmd: String::new(),
        },
        NamedChapter {
            name: "Main".into(),
            gop_index: 2,
            still_time: 0,
            seamless: true, // must be auto-cleared because prev cell has still_time = 5
            cell_cmd: String::new(),
        },
    ];
    t.audio_tracks = vec![TrackRef {
        physical_index: None,
        label: "Director Commentary".into(),
        language: "en".into(),
        path: audio_path.to_string_lossy().into_owned(),
        code_extension: 3,   // Director's Comments
        application_mode: 2, // Surround
        subp_modes: "all".into(),
    }];
    t.subtitle_tracks = vec![TrackRef {
        physical_index: Some(0),
        label: "Forced Subs".into(),
        language: "en".into(),
        path: String::new(),
        code_extension: 9, // Forced
        application_mode: 0,
        subp_modes: "wide_lb".into(),
    }];

    // Verify JSON roundtrip preserves every P1/P2 field
    let roundtripped = QuarkProject::from_json_str(&proj.to_json_pretty()).unwrap();
    assert_eq!(roundtripped, proj);

    let out_dir = tmp.join("build");
    let iso_path = tmp.join("commercial.iso");
    let build = build_project(&roundtripped, Some(&out_dir), Some(&iso_path)).unwrap();
    assert!(
        build
            .verification
            .diagnostics
            .iter()
            .all(|d| d.severity != quark_verify::Severity::Error),
        "verifier diagnostics: {:?}",
        build.verification.diagnostics
    );
    assert!(out_dir.join("JACKET_P/J00___5L.MP2").exists());
    assert!(out_dir.join("DVD_ROM/README.TXT").exists());

    // Inspect compiled IFO binary structures
    let mut disc = DiscSource::open(&iso_path).unwrap();
    let vmg = disc.read_vmg_ifo().unwrap();
    assert_eq!(vmg.vmg_category, 0x00FE_0000);
    assert_eq!(vmg.nbr_of_volumes, 2);
    assert_eq!(vmg.volume_number, 2);
    assert_eq!(vmg.disc_side, 2);
    assert_eq!(vmg.titles[0].parental_id, 3);
    let ptl = vmg.ptl_mait.expect("PTL_MAIT should be emitted");
    assert_eq!(ptl.countries[0].country_code, *b"US");

    let vts = disc.read_vts_ifo(1).unwrap();
    assert!(vts.vts_video_attr.permit_letterbox);
    assert!(vts.vts_video_attr.permit_pan_scan);
    assert_eq!(vts.vts_audio_attrs[0].code_extension, 3);
    assert_eq!(vts.vts_audio_attrs[0].application_mode, 2);
    assert_eq!(vts.vts_subp_attrs[0].code_extension, 9);

    let title_entry = &vts.pgcit.entries[0];
    assert_eq!(title_entry.parental_mask, 1 << 2);
    assert_eq!(title_entry.pgc.prohibited_ops.0, 0x0000_0003);
    assert_eq!(title_entry.pgc.pg_playback_mode, 2);
    assert_eq!(title_entry.pgc.cell_playback[0].cell_still_time, 5);
    assert!(
        !title_entry.pgc.cell_playback[1].seamless_play,
        "seamless_play must be cleared after a still cell"
    );

    // Re-import into Studio project and verify key P1/P2 metadata roundtrips
    let imp_dir = tmp.join("imported");
    import_disc_to_project_json(&iso_path, &imp_dir).unwrap();
    let imported = QuarkProject::load(&imp_dir.join("project.quark.json")).unwrap();
    assert_eq!(imported.settings.region_mask, 0xFE);
    assert_eq!(imported.settings.nbr_of_volumes, 2);
    assert_eq!(imported.settings.volume_number, 2);
    assert_eq!(imported.settings.disc_side, 2);
    assert_eq!(imported.settings.parental_country, "US");
    let imported_vtsm = imported
        .menus
        .iter()
        .find(|m| m.domain == "VTSM")
        .expect("imported VTSM root menu");
    assert_eq!(imported_vtsm.display_modes, "wide_lb");
    assert_eq!(imported_vtsm.uop_mask, 0x0000_0005);
    assert_eq!(imported.titles[0].uop_mask, 0x0000_0003);
    assert_eq!(imported.titles[0].pg_playback_mode, 2);
    assert_eq!(imported.titles[0].parental_level, 3);
    assert_eq!(imported.titles[0].audio_tracks[0].code_extension, 3);
    assert_eq!(imported.titles[0].audio_tracks[0].application_mode, 2);
    assert_eq!(imported.titles[0].subtitle_tracks[0].code_extension, 9);

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn p1_p2_bridge_endpoints_lpcm_angles_bov_ddp_and_half_d1() {
    use quark_es::lpcm::LpcmFormat;
    use quark_es::mpeg2::{analyze_mpeg2_video, build_synthetic_mpeg2_stream};
    use quark_json::parse_json;
    use quark_spec::types::{PictureSize, VideoStandard};
    use quark_studio_bridge::{StudioState, dispatch};

    let tmp = std::env::temp_dir().join(format!("quark_p1_p2_bridge_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();
    let state = StudioState::new();
    let q = |p: &Path| {
        quark_json::to_json_string(&quark_json::JsonValue::String(
            p.to_string_lossy().into_owned(),
        ))
    };

    // 1. prepare_lpcm
    let wav_in = tmp.join("in.wav");
    let wav_out = tmp.join("out_lpcm.wav");
    let fmt = LpcmFormat {
        rate: 48_000,
        bits: 16,
        channels: 2,
    };
    let pcm = vec![0u8; 48_000 * 4 / 10]; // 0.1s stereo 16-bit
    let mut wav = fmt.wave_header(pcm.len() as u32).unwrap();
    wav.extend_from_slice(&pcm);
    fs::write(&wav_in, &wav).unwrap();
    let lpcm_res = dispatch(
        "prepare_lpcm",
        &format!(
            r#"{{"inputPath":{},"outputPath":{}}}"#,
            q(&wav_in),
            q(&wav_out)
        ),
        &state,
    )
    .unwrap();
    let lpcm_json = parse_json(&lpcm_res).unwrap();
    assert_eq!(lpcm_json.get_u64("sampleRateHz"), Some(48_000));
    assert_eq!(lpcm_json.get_u64("channels"), Some(2));
    assert!(wav_out.exists());

    // 2. mux_angles (2 angles)
    let a1 = tmp.join("angle1.m2v");
    let a2 = tmp.join("angle2.m2v");
    let ilvu_vob = tmp.join("ilvu.vob");
    let m2v = build_synthetic_mpeg2_stream(VideoStandard::Ntsc, 2, 12);
    fs::write(&a1, &m2v).unwrap();
    fs::write(&a2, &m2v).unwrap();
    let ang_res = dispatch(
        "mux_angles",
        &format!(
            r#"{{"anglePaths":[{},{}],"outputPath":{}}}"#,
            q(&a1),
            q(&a2),
            q(&ilvu_vob)
        ),
        &state,
    )
    .unwrap();
    let ang_json = parse_json(&ang_res).unwrap();
    assert_eq!(ang_json.get_u64("angles"), Some(2));
    assert!(ang_json.get_u64("nvPacks").unwrap_or(0) >= 2);
    assert!(ilvu_vob.exists());

    // 3. inject_bov on the muxed VOB
    let bov_vob = tmp.join("bov.vob");
    let bov_res = dispatch(
        "inject_bov",
        &format!(
            r#"{{"inputPath":{},"outputPath":{},"startPtm":45000,"endPtm":450000,"x1":40,"y1":40,"x2":200,"y2":100,"command":"jump_vts_ptt(1, 1);"}}"#,
            q(&ilvu_vob),
            q(&bov_vob)
        ),
        &state,
    )
    .unwrap();
    let bov_json = parse_json(&bov_res).unwrap();
    assert!(bov_json.get_u64("patchedNvPacks").unwrap_or(0) >= 1);
    assert!(bov_vob.exists());

    // 4. export_ddp from a quick built ISO
    let iso_path = tmp.join("ddp_src.iso");
    let ddp_dir = tmp.join("ddp_out");
    let mds_path = tmp.join("ddp_out/DISC.mds");
    let proj = QuarkProject::default();
    build_project(&proj, Some(&tmp.join("ddp_build")), Some(&iso_path)).unwrap();
    let ddp_res = dispatch(
        "export_ddp",
        &format!(
            r#"{{"isoPath":{},"outputDir":{},"volumeId":"DDP_TEST","trackPath":"otp","layer0Sectors":0,"mdsPath":{}}}"#,
            q(&iso_path),
            q(&ddp_dir),
            q(&mds_path)
        ),
        &state,
    )
    .unwrap();
    let ddp_json = parse_json(&ddp_res).unwrap();
    assert!(ddp_json.get_u64("totalSectors").unwrap_or(0) > 0);
    assert!(ddp_dir.join("DDPID").exists());
    assert!(mds_path.exists());

    // 5. encode_mpeg2_video with Half-D1 (352x480) .y4m input
    let y4m_path = tmp.join("half_d1.y4m");
    let m2v_half = tmp.join("half_d1.m2v");
    let mut y4m = b"YUV4MPEG2 W352 H480 F30000:1001 Ip A8:9 C420mpeg2\n".to_vec();
    let y_plane = vec![128u8; 352 * 480];
    let uv_plane = vec![128u8; 176 * 240];
    for _ in 0..4 {
        y4m.extend_from_slice(b"FRAME\n");
        y4m.extend_from_slice(&y_plane);
        y4m.extend_from_slice(&uv_plane);
        y4m.extend_from_slice(&uv_plane);
    }
    fs::write(&y4m_path, &y4m).unwrap();
    let enc_res = dispatch(
        "encode_mpeg2_video",
        &format!(
            r#"{{"inputPath":{},"outputPath":{},"standard":"ntsc","aspect":"4:3","resolution":"half_d1","targetBitrateKbps":1800,"maxBitrateKbps":4000,"gopSize":12,"bFrames":0,"twoPass":false,"trellis":false}}"#,
            q(&y4m_path),
            q(&m2v_half)
        ),
        &state,
    )
    .unwrap();
    let enc_json = parse_json(&enc_res).unwrap();
    assert_eq!(enc_json.get_u64("framesEncoded"), Some(4));
    let info = analyze_mpeg2_video(&fs::read(&m2v_half).unwrap()).unwrap();
    assert_eq!(info.to_video_attributes().picture_size, PictureSize::HalfD1);

    let _ = fs::remove_dir_all(&tmp);
}
