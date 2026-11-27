//! Cross-platform file/folder browser, UTF-8 project file I/O, and OS default paths.

use std::fs;
use std::path::{Path, PathBuf};

use quark_json::JsonWriter;

use crate::util::ensure_parent_dir;

pub use quark_project::clean_display_path;

/// Returns a writable user directory (`Documents` if present, else home, else current working dir).
/// Avoids writing into read-only install directories like `C:\Program Files\Quark DVD Studio\`.
pub fn default_user_dir() -> PathBuf {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from);
    if let Some(h) = home {
        let docs = h.join("Documents");
        if docs.is_dir() {
            return docs;
        }
        if h.is_dir() {
            return h;
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

/// Returns OS-appropriate writable default paths for projects, authored discs, and ISOs.
pub fn get_default_paths_json() -> String {
    let base = default_user_dir();
    let project_dir = base.join("QuarkDVD");
    let base_str = clean_display_path(&base);
    let proj_file = clean_display_path(&project_dir.join("project.quark.json"));
    let out_dir = clean_display_path(&project_dir.join("authored-disc"));
    let iso_path = clean_display_path(&project_dir.join("authored-disc.iso"));

    let mut w = JsonWriter::new();
    w.object(|o| {
        o.field("documentsDir", base_str.as_str());
        o.field("projectPath", proj_file.as_str());
        o.field("outputDir", out_dir.as_str());
        o.field("isoPath", iso_path.as_str());
    });
    w.finish()
}

/// Saves a UTF-8 project file (e.g. `.quark.json`) to disk, creating parent folders as needed.
pub fn save_text_file(path: &Path, content: &str) -> Result<(), String> {
    use std::io::Write;
    ensure_parent_dir(path)?;
    let folder = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut staged = tempfile::NamedTempFile::new_in(folder).map_err(|e| e.to_string())?;
    staged
        .write_all(content.as_bytes())
        .map_err(|e| e.to_string())?;
    staged
        .persist(path)
        .map_err(|e| format!("Save {}: {e}", path.display()))?;
    Ok(())
}

/// Loads a UTF-8 project file (e.g. `.quark.json`) from disk.
pub fn load_text_file(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|e| format!("read {}: {e}", path.display()))
}

/// Resolves a possibly non-existent file/folder path to the nearest existing directory,
/// falling back to `default_user_dir()` instead of failing.
fn resolve_browsable_dir(path: &Path) -> PathBuf {
    if path.as_os_str().is_empty() {
        return default_user_dir();
    }
    if path.is_dir() {
        return path.to_path_buf();
    }
    if path.is_file()
        && let Some(p) = path.parent()
        && p.is_dir()
    {
        return p.to_path_buf();
    }
    // Walk up ancestors for non-existent default paths (e.g. `./project.quark.json`)
    let mut cur = path.parent();
    while let Some(p) = cur {
        if !p.as_os_str().is_empty() && p.is_dir() {
            return p.to_path_buf();
        }
        cur = p.parent();
    }
    default_user_dir()
}

/// Lists files and subdirectories at `path` for the built-in Studio file/folder picker fallback.
pub fn list_dir_entries_json(path: &Path) -> Result<String, String> {
    #[cfg(windows)]
    if path.to_str() == Some("__DRIVES__") {
        let mut entries: Vec<(String, String)> = Vec::new();
        for letter in b'A'..=b'Z' {
            let root = format!("{}:\\", letter as char);
            if Path::new(&root).is_dir() {
                entries.push((root.clone(), root));
            }
        }
        let mut w = JsonWriter::new();
        w.object(|o| {
            o.field("path", "__DRIVES__");
            o.field("parent", "");
            o.field_array("entries", |a| {
                for (name, full_path) in &entries {
                    a.elem_object(|eo| {
                        eo.field("name", name.as_str());
                        eo.field("path", full_path.as_str());
                        eo.field("isDir", true);
                        eo.field("size", 0u64);
                    });
                }
            });
        });
        return Ok(w.finish());
    }

    let target = resolve_browsable_dir(path);
    let canonical = fs::canonicalize(&target).unwrap_or(target);
    let read_dir =
        fs::read_dir(&canonical).map_err(|e| format!("read_dir {}: {e}", canonical.display()))?;

    let mut entries: Vec<(bool, String, String, u64)> = Vec::new();
    for item in read_dir.flatten() {
        let p = item.path();
        let name = item.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let meta = item.metadata().ok();
        let is_dir = meta.as_ref().is_some_and(fs::Metadata::is_dir);
        let size = meta.as_ref().map_or(0, fs::Metadata::len);
        entries.push((is_dir, name, clean_display_path(&p), size));
    }
    entries.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase()))
    });

    let parent = match canonical.parent() {
        Some(p) if p != canonical => clean_display_path(p),
        _ => {
            #[cfg(windows)]
            {
                "__DRIVES__".to_string()
            }
            #[cfg(not(windows))]
            {
                String::new()
            }
        }
    };
    let canon_str = clean_display_path(&canonical);

    let mut w = JsonWriter::new();
    w.object(|o| {
        o.field("path", canon_str.as_str());
        o.field("parent", parent.as_str());
        o.field_array("entries", |a| {
            for (is_dir, name, full_path, size) in &entries {
                a.elem_object(|eo| {
                    eo.field("name", name.as_str());
                    eo.field("path", full_path.as_str());
                    eo.field("isDir", *is_dir);
                    eo.field("size", *size);
                });
            }
        });
    });
    Ok(w.finish())
}

