//! Inexpensive, object-addressed checks before authoring starts.
use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

use quark_vm::VmDomain;
use quark_vm::isa::{Instruction, JumpCallOp, LinkOp, decode};

use super::{ProjectMenu, ProjectTitle, QuarkProject, compile_button_cmd};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub severity: &'static str,
    pub object: &'static str,
    pub id: String,
    pub field: &'static str,
    pub button: Option<u8>,
    pub path: Option<String>,
    pub message: String,
}

impl Finding {
    fn new(object: &'static str, id: &str, field: &'static str, message: String) -> Self {
        Self {
            severity: "error",
            object,
            id: id.to_owned(),
            field,
            button: None,
            path: None,
            message,
        }
    }
}

// Resolve the existing part of an output path, including symlinks, even when
// the final file or directory will be created for the first time.
fn resolved(path: &Path) -> Result<PathBuf, String> {
    let path = std::path::absolute(path).map_err(|e| e.to_string())?;
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            _ => {
                out.push(part);
                if out.is_symlink() || out.exists() {
                    out = out
                        .canonicalize()
                        .map_err(|e| format!("Resolve {}: {e}", out.display()))?;
                }
            }
        }
    }
    Ok(out)
}

pub fn check_output_paths(
    project: &QuarkProject,
    out_root: &Path,
    iso: Option<&Path>,
    reference: Option<&Path>,
    document: Option<&Path>,
) -> Result<(), String> {
    if out_root.as_os_str().is_empty() {
        return Err("Choose a disc output folder.".into());
    }
    let root = resolved(out_root)?;
    if root.is_file() {
        return Err("The disc output folder points to a file.".into());
    }
    let video_ts = resolved(&root.join("VIDEO_TS"))?;
    let iso = iso.map(resolved).transpose()?;
    if let Some(path) = &iso
        && (path.is_dir() || path.starts_with(&video_ts) || root.starts_with(path))
    {
        return Err("Choose an ISO filename outside the generated VIDEO_TS directory.".into());
    }
    for source in [Some(Path::new(&project.meta.source_disc_path)), reference]
        .into_iter()
        .flatten()
        .filter(|p| !p.as_os_str().is_empty())
    {
        let source = resolved(source)?;
        let original = if source.join("VIDEO_TS").is_dir() {
            resolved(&source.join("VIDEO_TS"))?
        } else {
            source
        };
        if original.starts_with(&video_ts)
            || video_ts.starts_with(&original)
            || iso.as_ref().is_some_and(|p| p.starts_with(&original))
        {
            return Err(
                "The build would write into the source disc. Choose a different output location."
                    .into(),
            );
        }
    }
    if let Some(doc) = document.filter(|p| !p.as_os_str().is_empty()) {
        let doc = resolved(doc)?;
        if doc.starts_with(&video_ts) || iso.as_ref() == Some(&doc) {
            return Err("The build would replace the open project file. Choose a different output location.".into());
        }
    }
    for path in project.media_paths() {
        let input = resolved(Path::new(path))?;
        if input.starts_with(&video_ts) || iso.as_ref() == Some(&input) {
            return Err(format!(
                "The output would replace project media at {path}. Choose a different output location."
            ));
        }
    }
    Ok(())
}

fn required_file(
    findings: &mut Vec<Finding>,
    object: &'static str,
    id: &str,
    field: &'static str,
    label: &str,
    path: &str,
) {
    if !path.trim().is_empty() && !Path::new(path.trim()).is_file() {
        let mut row = Finding::new(
            object,
            id,
            field,
            format!("{label} file is missing: {path}"),
        );
        row.path = Some(path.to_owned());
        findings.push(row);
    }
}

fn parts(title: &ProjectTitle) -> usize {
    if !title.navigation_path.is_empty() {
        return title.chapters.len().max(1);
    }
    std::iter::once(0)
        .chain(title.chapters.iter().map(|c| c.gop_index))
        .collect::<BTreeSet<_>>()
        .len()
}

