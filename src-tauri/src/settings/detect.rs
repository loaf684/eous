use std::collections::HashSet;
use std::env;
use std::path::{Path, PathBuf};

use crate::games::{self, GameProfile};
use crate::settings::model::DetectedModsDir;
use crate::settings::paths::inspect_mods_dir;

struct CandidateRoot {
    path: PathBuf,
    label: String,
}

/// Look for Mods folders of every supported importer in the XXMI Launcher and
/// standalone loader locations.
///
/// This deliberately probes a fixed list instead of walking whole drives: a
/// recursive search would be slow and could touch folders the user did not
/// expect the manager to open.
pub fn find_installs() -> Vec<DetectedModsDir> {
    let mut seen_paths: HashSet<String> = HashSet::new();
    let mut found = Vec::new();

    for root in candidate_roots() {
        if !root.path.is_dir() {
            continue;
        }

        for mods_dir in mods_dirs_under(&root.path) {
            if !mods_dir.is_dir() {
                continue;
            }

            // Canonicalising resolves symlinks/junctions so the same folder is
            // not listed twice (e.g. env-var path vs. drive-level path).
            let dedupe_key = std::fs::canonicalize(&mods_dir)
                .unwrap_or_else(|_| mods_dir.clone())
                .to_string_lossy()
                .to_lowercase();
            if !seen_paths.insert(dedupe_key) {
                continue;
            }

            let state = inspect_mods_dir(&mods_dir);
            let relative = mods_dir
                .strip_prefix(&root.path)
                .map(|path| path.to_string_lossy().replace('\\', " / "))
                .unwrap_or_default();

            let profile = importer_of(&mods_dir);
            let label = match (profile, relative.is_empty()) {
                (Some(profile), true) => profile.game.to_string(),
                (Some(profile), false) => {
                    format!("{} · {}", profile.game, relative)
                }
                (None, true) => root.label.clone(),
                (None, false) => format!("{} · {}", root.label, relative),
            };

            found.push(DetectedModsDir {
                path: mods_dir.to_string_lossy().to_string(),
                label,
                source: source_for(&mods_dir, profile).to_string(),
                game: profile.map(|profile| profile.id.to_string()).unwrap_or_default(),
                mod_count: state.mod_count,
                disabled_count: state.disabled_count,
            });
        }
    }

    // Prefer launcher-managed installs, then richer folders, then path order.
    found.sort_by(|a, b| {
        source_rank(&a.source)
            .cmp(&source_rank(&b.source))
            .then_with(|| b.mod_count.cmp(&a.mod_count))
            .then_with(|| a.path.to_lowercase().cmp(&b.path.to_lowercase()))
    });

    found
}

/// The importer a Mods folder belongs to, read from its own path
/// (`…\XXMI Launcher\SRMI\Mods`, `…\ZZMI\Mods`).
fn importer_of(mods_dir: &Path) -> Option<&'static GameProfile> {
    for component in mods_dir.components().rev().skip(1) {
        let name = component.as_os_str().to_string_lossy();
        if let Some(profile) = games::by_id(&name) {
            return Some(profile);
        }
        // The first ZZMI builds used `ZZZ` for the loader folder.
        if name.eq_ignore_ascii_case("ZZZ") {
            return games::by_id("ZZMI");
        }
    }

    None
}