/// Locates the bundled or workspace `templates/` directory across installed and dev layouts.
pub fn resolve_templates_dir(configured: Option<&Path>) -> Option<PathBuf> {
    if let Some(dir) = configured
        && dir.is_dir()
    {
        return Some(dir.to_path_buf());
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(exe_dir) = exe.parent()
    {
        for rel in ["templates", "resources/templates", "../Resources/templates"] {
            let cand = exe_dir.join(rel);
            if cand.is_dir() {
                return Some(cand);
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for rel in [
            "templates",
            "../templates",
            "../../templates",
            "../../../templates",
        ] {
            let cand = cwd.join(rel);
            if cand.is_dir() {
                return Some(cand);
            }
        }
    }
    None
}

/// Lists all available bundled project templates (`templates/*/project.quark.json`).
pub fn list_templates_json(configured: Option<&Path>) -> String {
    let mut items: Vec<(String, String, String, String, String, String)> = Vec::new();
    if let Some(dir) = resolve_templates_dir(configured)
        && let Ok(entries) = fs::read_dir(&dir)
    {
        let mut subdirs: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        subdirs.sort();
        for sub in subdirs {
            let proj_path = sub.join("project.quark.json");
            if !proj_path.is_file() {
                continue;
            }
            let Ok(raw) = fs::read_to_string(&proj_path) else {
                continue;
            };
            let Ok(proj) = quark_project::QuarkProject::from_json_str(&raw) else {
                continue;
            };
            let id = sub
                .file_name()
                .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
            let clean_path = fs::canonicalize(&proj_path).map_or_else(
                |_| clean_display_path(&proj_path),
                |c| clean_display_path(&c),
            );
            items.push((
                id,
                proj.meta.name,
                proj.meta.description,
                proj.settings.standard,
                proj.settings.aspect,
                clean_path,
            ));
        }
    }

    let mut w = JsonWriter::new();
    w.object(|o| {
        o.field_array("templates", |a| {
            for (id, name, description, standard, aspect, path) in &items {
                a.elem_object(|to| {
                    to.field("id", id.as_str());
                    to.field("name", name.as_str());
                    to.field("description", description.as_str());
                    to.field("standard", standard.as_str());
                    to.field("aspect", aspect.as_str());
                    to.field("path", path.as_str());
                });
            }
        });
    });
    w.finish()
}

/// Loads a `.quark.json` project file and resolves relative asset paths against its directory.
/// When `redirect_outputs` is `true` (for read-only bundled templates), redirects `outputDir`
/// and `isoPath` into the user's writable `<Documents>/QuarkDVD/<template_id>/` folder.
pub fn load_project_resolved(path: &Path, redirect_outputs: bool) -> Result<String, String> {
    let raw = load_text_file(path)?;
    let mut proj = quark_project::QuarkProject::from_json_str(&raw)?;
    let base_dir = path.parent().unwrap_or_else(|| Path::new("."));

    proj.resolve_paths(base_dir);
    if redirect_outputs {
        let slug = base_dir.file_name().map_or_else(
            || "template".to_string(),
            |s| s.to_string_lossy().into_owned(),
        );
        let out_root = default_user_dir().join("QuarkDVD").join(&slug);
        proj.settings.output_dir = clean_display_path(&out_root.join("build"));
        proj.settings.iso_path = clean_display_path(&out_root.join(format!("{slug}.iso")));
    }

    Ok(proj.to_json_pretty())
}

/// Look for exact filenames under one user-selected folder. Directory symlinks are
/// intentionally left out to avoid escaping that folder or traversing a cycle.
pub(crate) fn find_relink_candidates(folder: &Path, paths: &[&str]) -> Result<String, String> {
    let root = folder
        .canonicalize()
        .map_err(|e| format!("Open {}: {e}", folder.display()))?;
    let filename = |p: &str| p.rsplit(['/', '\\']).next().unwrap_or("").to_lowercase();
    let mut matches: std::collections::BTreeMap<_, Vec<String>> =
        paths.iter().map(|p| (filename(p), vec![])).collect();
    let mut pending = vec![root.clone()];
    let mut unreadable = 0usize;
    while let Some(dir) = pending.pop() {
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if dir == root => return Err(format!("Read {}: {e}", dir.display())),
            Err(_) => {
                unreadable += 1;
                continue;
            }
        };
        for entry in entries {
            let Ok(entry) = entry else {
                unreadable += 1;
                continue;
            };
            let Ok(kind) = entry.file_type() else {
                unreadable += 1;
                continue;
            };
            if kind.is_dir() {
                pending.push(entry.path());
            } else if let Some(candidates) =
                matches.get_mut(&entry.file_name().to_string_lossy().to_lowercase())
                && (kind.is_file() || (kind.is_symlink() && entry.path().is_file()))
            {
                candidates.push(clean_display_path(&entry.path()));
            }
        }
    }
    for options in matches.values_mut() {
        options.sort();
    }
    let mut w = JsonWriter::new();
    w.object(|o| {
        o.field("unreadable", unreadable);
        o.field_array("files", |a| {
            for p in paths {
                a.elem_object(|r| {
                    r.field("path", *p);
                    r.field("candidates", &matches[&filename(p)]);
                });
            }
        });
    });
    Ok(w.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relocation_search_retains_duplicates_and_accepts_both_path_separators() {
        let root = std::env::temp_dir().join(format!("quark-relink-{}", std::process::id()));
        for dir in ["a", "b"] {
            fs::create_dir_all(root.join(dir)).unwrap();
            fs::write(root.join(dir).join("Clip.M2V"), []).unwrap();
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(&root, root.join("a/loop")).unwrap();
        let report =
            find_relink_candidates(&root, &[r"Z:\offline\CLIP.m2v", "/old/missing.sup"]).unwrap();
        let parsed = quark_json::parse_json(&report).unwrap();
        let files = parsed.get_array("files").unwrap();
        assert_eq!(files[0].get_array("candidates").unwrap().len(), 2);
        assert_eq!(files[1].get_array("candidates").unwrap().len(), 0);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn clean_display_path_strips_windows_verbatim_prefixes() {
        assert_eq!(
            clean_display_path(Path::new(r"\\?\C:\Users\sam\video.m2v")),
            r"C:\Users\sam\video.m2v"
        );
        assert_eq!(
            clean_display_path(Path::new(r"\\?\UNC\server\share\disc.iso")),
            r"\\server\share\disc.iso"
        );
        assert_eq!(
            clean_display_path(Path::new("/home/sam/disc.iso")),
            "/home/sam/disc.iso"
        );
    }

    #[test]
    fn list_dir_handles_nonexistent_default_file_gracefully() {
        let json =
            list_dir_entries_json(Path::new("./definitely_missing_project_12345.quark.json"))
                .unwrap();
        assert!(json.contains("\"entries\":["));
    }

    #[test]
    fn discovers_and_resolves_bundled_templates() {
        let json = list_templates_json(None);
        let parsed = quark_json::parse_json(&json).unwrap();
        let arr = parsed.get_array("templates").unwrap();
        assert_eq!(arr.len(), 4);
        let first_path = arr[0].get_str("path").unwrap();
        let resolved = load_project_resolved(Path::new(first_path), true).unwrap();
        assert!(!resolved.contains("../assets/"));
        assert!(resolved.contains("QuarkDVD"));
    }
}