fn invalid_destination(
    project: &QuarkProject,
    menu: &ProjectMenu,
    inst: Instruction,
) -> Option<String> {
    match inst {
        Instruction::JumpCall {
            op: JumpCallOp::JumpTt(n),
            ..
        } => (n == 0 || usize::from(n) > project.titles.len())
            .then(|| format!("Disc title {n} does not exist.")),
        Instruction::JumpCall {
            op: op @ (JumpCallOp::JumpVtsPtt { .. } | JumpCallOp::JumpVtsTt(_)),
            ..
        } => {
            let (ttn, part) = match op {
                JumpCallOp::JumpVtsPtt { ttn, pttn } => (ttn, pttn),
                JumpCallOp::JumpVtsTt(n) => (n, 1),
                _ => unreachable!(),
            };
            let t = ttn.checked_sub(1).and_then(|i| {
                project
                    .titles
                    .iter()
                    .filter(|t| t.vts == menu.vts)
                    .nth(usize::from(i))
            });
            let Some(t) = t else {
                return Some(format!("Title {ttn} does not exist in VTS {}.", menu.vts));
            };
            (part == 0 || usize::from(part) > parts(t))
                .then(|| format!("Chapter {part} does not exist in {}.", t.name))
        }
        Instruction::Link {
            link: LinkOp::Pgcn(n),
            ..
        }
        | Instruction::Set {
            link: Some(LinkOp::Pgcn(n)),
            ..
        }
        | Instruction::SetSystem {
            link: Some(LinkOp::Pgcn(n)),
            ..
        } => {
            let count = project
                .menus
                .iter()
                .filter(|m| m.domain == menu.domain && (m.domain == "VMGM" || m.vts == menu.vts))
                .count();
            (n == 0 || usize::from(n) > count)
                .then(|| format!("Menu PGC {n} does not exist in this domain."))
        }
        _ => None,
    }
}

