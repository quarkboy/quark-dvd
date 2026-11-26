use quark_project::QuarkProject;
use std::{fs, path::Path, process::Command};

fn run(cwd: &Path, args: &[&str]) {
    let output = Command::new(env!("CARGO_BIN_EXE_quark"))
        .current_dir(cwd)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{args:?}: {} {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn large_project_resolves_relative_media_and_remasters_identically() {
    let root = std::env::temp_dir().join(format!("quark_cli_mastering_{}", std::process::id()));
    let sources = root.join("source");
    fs::create_dir_all(&sources).unwrap();
    let mut project = QuarkProject::default();
    project.settings.volume_id = "MASTERING_TEST".into();
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../quark-project/media/black_ntsc.m2v"),
        sources.join("clip.m2v"),
    )
    .unwrap();
    let mut title = project.titles[0].clone();
    title.video_path = "./clip.m2v".into();
    title.post_script = "exit;".into();
    project.titles = (1..=18)
        .map(|vts| {
            let mut entry = title.clone();
            entry.vts = vts;
            entry
        })
        .collect();
    project.save(&sources.join("project.json")).unwrap();
    run(
        &root,
        &[
            "build",
            "source/project.json",
            "-o",
            "disc",
            "--iso",
            "direct.iso",
        ],
    );
    run(
        &sources,
        &[
            "build",
            "project.json",
            "-o",
            "../other",
            "--iso",
            "../other.iso",
        ],
    );
    run(
        &root,
        &[
            "build-iso",
            "disc",
            "--volume",
            "MASTERING_TEST",
            "-o",
            "remaster.iso",
        ],
    );
    run(&root, &["verify", "remaster.iso", "--deep"]);
    let direct = fs::read(root.join("direct.iso")).unwrap();
    assert_eq!(direct, fs::read(root.join("other.iso")).unwrap());
    assert_eq!(direct, fs::read(root.join("remaster.iso")).unwrap());
    assert!(fs::read_dir(root.join("disc/VIDEO_TS")).unwrap().count() > 50);
    fs::remove_dir_all(root).unwrap();
}
