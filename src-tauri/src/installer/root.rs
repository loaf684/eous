use std::fs;
use std::path::{Path, PathBuf};

/// Archives rarely nest mods deeper than this; the limit keeps pathological
/// trees from turning installation into a full-drive walk.
const MAX_SEARCH_DEPTH: usize = 6;

const JUNK_DIRS: &[&str] = &[".git", ".svn", "__MACOSX", "$RECYCLE.BIN"];
const JUNK_FILES: &[&str] = &[".ds_store", "thumbs.db", "desktop.ini"];

/// Find mod roots inside an extracted archive.
///
/// A folder that directly contains at least one `.ini` is a mod root. Nested
/// folders beneath a root are treated as part of that mod, while wrapper
/// folders without an INI are descended into — which is what makes archives
/// containing several mods work.
///
/// One outfit often ships as sibling part folders (`body/`, `face/`, `hair/`),
/// each with its own INI. Those collapse back into their shared wrapper so the
/// outfit installs as one Mods folder instead of one entry per part.
pub fn find_mod_roots(content: &Path) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    visit(content, 0, &mut roots);
    roots.sort();
    collapse_parts(roots, content)
}

/// Folder names that describe one part of a model rather than a mod. Archives
/// name these folders after the body part, and Chinese ones glue the Chinese
/// word onto the English one (`面部face`), so only the trailing ASCII word is
/// compared. The match is the whole word, never a substring: `FaceSwap` is a
/// mod, `face` is a part.
const PART_WORDS: &[&str] = &[
    "body", "face", "hair", "head", "eyes", "mouth", "teeth", "tongue", "ears", "horns", "wings",
    "tail", "weapon", "weapons", "glow", "outfit", "clothes", "dress", "skirt", "legs", "leg",
    "arms", "arm", "hands", "hand", "feet", "shoes", "boots", "stockings", "accessories",
    "accessory", "bangs", "eyebrows", "eyelashes", "mask", "cape", "coat", "hat", "glasses",
    "extra", "extras", "ui", "icon", "icons", "fx", "vfx", "effect", "effects", "outline",
    "shader", "shaders",
];

fn describes_a_part(name: &str) -> bool {
    let bytes = name.as_bytes();
    let mut start = bytes.len();
    while start > 0 && bytes[start - 1].is_ascii_alphabetic() {
        start -= 1;
    }
    let word = &name[start..];
    !word.is_empty() && PART_WORDS.iter().any(|part| word.eq_ignore_ascii_case(part))
}

/// A folder that holds one part of a multi-folder outfit. Either the folder
/// itself names the part (`body/1.ini`, `面部face/Face.ini`, `hair/`), or its INI
/// is named after the folder (`body/body.ini`, `Glow/glow.ini`). A standalone
/// mod is named after itself and its INI follows (`ModA/mod.ini`), so packs
/// still split per mod.
fn is_part_folder(dir: &Path) -> bool {
    let Some(folder_name) = dir.file_name() else {
        return false;
    };
    let folder_name = folder_name.to_string_lossy();

    if describes_a_part(&folder_name) {
        return true;
    }

    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };

    entries.flatten().any(|entry| {
        let is_file = entry
            .file_type()
            .map(|file_type| file_type.is_file())
            .unwrap_or(false);
        if !is_file {
            return false;
        }

        let path = entry.path();
        let is_ini = path
            .extension()
            .map(|extension| extension.to_string_lossy().eq_ignore_ascii_case("ini"))
            .unwrap_or(false);

        is_ini
            && path
                .file_stem()
                .map(|stem| stem.to_string_lossy().eq_ignore_ascii_case(&folder_name))
                .unwrap_or(false)
    })
}