pub fn check_project(
    project: &QuarkProject,
    reference: Option<&Path>,
    document: Option<&Path>,
) -> Vec<Finding> {
    let mut findings = Vec::new();
    if let Err(reason) = check_output_paths(
        project,
        Path::new(project.settings.output_dir.trim()),
        project.iso_target(),
        reference,
        document,
    ) {
        findings.push(Finding::new("build", "", "output", reason));
    }
    for title in &project.titles {
        let mut file = |field, label: &str, path: &str| {
            required_file(&mut findings, "title", &title.id, field, label, path);
        };
        file("video", "Video", &title.video_path);
        file("navigation", "Imported navigation", &title.navigation_path);
        for t in &title.audio_tracks {
            file("audio", &t.label, &t.path);
        }
        for t in &title.subtitle_tracks {
            file("subtitle", &t.label, &t.path);
        }
    }
    for menu in &project.menus {
        let mut file = |field, label: &str, path: &str| {
            required_file(&mut findings, "menu", &menu.id, field, label, path);
        };
        file("video", "Menu video", &menu.video_path);
        file("audio", "Menu audio", &menu.audio_path);
        file("navigation", "Imported navigation", &menu.navigation_path);
        file("overlay", "Highlight overlay", &menu.overlay_image_path);
        for (_, path) in &menu.alternate_overlays {
            file("overlay", "Alternate highlight overlay", path);
        }
        for (field, label, path, button) in std::iter::once((
            "background",
            "Layout background",
            menu.background_image_path.as_str(),
            None,
        ))
        .chain(menu.buttons.iter().map(|b| {
            (
                "artwork",
                "Button artwork",
                b.image_path.as_str(),
                Some(b.id),
            )
        })) {
            if !path.is_empty() && !Path::new(path).is_file() {
                let mut row = Finding::new(
                    "menu",
                    &menu.id,
                    field,
                    format!("{label} file is missing: {path}"),
                );
                row.severity = "warning";
                row.path = Some(path.to_owned());
                row.button = button;
                findings.push(row);
            }
        }
        if menu.video_path.trim().is_empty()
            && (!menu.background_image_path.trim().is_empty()
                || menu
                    .buttons
                    .iter()
                    .any(|b| !b.image_path.is_empty() && Path::new(&b.image_path).is_file()))
        {
            findings.push(Finding::new(
                "menu",
                &menu.id,
                "video",
                "Prepare a still menu to include the assigned artwork, or assign a prepared menu video.".into(),
            ));
        }
        let domain = if menu.domain == "VMGM" {
            VmDomain::Vmgm
        } else {
            VmDomain::Vtsm
        };
        for button in &menu.buttons {
            let problem = match compile_button_cmd(&button.command, domain) {
                Ok(cmd) => decode(cmd)
                    .ok()
                    .and_then(|inst| invalid_destination(project, menu, inst)),
                Err(e) => Some(e),
            };
            if let Some(message) = problem {
                let mut finding = Finding::new("menu", &menu.id, "button", message);
                finding.button = Some(button.id);
                findings.push(finding);
            }
        }
    }
    let assigned: BTreeSet<_> = findings.iter().filter_map(|f| f.path.clone()).collect();
    for asset in &project.assets {
        if !asset.path.is_empty()
            && !assigned.contains(&asset.path)
            && !Path::new(&asset.path).is_file()
        {
            let mut row = Finding::new(
                "asset",
                &asset.id,
                "path",
                format!("Library asset is missing: {}", asset.path),
            );
            row.path = Some(asset.path.clone());
            row.severity = "warning";
            findings.push(row);
        }
    }
    findings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn issues_link_to_the_owner_and_use_domain_local_numbering() {
        let mut p = QuarkProject::default();
        let mut second = p.titles[0].clone();
        second.id = "second".into();
        second.vts = 2;
        second.video_path = "/missing-quark-fixture/second.m2v".into();
        p.titles.push(second);
        let mut menu = p.menus[0].clone();
        menu.id = "root2".into();
        menu.vts = 2;
        menu.buttons[0].command = "jump_vts_ptt(1, 2);".into();
        menu.buttons[1].command = "link_pgcn(2);".into();
        p.menus.push(menu);
        let rows = check_project(&p, None, None);
        assert!(rows.iter().any(|f| f.id == "second" && f.field == "video"));
        assert!(
            rows.iter()
                .any(|f| f.id == "root2" && f.button == Some(1) && f.message.contains("Chapter 2"))
        );
        assert!(
            rows.iter()
                .any(|f| f.id == "root2" && f.button == Some(2) && f.message.contains("PGC 2"))
        );
    }

    #[test]
    fn protects_assigned_inputs_and_reports_optional_artwork_as_a_warning() {
        let mut p = QuarkProject::default();
        let root = std::env::temp_dir().join("quark-assigned-input-regression");
        let output = root.join("output");
        p.titles[0].video_path = root.join("feature.m2v").to_string_lossy().into_owned();
        let source = Path::new(&p.titles[0].video_path);
        assert!(check_output_paths(&p, &output, Some(source), None, None).is_err());
        p.menus[0].buttons[0].image_path = output
            .join("VIDEO_TS/key.png")
            .to_string_lossy()
            .into_owned();
        assert!(check_output_paths(&p, &output, None, None, None).is_err());
        let rows = check_project(&p, None, None);
        assert!(rows.iter().any(|row| row.severity == "warning"
            && row.field == "artwork"
            && row.button == Some(1)));
    }

    #[test]
    fn disconnected_windows_media_stays_recognizable_after_loading() {
        let mut p = QuarkProject::default();
        p.titles[0].video_path = r"Z:\disc\clip.m2v".into();
        p.menus[0].video_path = r"\\server\share\menu.m2v".into();
        p.resolve_paths(Path::new("/example/project"));
        assert_eq!(p.titles[0].video_path, r"Z:\disc\clip.m2v");
        assert_eq!(p.menus[0].video_path, r"\\server\share\menu.m2v");
    }

    #[test]
    fn cancellation_at_final_checkpoint_preserves_previous_folder_and_iso() {
        let mut p = QuarkProject::default();
        let root = std::env::temp_dir().join(format!("quark-cancel-build-{}", std::process::id()));
        let dir = root.join("VIDEO_TS");
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("VIDEO_TS.IFO");
        std::fs::write(&source, b"previous folder").unwrap();
        let iso = root.join("saved.iso");
        std::fs::write(&iso, b"previous ISO").unwrap();
        p.settings.iso_path = iso.to_string_lossy().into_owned();
        let mut saw_publish = false;
        let result = crate::build_project_with_progress(&p, Some(&root), None, |step| {
            saw_publish = step == crate::BuildStep::Publish;
            !saw_publish
        });
        assert!(saw_publish);
        assert!(result.is_err());
        assert_eq!(std::fs::read(&source).unwrap(), b"previous folder");
        assert_eq!(std::fs::read(&iso).unwrap(), b"previous ISO");
        assert!(!root.join(".quark-video-ts-publish").exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn build_cannot_replace_imported_disc_or_project_document() {
        let dir = std::env::temp_dir().join(format!("quark-preflight-{}", std::process::id()));
        let original = dir.join("disc");
        let out = dir.join("output");
        std::fs::create_dir_all(original.join("VIDEO_TS")).unwrap();
        let mut p = QuarkProject::default();
        p.meta.source_disc_path = original.to_string_lossy().into_owned();
        assert!(check_output_paths(&p, &original, None, None, None).is_err());
        let image = dir.join("original.iso");
        std::fs::write(&image, b"original").unwrap();
        p.meta.source_disc_path = image.to_string_lossy().into_owned();
        assert!(super::super::build_project(&p, Some(&out), Some(&image)).is_err());
        assert_eq!(std::fs::read(&image).unwrap(), b"original");
        let document = dir.join("project.quark.json");
        assert!(check_output_paths(&p, &out, Some(&document), None, Some(&document)).is_err());
        assert!(
            check_output_paths(
                &p,
                &out,
                Some(&dir.join("result.iso")),
                None,
                Some(&document)
            )
            .is_ok()
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