fn candidate_roots() -> Vec<CandidateRoot> {
    let mut roots = Vec::new();

    // Per-user / launcher-managed locations.
    for variable in [
        "LOCALAPPDATA",
        "APPDATA",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "USERPROFILE",
    ] {
        let Some(base) = env::var_os(variable) else {
            continue;
        };
        let base = PathBuf::from(base);

        for name in ["XXMI Launcher", "XXMI"] {
            roots.push(CandidateRoot {
                path: base.join(name),
                label: name.to_string(),
            });
        }

        // A manually deployed loader keeps `Mods` under its own folder.
        for profile in games::all() {
            roots.push(CandidateRoot {
                path: base.join(profile.id),
                label: profile.id.to_string(),
            });
        }
    }

    // Drive-level installs, C: through Z:. Each probe is a single metadata call.
    for letter in 'C'..='Z' {
        for subdir in [None, Some("Games"), Some("Modding")] {
            for name in ["XXMI Launcher", "XXMI"] {
                let mut path = PathBuf::from(format!("{letter}:\\"));
                if let Some(subdir) = subdir {
                    path.push(subdir);
                }
                path.push(name);

                roots.push(CandidateRoot {
                    path,
                    label: name.to_string(),
                });
            }

            for profile in games::all() {
                let mut path = PathBuf::from(format!("{letter}:\\"));
                if let Some(subdir) = subdir {
                    path.push(subdir);
                }
                path.push(profile.id);

                roots.push(CandidateRoot {
                    path,
                    label: profile.id.to_string(),
                });
            }
        }
    }

    // Keep only the first occurrence of each candidate root.
    let mut seen = HashSet::new();
    roots.retain(|root| seen.insert(root.path.to_string_lossy().to_lowercase()));
    roots
}

/// Every Mods folder an XXMI root can contain: the launcher's per-importer
/// instances (`<root>\<ID>\Mods`), a loader's own `Mods`, and the legacy
/// `<root>\ZZZ\Mods` layout.
fn mods_dirs_under(root: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::with_capacity(games::all().len() + 2);
    dirs.push(root.join("Mods"));
    for profile in games::all() {
        dirs.push(games::mods_dir_under(root, profile.id));
    }
    dirs.push(root.join("ZZZ").join("Mods"));
    dirs
}

fn source_for(path: &Path, profile: Option<&GameProfile>) -> &'static str {
    let lower = path.to_string_lossy().to_lowercase();

    if lower.contains("xxmi launcher") {
        "xxmi-launcher"
    } else if lower.contains("xxmi") {
        "xxmi"
    } else if profile.is_some() {
        profile.map(|profile| profile.id).unwrap_or("mods-folder")
    } else {
        "mods-folder"
    }
}

fn source_rank(source: &str) -> u8 {
    match source {
        "xxmi-launcher" => 0,
        "xxmi" => 1,
        "mods-folder" => 3,
        _ => 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_importer_of_a_mods_folder_is_read_from_its_path() {
        let launcher = Path::new("C:\\Users\\me\\AppData\\Roaming\\XXMI Launcher");

        let found = importer_of(&games::mods_dir_under(launcher, "SRMI"));
        assert_eq!(found.map(|profile| profile.id), Some("SRMI"));

        let manual = Path::new("D:\\ZZMI\\Mods");
        assert_eq!(importer_of(manual).map(|profile| profile.id), Some("ZZMI"));

        // A legacy loader folder still resolves to the Zenless profile.
        let legacy = Path::new("C:\\XXMI Launcher\\ZZZ\\Mods");
        assert_eq!(importer_of(legacy).map(|profile| profile.id), Some("ZZMI"));

        let loose = Path::new("E:\\MyMods");
        assert!(importer_of(loose).is_none());
    }

    #[test]
    fn every_importer_gets_a_probed_mods_folder() {
        let root = Path::new("C:\\XXMI Launcher");
        let dirs = mods_dirs_under(root);

        for profile in games::all() {
            assert!(
                dirs.contains(&games::mods_dir_under(root, profile.id)),
                "{} is not probed",
                profile.id
            );
        }
        assert!(dirs.contains(&root.join("Mods")));
        assert!(dirs.contains(&root.join("ZZZ").join("Mods")));
    }

    #[test]
    fn a_launcher_install_outranks_a_loose_folder() {
        assert!(source_rank("xxmi-launcher") < source_rank("zzmi"));
        assert!(source_rank("gimi") < source_rank("mods-folder"));
    }
}