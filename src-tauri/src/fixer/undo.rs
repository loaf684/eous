//! One restorable pre-fix snapshot per mod, under the app config folder.
//!
//! Upstream ZZZ-Mod-Fixer keeps every original it ever moved, named after the
//! second it was written (`DISABLED_BACKUP_<time>_<name>.txt`), so a mod fixed
//! after each game update leaves a pile of copies nobody can tell apart. Eous
//! instead keeps **at most one snapshot per mod**: `fixer_apply` captures the
//! bytes a run is about to overwrite into `<config>/fixer-undo/<ID>/<mod>/`,
//! and a later run on the same mod **replaces** that folder, so undo always
//! returns the mod to how it was right before the most recent fix, and the
//! storage never grows with the number of runs. The `<ID>` importer folder
//! keeps two games that both contain a mod of the same name apart.
//!
//! A snapshot folder is self-describing (`manifest.json` plus one `.bin` per
//! file) and is written as a whole:
//!
//! 1. bytes and manifest go into a hidden temp folder next to the final one;
//! 2. the previous snapshot folder is renamed to a backup name;
//! 3. the temp folder is renamed onto the final name;
//! 4. the backup is deleted.
//!
//! Step 3 is the atomic step, and a failure there renames the backup back, so a
//! crash or a full disk leaves either the old snapshot or the new one - never a
//! half-written one, and never a mod with no snapshot left to undo to.
//!
//! Stored files are indexed (`000.bin`, `001.bin`, ...) and named in the
//! manifest, so two INIs with the same file name in one mod (upstream's known
//! limitation) stay distinguishable.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::error::AppResult;
use crate::ini_parser::text;
use crate::util::unix_now;

/// Folder under the app config dir holding every mod's snapshot.
pub const UNDO_DIR: &str = "fixer-undo";

/// Manifest inside one snapshot folder.
const MANIFEST: &str = "manifest.json";

const SNAPSHOT_VERSION: u32 = 1;

/// Longest human-readable part of a snapshot folder name.
const NAME_LIMIT: usize = 40;

/// Distinguishes temp folders of two runs that start in the same second.
static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotManifest {
    #[serde(default = "snapshot_version")]
    pub version: u32,
    /// Mod folder: the first path component under the Mods folder.
    pub folder: String,
    /// Unix seconds the originals were read.
    pub captured_at: u64,
    /// In capture order; `stored` is the file inside this snapshot folder.
    pub files: Vec<SnapshotFile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotFile {
    /// Absolute INI path at capture time.
    pub ini_path: String,
    /// File inside the snapshot folder holding the original bytes.
    pub stored: String,
}

/// A snapshot found on disk, with the folder it lives in.
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub manifest: SnapshotManifest,
    pub dir: PathBuf,
}

impl Snapshot {
    /// Absolute path of the stored copy of one file.
    pub fn stored_path(&self, file: &SnapshotFile) -> PathBuf {
        self.dir.join(&file.stored)
    }
}

fn snapshot_version() -> u32 {
    SNAPSHOT_VERSION
}

/// `<config dir>/fixer-undo/<ID>`: one importer's snapshots. Keeping them in a
/// per-importer subfolder means two games that both contain a mod folder with
/// the same name never share or overwrite each other's undo snapshot.
pub fn dir_in(config_dir: &Path, game_id: &str) -> PathBuf {
    config_dir.join(UNDO_DIR).join(game_id)
}

/// Hand the pre-1.0.7 flat snapshots directly under `fixer-undo` to the default
/// game, once. Another game never adopts them. Moving each snapshot folder
/// under `<ID>/` means the flat entries are gone and cannot be adopted twice.
fn adopt_legacy(config_dir: &Path, game_id: &str) {
    if !game_id.eq_ignore_ascii_case(crate::games::DEFAULT_GAME) {
        return;
    }

    let target = dir_in(config_dir, game_id);
    if target.exists() {
        return;
    }

    let root = config_dir.join(UNDO_DIR);
    let Ok(entries) = fs::read_dir(&root) else {
        return;
    };

    let legacy: Vec<PathBuf> = entries
        .flatten()
        .filter(|entry| entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false))
        .map(|entry| entry.path())
        .filter(|dir| {
            !dir.file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with('.'))
        })
        // Only real snapshot folders; a stray folder is not adopted.
        .filter(|dir| read_manifest(dir).is_some())
        .collect();

    if legacy.is_empty() {
        return;
    }

    if let Err(error) = fs::create_dir_all(&target) {
        log::warn!(
            "Could not create the undo folder {} for {game_id}: {error}",
            target.display()
        );
        return;
    }

    let mut adopted = 0usize;
    for dir in legacy {
        let name = dir.file_name().unwrap_or_default().to_owned();
        match fs::rename(&dir, target.join(name)) {
            Ok(()) => adopted += 1,
            Err(error) => log::warn!(
                "Could not adopt the undo snapshot {} for {game_id}: {error}",
                dir.display()
            ),
        }
    }

    if adopted > 0 {
        log::info!("Adopted {adopted} shared undo snapshot(s) for {game_id}");
    }
}