/// Replace runs of part folders that share a parent with that parent. The parent
/// is the archive root when the parts sit at the top of the archive, which makes
/// the installer name the folder after the archive itself. A parent that also
/// holds a standalone mod keeps every folder separate, so nothing is dragged
/// into, or out of, another mod's folder.
///
/// `roots` is sorted, so children of one parent are contiguous.
///
/// Only collapses when a parent holds at least two sibling part folders, the
/// parent stays within `content` (never escaping a dropped source folder to its
/// parent directory), and at least one sibling explicitly names a part (so a
/// multi-mod pack like `Ellen/Ellen.ini` + `Nicole/Nicole.ini` stays separate).
fn collapse_parts(roots: Vec<PathBuf>, content: &Path) -> Vec<PathBuf> {
    let mut collapsed: Vec<PathBuf> = Vec::with_capacity(roots.len());
    let mut start = 0;

    while start < roots.len() {
        let parent = roots[start].parent();
        let mut end = start + 1;
        while end < roots.len() && roots[end].parent() == parent {
            end += 1;
        }

        let group = &roots[start..end];
        let parent_in_bounds = parent.map_or(false, |parent| parent.starts_with(content));
        let has_named_part = group.iter().any(|root| {
            root.file_name()
                .map(|name| describes_a_part(&name.to_string_lossy()))
                .unwrap_or(false)
        });
        let all_parts = group.len() >= 2
            && parent_in_bounds
            && has_named_part
            && group.iter().all(|root| is_part_folder(root));

        match parent {
            Some(parent) if all_parts => collapsed.push(parent.to_path_buf()),
            _ => collapsed.extend_from_slice(group),
        }

        start = end;
    }

    collapsed
}

fn visit(dir: &Path, depth: usize, roots: &mut Vec<PathBuf>) {
    if depth > MAX_SEARCH_DEPTH {
        return;
    }

    if has_ini_file(dir) {
        roots.push(dir.to_path_buf());
        return;
    }

    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };

    let mut subdirs: Vec<PathBuf> = entries
        .flatten()
        .filter(|entry| {
            entry
                .file_type()
                .map(|file_type| file_type.is_dir())
                .unwrap_or(false)
        })
        .map(|entry| entry.path())
        .filter(|path| {
            let name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string();
            !name.starts_with('.') && !JUNK_DIRS.iter().any(|junk| name.eq_ignore_ascii_case(junk))
        })
        .collect();

    subdirs.sort();
    for subdir in subdirs {
        visit(&subdir, depth + 1, roots);
    }
}

pub fn has_ini_file(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };

    entries.flatten().any(|entry| {
        let is_file = entry
            .file_type()
            .map(|file_type| file_type.is_file())
            .unwrap_or(false);
        if !is_file {
            return false;
        }

        let name = entry.file_name().to_string_lossy().to_string();
        if JUNK_FILES
            .iter()
            .any(|junk| name.eq_ignore_ascii_case(junk))
        {
            return false;
        }

        entry
            .path()
            .extension()
            .map(|extension| extension.to_string_lossy().eq_ignore_ascii_case("ini"))
            .unwrap_or(false)
    })
}

/// True when `name` is an OS/VCS junk directory that should not be copied into
/// an installed mod folder.
pub fn is_junk_dir(name: &str) -> bool {
    JUNK_DIRS.iter().any(|junk| name.eq_ignore_ascii_case(junk))
}

/// True when `name` is an OS thumbnail/metadata file that should not be copied
/// into an installed mod folder. `.zzmm.json` is preserved.
pub fn is_junk_file(name: &str) -> bool {
    JUNK_FILES
        .iter()
        .any(|junk| name.eq_ignore_ascii_case(junk))
}