/// Windows paths: case and separators do not tell two mods apart.
fn normalize(folder: &str) -> String {
    folder.replace('/', "\\").to_ascii_lowercase()
}

/// FNV-1a, so a folder name maps to the same snapshot folder on every run and
/// after every app update (unlike `std`'s hashers, whose algorithm is free to
/// change). Two mods with the same readable prefix still differ in the suffix.
fn fingerprint(value: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in value.as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Folder name of one mod's snapshot: a readable, filesystem-safe prefix plus a
/// stable fingerprint of the normalized folder, which makes the mapping a
/// one-to-one with no collisions in practice and no index to keep in sync.
fn key(folder: &str) -> String {
    let mut readable: String = folder
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '.' | '_') {
                character.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .take(NAME_LIMIT)
        .collect();
    if readable.is_empty() {
        readable.push_str("mod");
    }
    format!("{readable}-{:016x}", fingerprint(&normalize(folder)))
}

fn snapshot_dir(config_dir: &Path, game_id: &str, folder: &str) -> PathBuf {
    dir_in(config_dir, game_id).join(key(folder))
}

fn read_manifest(dir: &Path) -> Option<SnapshotManifest> {
    let raw = fs::read_to_string(dir.join(MANIFEST)).ok()?;
    serde_json::from_str(&raw).ok()
}

/// Builds one mod's snapshot, one file at a time, and replaces the previous one
/// on [`Writer::commit`]. Dropping it without committing removes everything it
/// wrote, so a failure never leaves a partial snapshot behind.
pub struct Writer {
    tmp: PathBuf,
    final_dir: PathBuf,
    manifest: SnapshotManifest,
    committed: bool,
}

impl Writer {
    pub fn begin(config_dir: &Path, game_id: &str, folder: &str, captured_at: u64) -> AppResult<Self> {
        adopt_legacy(config_dir, game_id);
        let parent = dir_in(config_dir, game_id);
        fs::create_dir_all(&parent)?;

        let tmp = parent.join(format!(
            ".tmp-{}-{}-{}",
            std::process::id(),
            unix_now(),
            TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp)?;

        Ok(Self {
            tmp,
            final_dir: snapshot_dir(config_dir, game_id, folder),
            manifest: SnapshotManifest {
                version: SNAPSHOT_VERSION,
                folder: folder.to_string(),
                captured_at,
                files: Vec::new(),
            },
            committed: false,
        })
    }

    /// Record one file's pre-fix bytes. The caller passes the bytes it read
    /// before rewriting, so they are exactly what an undo must put back.
    pub fn add(&mut self, ini_path: &str, bytes: &[u8]) -> AppResult<()> {
        let stored = format!("{:03}.bin", self.manifest.files.len());
        fs::write(self.tmp.join(&stored), bytes)?;
        self.manifest.files.push(SnapshotFile {
            ini_path: ini_path.to_string(),
            stored,
        });
        Ok(())
    }

    /// Replace this mod's snapshot with what was recorded. The previous
    /// snapshot is only *moved aside* until the new one is in place, and is
    /// renamed back when that fails, so a failed swap never costs the mod its
    /// only restorable snapshot. A snapshot with no files is discarded instead.
    pub fn commit(mut self) -> AppResult<()> {
        if self.manifest.files.is_empty() {
            return Ok(());
        }

        let json = serde_json::to_vec_pretty(&self.manifest)?;
        fs::write(self.tmp.join(MANIFEST), &json)?;

        let had_previous = self.final_dir.exists();
        let backup = self.tmp.with_extension("old");

        if had_previous {
            fs::rename(&self.final_dir, &backup)?;
        }

        if let Err(error) = fs::rename(&self.tmp, &self.final_dir) {
            if had_previous {
                if let Err(restore) = fs::rename(&backup, &self.final_dir) {
                    log::error!(
                        "Could not restore the previous undo snapshot at {}: {restore}",
                        self.final_dir.display()
                    );
                }
            }
            return Err(error.into());
        }

        self.committed = true;

        if had_previous {
            if let Err(error) = fs::remove_dir_all(&backup) {
                log::warn!(
                    "Could not delete the replaced undo snapshot {}: {error}",
                    backup.display()
                );
            }
        }

        Ok(())
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        if !self.committed {
            let _ = fs::remove_dir_all(&self.tmp);
        }
    }
}

/// The snapshot stored for one mod, if there is one.
pub fn load(config_dir: &Path, game_id: &str, folder: &str) -> Option<Snapshot> {
    adopt_legacy(config_dir, game_id);
    let dir = snapshot_dir(config_dir, game_id, folder);
    let manifest = read_manifest(&dir)?;
    Some(Snapshot { manifest, dir })
}

/// Every snapshot on disk, newest first. Folders without a readable manifest
/// (a leftover temp folder, a hand-broken snapshot) are ignored rather than
/// reported as restorable.
pub fn list(config_dir: &Path, game_id: &str) -> Vec<Snapshot> {
    adopt_legacy(config_dir, game_id);

    let mut found = Vec::new();
    let Ok(entries) = fs::read_dir(dir_in(config_dir, game_id)) else {
        return found;
    };

    for entry in entries.flatten() {
        if !entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
            continue;
        }
        let dir = entry.path();
        // A hidden folder is a leftover temp snapshot or the backup of one
        // being swapped in, never a saved snapshot of its own.
        if dir.file_name().is_some_and(|name| name.to_string_lossy().starts_with('.')) {
            continue;
        }
        if let Some(manifest) = read_manifest(&dir) {
            found.push(Snapshot { manifest, dir });
        }
    }

    found.sort_by(|left, right| right.manifest.captured_at.cmp(&left.manifest.captured_at));
    found
}

/// Drop one mod's snapshot. Removing what is not there is not an error.
pub fn discard(config_dir: &Path, game_id: &str, folder: &str) -> AppResult<()> {
    adopt_legacy(config_dir, game_id);
    match fs::remove_dir_all(snapshot_dir(config_dir, game_id, folder)) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

/// Keep only `kept` in one mod's snapshot, so a partial undo can be retried
/// without restoring (or claiming) the files that already came back. The stored
/// file names are unchanged, so the remaining entries stay valid.
pub fn retain(config_dir: &Path, game_id: &str, folder: &str, kept: &[SnapshotFile]) -> AppResult<()> {
    let Some(mut snapshot) = load(config_dir, game_id, folder) else {
        return Ok(());
    };

    snapshot.manifest.files = kept.to_vec();
    let json = serde_json::to_vec_pretty(&snapshot.manifest)?;
    text::write_atomic(&snapshot.dir.join(MANIFEST), &json)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The default importer, which is the one a legacy folder is adopted for.
    const GAME: &str = crate::games::DEFAULT_GAME;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "zzmm-fixer-undo-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    fn capture(config_dir: &Path, folder: &str, when: u64, files: &[(&str, &[u8])]) {
        let mut writer = Writer::begin(config_dir, GAME, folder, when).expect("begin");
        for (ini_path, bytes) in files {
            writer.add(ini_path, bytes).expect("add");
        }
        writer.commit().expect("commit");
    }

    #[test]
    fn capture_replaces_the_previous_snapshot_of_the_same_mod() {
        let dir = scratch("bounded");

        capture(&dir, "S11Mod", 100, &[("C:\\Mods\\S11Mod\\S11.ini", b"one\n")]);
        let first = load(&dir, GAME, "S11Mod").expect("first snapshot");
        assert_eq!(first.manifest.captured_at, 100);
        assert_eq!(fs::read(first.stored_path(&first.manifest.files[0])).expect("read"), b"one\n");

        // The second run touched a different file of the same mod; the snapshot
        // becomes *that* run's pre-fix state and the earlier copy is gone.
        capture(&dir, "S11Mod", 200, &[("C:\\Mods\\S11Mod\\Other.ini", b"two\n")]);
        assert_eq!(list(&dir, GAME).len(), 1, "one snapshot per mod, however often it is fixed");

        let second = load(&dir, GAME, "S11Mod").expect("second snapshot");
        assert_eq!(second.manifest.captured_at, 200);
        assert_eq!(second.manifest.files.len(), 1);
        assert_eq!(second.manifest.files[0].ini_path, "C:\\Mods\\S11Mod\\Other.ini");
        assert_eq!(fs::read(second.stored_path(&second.manifest.files[0])).expect("read"), b"two\n");

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn same_named_inis_in_one_mod_stay_distinguishable() {
        let dir = scratch("collision");
        capture(
            &dir,
            "Ellen Mod",
            10,
            &[
                ("C:\\Mods\\Ellen Mod\\body\\merged.ini", b"body\n"),
                ("C:\\Mods\\Ellen Mod\\hair\\merged.ini", b"hair\n"),
            ],
        );

        let snapshot = load(&dir, GAME, "Ellen Mod").expect("snapshot");
        assert_eq!(snapshot.manifest.files.len(), 2);
        assert_ne!(snapshot.manifest.files[0].stored, snapshot.manifest.files[1].stored);
        assert_eq!(fs::read(snapshot.stored_path(&snapshot.manifest.files[0])).expect("read"), b"body\n");
        assert_eq!(fs::read(snapshot.stored_path(&snapshot.manifest.files[1])).expect("read"), b"hair\n");

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_same_mod_always_maps_to_the_same_snapshot_folder() {
        assert_eq!(key("S11Mod"), key("s11mod"));
        assert_eq!(key("Mods\\Ellen"), key("mods/ellen"));
        assert_ne!(key("Mod Name"), key("Mod_Name"));

        // Readable, but never able to escape the undo folder or hit a Windows
        // device name (a trailing suffix always follows the prefix).
        let weird = key("..\\../../AUX");
        assert!(!weird.contains('/') && !weird.contains('\\') && !weird.contains(':'));
        assert!(!weird.ends_with('.'));

        let dir = scratch("keys");
        assert_eq!(snapshot_dir(&dir, GAME, "S11Mod").parent(), Some(dir_in(&dir, GAME).as_path()));
        assert_eq!(snapshot_dir(&dir, GAME, "s11mod"), snapshot_dir(&dir, GAME, "S11Mod"));
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn unreadable_snapshots_are_not_offered_and_can_be_discarded() {
        let dir = scratch("broken");
        capture(&dir, "Good", 1, &[("C:\\Mods\\Good\\g.ini", b"ok\n")]);

        let broken = dir_in(&dir, GAME).join("broken-0000");
        fs::create_dir_all(&broken).expect("dir");
        fs::write(broken.join(MANIFEST), "{ not json").expect("manifest");

        let found = list(&dir, GAME);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].manifest.folder, "Good");
        assert!(load(&dir, GAME, "Missing").is_none());

        discard(&dir, GAME, "Good").expect("discard");
        assert!(list(&dir, GAME).is_empty());
        discard(&dir, GAME, "Good").expect("discarding twice is fine");

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn retain_keeps_only_the_files_an_undo_still_owes() {
        let dir = scratch("retain");
        capture(
            &dir,
            "Mod",
            5,
            &[("C:\\Mods\\Mod\\a.ini", b"a\n"), ("C:\\Mods\\Mod\\b.ini", b"b\n")],
        );

        let snapshot = load(&dir, GAME, "Mod").expect("snapshot");
        let remaining = vec![snapshot.manifest.files[1].clone()];
        retain(&dir, GAME, "Mod", &remaining).expect("retain");

        let kept = load(&dir, GAME, "Mod").expect("snapshot");
        assert_eq!(kept.manifest.files, remaining);
        assert_eq!(kept.manifest.captured_at, 5, "the capture stays honest");
        assert_eq!(fs::read(kept.stored_path(&kept.manifest.files[0])).expect("read"), b"b\n");

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_writer_that_is_dropped_early_leaves_nothing_behind() {
        let dir = scratch("abandon");
        capture(&dir, "Mod", 1, &[("C:\\Mods\\Mod\\a.ini", b"old\n")]);

        let mut writer = Writer::begin(&dir, GAME, "Mod", 2).expect("begin");
        writer.add("C:\\Mods\\Mod\\a.ini", b"new\n").expect("add");
        drop(writer);

        // The earlier snapshot is untouched and no temp folder survives.
        let snapshot = load(&dir, GAME, "Mod").expect("snapshot");
        assert_eq!(snapshot.manifest.captured_at, 1);
        let entries: Vec<_> = fs::read_dir(dir_in(&dir, GAME))
            .expect("dir")
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(entries, vec![key("Mod")], "no temp folder is left behind");

        fs::remove_dir_all(&dir).ok();
    }

    /// An indexer or AV scanner holding a file inside the new snapshot makes the
    /// publishing rename fail after the previous snapshot has been moved aside.
    #[cfg(windows)]
    #[test]
    fn a_failed_swap_keeps_the_previous_snapshot() {
        use std::os::windows::fs::OpenOptionsExt;

        let dir = scratch("swap-failure");
        capture(&dir, "Mod", 1, &[("C:\\Mods\\Mod\\a.ini", b"old\n")]);

        let mut writer = Writer::begin(&dir, GAME, "Mod", 2).expect("begin");
        writer.add("C:\\Mods\\Mod\\a.ini", b"new\n").expect("add");

        let tmp = fs::read_dir(dir_in(&dir, GAME))
            .expect("undo dir")
            .flatten()
            .map(|entry| entry.path())
            .find(|path| path.to_string_lossy().contains(".tmp-"))
            .expect("temp folder");
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(tmp.join("000.bin"))
            .expect("hold the snapshot file open");

        assert!(writer.commit().is_err(), "the failed swap is reported");

        // Without the rollback the previous snapshot was deleted before the
        // failing rename, leaving the mod with nothing to undo to.
        let snapshot = load(&dir, GAME, "Mod").expect("the previous snapshot survives");
        assert_eq!(snapshot.manifest.captured_at, 1);
        assert_eq!(
            fs::read(snapshot.stored_path(&snapshot.manifest.files[0])).expect("read"),
            b"old\n"
        );

        drop(held);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn games_keep_separate_snapshots_for_a_mod_of_the_same_name() {
        let dir = scratch("per-game");

        let mut zzmi = Writer::begin(&dir, "ZZMI", "S11Mod", 100).expect("zzmi begin");
        zzmi.add("C:\\Mods\\S11Mod\\S11.ini", b"zzz\n").expect("add");
        zzmi.commit().expect("commit");

        let mut gimi = Writer::begin(&dir, "GIMI", "S11Mod", 200).expect("gimi begin");
        gimi.add("C:\\Mods\\S11Mod\\S11.ini", b"genshin\n").expect("add");
        gimi.commit().expect("commit");

        assert_ne!(dir_in(&dir, "ZZMI"), dir_in(&dir, "GIMI"));

        let zzmi_snapshot = load(&dir, "ZZMI", "S11Mod").expect("zzmi snapshot");
        let gimi_snapshot = load(&dir, "GIMI", "S11Mod").expect("gimi snapshot");
        assert_eq!(
            fs::read(zzmi_snapshot.stored_path(&zzmi_snapshot.manifest.files[0])).expect("read"),
            b"zzz\n"
        );
        assert_eq!(
            fs::read(gimi_snapshot.stored_path(&gimi_snapshot.manifest.files[0])).expect("read"),
            b"genshin\n"
        );

        // Dropping one game's snapshot leaves the other game's intact.
        discard(&dir, "ZZMI", "S11Mod").expect("discard");
        assert!(load(&dir, "ZZMI", "S11Mod").is_none());
        assert!(load(&dir, "GIMI", "S11Mod").is_some());

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_legacy_flat_snapshots_are_adopted_once_by_the_default_game() {
        let dir = scratch("legacy-undo");
        let legacy_dir = dir.join(UNDO_DIR).join(key("LegacyMod"));
        fs::create_dir_all(&legacy_dir).expect("legacy dir");
        fs::write(legacy_dir.join("000.bin"), b"orig\n").expect("bytes");
        let manifest = SnapshotManifest {
            version: SNAPSHOT_VERSION,
            folder: "LegacyMod".to_string(),
            captured_at: 42,
            files: vec![SnapshotFile {
                ini_path: "C:\\Mods\\LegacyMod\\a.ini".to_string(),
                stored: "000.bin".to_string(),
            }],
        };
        fs::write(
            legacy_dir.join(MANIFEST),
            serde_json::to_vec(&manifest).expect("manifest json"),
        )
        .expect("manifest");

        // Another game never sees or adopts the flat snapshot.
        assert!(list(&dir, "GIMI").is_empty());
        assert!(
            dir.join(UNDO_DIR).join(key("LegacyMod")).exists(),
            "the flat snapshot is left for the default game"
        );

        // The default game adopts it exactly once.
        let adopted = load(&dir, GAME, "LegacyMod").expect("adopted");
        assert_eq!(adopted.manifest.captured_at, 42);
        assert!(
            !dir.join(UNDO_DIR).join(key("LegacyMod")).exists(),
            "the flat entry is moved under the importer folder"
        );
        assert!(load(&dir, GAME, "LegacyMod").is_some(), "adopted once, never twice");
        assert_eq!(list(&dir, GAME).len(), 1);

        fs::remove_dir_all(&dir).ok();
    }
}