/// Remove packaging noise before installing so it does not end up inside the mod.
pub fn clean_junk(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };

        if file_type.is_dir() {
            if name.eq_ignore_ascii_case("__MACOSX") {
                let _ = fs::remove_dir_all(&path);
            } else {
                clean_junk(&path);
            }
        } else if file_type.is_file()
            && JUNK_FILES
                .iter()
                .any(|junk| name.eq_ignore_ascii_case(junk))
        {
            let _ = fs::remove_file(&path);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    fn temp_dir() -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("zzmm-root-test-{}-{unique}", std::process::id()));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn write_file(path: &Path, contents: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent");
        }
        fs::write(path, contents).expect("write file");
    }

    #[test]
    fn finds_multiple_mods_under_a_wrapper() {
        let root = temp_dir();
        write_file(&root.join("Pack/ModA/mod.ini"), "");
        write_file(&root.join("Pack/ModA/textures/extra.ini"), "");
        write_file(&root.join("Pack/ModB/mod.ini"), "");
        write_file(&root.join("Pack/readme.txt"), "");

        let roots = find_mod_roots(&root);
        assert_eq!(roots.len(), 2);
        assert!(roots.iter().any(|path| path.ends_with("ModA")));
        assert!(roots.iter().any(|path| path.ends_with("ModB")));

        fs::remove_dir_all(&root).ok();
    }

    /// One outfit shipped as sibling part folders (`body/`, `face/`, `Glow/`,
    /// `hair/`) is one mod, not four.
    #[test]
    fn part_folders_collapse_into_their_wrapper() {
        let root = temp_dir();
        let wrapper = root.join("Trigger With Face [MingChen]_RESTORED");
        write_file(&wrapper.join("body/body.ini"), "");
        write_file(&wrapper.join("body/bodyA.ib"), "");
        write_file(&wrapper.join("face/face.ini"), "");
        write_file(&wrapper.join("Glow/glow.ini"), "");
        write_file(&wrapper.join("hair/hair.ini"), "");

        assert_eq!(find_mod_roots(&root), vec![wrapper]);

        fs::remove_dir_all(&root).ok();
    }

    /// Chinese archives name the part folder after the part while the INI inside
    /// keeps its own name (`body/1.ini`, `面部face/Face.ini`), so matching the INI
    /// against the folder would split one outfit into a `body` mod and a
    /// `面部face` mod. The archive this comes from installs as one folder.
    #[test]
    fn part_folders_whose_inis_are_named_differently_still_collapse() {
        let root = temp_dir();
        let wrapper = root.join("SunbringerMod(Eldreda)_Unfinished");
        write_file(&wrapper.join("body/1.ini"), "");
        write_file(&wrapper.join("body/body1A.ib"), "");
        write_file(&wrapper.join("面部face/Face.ini"), "");
        write_file(&wrapper.join("面部face/face.dds"), "");

        assert_eq!(find_mod_roots(&root), vec![wrapper]);

        fs::remove_dir_all(&root).ok();
    }

    /// The part vocabulary is matched as a whole word, so a pack whose folders
    /// are named after their mods still installs as several mods.
    #[test]
    fn a_pack_of_named_mods_does_not_collapse() {
        let root = temp_dir();
        let wrapper = root.join("Pack");
        write_file(&wrapper.join("Faceless Outfit/mod.ini"), "");
        write_file(&wrapper.join("FaceSwap/mod.ini"), "");
        write_file(&wrapper.join("body_2/mod.ini"), "");

        let roots = find_mod_roots(&root);
        assert_eq!(roots.len(), 3, "{roots:?}");
        assert!(roots.iter().any(|path| path.ends_with("FaceSwap")));
        assert!(roots.iter().any(|path| path.ends_with("body_2")));

        fs::remove_dir_all(&root).ok();
    }

    /// The same folders with no wrapper at all still land as one mod, named
    /// after the archive by the installer.
    #[test]
    fn part_folders_at_the_archive_root_collapse_to_the_archive_root() {
        let root = temp_dir();
        write_file(&root.join("body/body.ini"), "");
        write_file(&root.join("face/face.ini"), "");

        assert_eq!(find_mod_roots(&root), vec![root.clone()]);

        fs::remove_dir_all(&root).ok();
    }

    /// A part folder beside a standalone mod keeps both separate: collapsing
    /// would drag one mod's files into the other's folder.
    #[test]
    fn parts_beside_a_standalone_mod_stay_separate() {
        let root = temp_dir();
        let wrapper = root.join("Pack");
        write_file(&wrapper.join("body/body.ini"), "");
        write_file(&wrapper.join("Other/mod.ini"), "");

        assert_eq!(
            find_mod_roots(&root),
            vec![wrapper.join("Other"), wrapper.join("body")]
        );

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn archive_root_can_be_the_mod_root() {
        let root = temp_dir();
        write_file(&root.join("mod.ini"), "");
        write_file(&root.join("textures/extra.ini"), "");

        let roots = find_mod_roots(&root);
        assert_eq!(roots, vec![root.clone()]);

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn ignores_junk_and_empty_archives() {
        let root = temp_dir();
        fs::create_dir_all(root.join("__MACOSX")).expect("junk dir");
        write_file(&root.join("readme.txt"), "");

        assert!(find_mod_roots(&root).is_empty());

        clean_junk(&root);
        assert!(!root.join("__MACOSX").exists());

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn nested_ini_under_a_mod_root_is_the_same_mod() {
        let root = temp_dir();
        write_file(&root.join("ModA/mod.ini"), "");
        write_file(&root.join("ModA/sub/inner.ini"), "");
        write_file(&root.join("ModA/sub/deep/deeper.ini"), "");
        write_file(&root.join("Wrapper/ModB/mod.ini"), "");

        let roots = find_mod_roots(&root);

        assert_eq!(
            roots,
            vec![root.join("ModA"), root.join("Wrapper/ModB")],
            "a mod root absorbs its own subfolders"
        );

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn junk_and_hidden_directories_are_never_scanned() {
        let root = temp_dir();
        write_file(&root.join("__MACOSX/ModA/mod.ini"), "");
        write_file(&root.join(".git/ModB/mod.ini"), "");
        write_file(&root.join(".hidden/ModC/mod.ini"), "");
        write_file(&root.join("$RECYCLE.BIN/ModD/mod.ini"), "");
        write_file(&root.join("Pack/.svn/ModE/mod.ini"), "");
        write_file(&root.join("Pack/ModF/mod.ini"), "");

        assert_eq!(find_mod_roots(&root), vec![root.join("Pack/ModF")]);

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_directory_named_like_an_ini_is_not_a_mod_root() {
        let root = temp_dir();
        fs::create_dir_all(root.join("ModA/Sub.ini")).expect("fake ini dir");
        write_file(&root.join("ModA/readme.txt"), "");

        assert!(!has_ini_file(&root.join("ModA")));
        assert!(find_mod_roots(&root).is_empty());

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn ini_detection_is_extension_only_and_case_insensitive() {
        let root = temp_dir();
        write_file(&root.join("Upper/MOD.INI"), "");
        write_file(&root.join("Lower/Mod.Ini"), "");
        write_file(&root.join("Lookalike/mod.ini.bak"), "");
        write_file(&root.join("Lookalike/notes.txt"), "");
        write_file(&root.join("Lookalike/ini"), "");

        assert_eq!(
            find_mod_roots(&root),
            vec![root.join("Lower"), root.join("Upper")]
        );

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn scanning_stays_bounded_but_finds_reasonably_nested_mods() {
        let root = temp_dir();
        let shallow = root.join("a/b/c");
        write_file(&shallow.join("mod.ini"), "");
        let deep: PathBuf = (0..12).fold(root.clone(), |path, _| path.join("wrap"));
        write_file(&deep.join("mod.ini"), "");

        assert_eq!(
            find_mod_roots(&root),
            vec![shallow],
            "deep wrapper chains are guarded against"
        );

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_missing_path_is_not_a_mod_root() {
        let missing = temp_dir().join("never-created");

        assert!(!has_ini_file(&missing));
        assert!(find_mod_roots(&missing).is_empty());
    }

    #[test]
    fn clean_junk_recurses_and_keeps_ordinary_files() {
        let root = temp_dir();
        write_file(&root.join("ModA/mod.ini"), "x");
        write_file(&root.join("ModA/textures/thumbs.db"), "");
        write_file(&root.join("ModA/textures/.DS_Store"), "");
        write_file(&root.join("ModA/Sub/desktop.ini"), "");
        write_file(&root.join("ModA/Sub/__MACOSX/resource.frk"), "");
        write_file(&root.join("ModA/Sub/keep.txt"), "");

        clean_junk(&root);

        assert!(!root.join("ModA/textures/thumbs.db").exists());
        assert!(!root.join("ModA/textures/.DS_Store").exists());
        assert!(!root.join("ModA/Sub/desktop.ini").exists());
        assert!(!root.join("ModA/Sub/__MACOSX").exists());
        assert!(root.join("ModA/mod.ini").exists());
        assert!(root.join("ModA/Sub/keep.txt").exists());

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn single_folder_never_escapes_and_named_pack_never_collapses_and_desktop_ini_ignored() {
        let root = temp_dir();

        // desktop.ini alone is NOT a mod INI.
        let win_folder = root.join("WinFolder");
        write_file(&win_folder.join("desktop.ini"), "[.ShellClassInfo]\n");
        assert!(!has_ini_file(&win_folder));
        assert!(find_mod_roots(&win_folder).is_empty());

        // Dropping a single mod folder whose INI shares its folder name must
        // stay at that folder and NEVER escape up to its parent.
        let single = root.join("Ellen");
        write_file(&single.join("Ellen.ini"), "[TextureOverride]\n");
        assert_eq!(find_mod_roots(&single), vec![single.clone()]);

        // A multi-mod character pack (`Ellen/Ellen.ini` + `Nicole/Nicole.ini`)
        // must remain two separate mods, NOT collapse into `Pack`.
        let pack = root.join("Pack");
        write_file(&pack.join("Ellen/Ellen.ini"), "[TextureOverride]\n");
        write_file(&pack.join("Nicole/Nicole.ini"), "[TextureOverride]\n");
        assert_eq!(
            find_mod_roots(&pack),
            vec![pack.join("Ellen"), pack.join("Nicole")]
        );

        fs::remove_dir_all(&root).ok();
    }
}
