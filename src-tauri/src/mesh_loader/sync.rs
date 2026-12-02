//! Keeping a saved toggle applied while 3DMigoto is running.
//!
//! 3DMigoto loads every `global persist $var` from `d3dx_user.ini` at start and
//! writes the file back from its in-memory values on exit and on F10
//! (`config_reload`). A value ZZMM writes while the game runs is therefore
//! clobbered at the loader's next save, which is why a toggle saved in the
//! panel used to be lost unless the game was closed first.
//!
//! This module watches that file after a save while the game process is alive.
//! It polls only the file's size and modified time (cheap, no file lock, no
//! inotify dependency), waits for a rewrite to settle so a half-written file is
//! never read, and re-merges *only the keys ZZMM owns* — every other line the
//! loader wrote is left byte-for-byte. Re-application is bounded per rewrite
//! burst: after [`REAPPLY_BOUND`] attempts in a row the watcher stops and says
//! so, so the app can never spin in a fight with the game.
//!
//! The final re-application lands after the loader's exit write, so the values
//! stay in the file with the game closed. A locked or read-only file is
//! reported as a terminal status instead of being retried silently.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use serde::Serialize;
use tauri::{AppHandle, Emitter};

use crate::error::{AppError, AppResult};
use crate::ini_parser::text::{self, Encoding};
use crate::mesh_loader::variants;

/// Emitted whenever the watcher re-applies values, gives up, or finishes.
pub const SYNC_EVENT: &str = "preview:toggles-sync";

/// How often the watcher looks at the file and the process list.
const POLL_INTERVAL: Duration = Duration::from_millis(400);
/// A write that has been quiet this long is considered complete.
const DEBOUNCE_MS: u64 = 350;
/// Quiet for this long starts a new rewrite burst, resetting the bound.
const BURST_GAP_MS: u64 = 5_000;
/// After the game exits, wait this long for its last write before finishing.
const EXIT_SETTLE_MS: u64 = 900;
/// Re-applications allowed in one rewrite burst.
pub const REAPPLY_BOUND: u32 = 3;

/// The game executables 3DMigoto/ZZMI runs inside. Compared case-insensitively.
#[cfg(windows)]
const GAME_EXECUTABLES: &[&str] = &["ZenlessZoneZero.exe"];

/// One `d3dx_user.ini` line this app is allowed to keep in place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnedKey {
    /// Lower-cased mod folder name (the store's folder key), so a reset can
    /// stop owning this mod's lines without guessing namespaces.
    pub folder: String,
    /// Full loader LHS, e.g. `$\mods\hatmod\hatmod.ini\show_hat`.
    pub key: String,
    /// The value the user chose.
    pub value: String,
}

/// What one save hands to the watcher: where to look and what to keep.
#[derive(Debug, Clone)]
pub struct TogglePlan {
    pub file: PathBuf,
    pub owned: Vec<OwnedKey>,
}

/// Status emitted to the panel. `state` is `applied`, `bound`, `locked` or
/// `done`; `message` is the visible explanation.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncStatus {
    pub file: String,
    pub state: &'static str,
    pub reapplications: u32,
    pub message: String,
}

/// One running watcher per `d3dx_user.ini`, shared by every mod saved while the
/// game is up. A later save for the same file adds its keys to the running
/// watcher instead of starting a second one that would fight the first.
#[derive(Default)]
pub struct SyncRegistry {
    files: HashMap<PathBuf, WatchEntry>,
}

struct WatchEntry {
    keys: Arc<Mutex<Vec<OwnedKey>>>,
    running: bool,
}

impl SyncRegistry {
    /// Add these keys to the file's watch set. Returns the shared set and
    /// whether a watcher thread must be spawned for it.
    fn join(&mut self, file: &Path, owned: &[OwnedKey]) -> (Arc<Mutex<Vec<OwnedKey>>>, bool) {
        if let Some(entry) = self.files.get_mut(file) {
            if entry.running {
                if let Ok(mut keys) = entry.keys.lock() {
                    merge_keys(&mut keys, owned);
                }
                return (entry.keys.clone(), false);
            }
        }

        let keys = Arc::new(Mutex::new(owned.to_vec()));
        self.files.insert(
            file.to_path_buf(),
            WatchEntry {
                keys: keys.clone(),
                running: true,
            },
        );
        (keys, true)
    }

    /// Mark the watcher for `file` as finished, if it is still this one. A save
    /// that arrived meanwhile keeps the entry (and its keys) for a new watcher.
    fn finish(&mut self, file: &Path, keys: &Arc<Mutex<Vec<OwnedKey>>>) {
        if let Some(entry) = self.files.get_mut(file) {
            if Arc::ptr_eq(&entry.keys, keys) {
                entry.running = false;
            }
        }
    }

    /// Stop owning one mod's lines, so a reset cannot be undone by a running
    /// watcher re-applying the values it just removed.
    pub fn forget_mod(&mut self, folder: &str) {
        for entry in self.files.values_mut() {
            if let Ok(mut keys) = entry.keys.lock() {
                keys.retain(|key| key.folder != folder);
            }
        }
    }
}

fn merge_keys(keys: &mut Vec<OwnedKey>, owned: &[OwnedKey]) {
    for key in owned {
        match keys
            .iter_mut()
            .find(|existing| existing.key.eq_ignore_ascii_case(&key.key))
        {
            Some(existing) => {
                existing.value.clone_from(&key.value);
                existing.folder.clone_from(&key.folder);
            }
            None => keys.push(key.clone()),
        }
    }
}

/// True when the game process exists right now. A Toolhelp snapshot is the
/// cheapest non-invasive check: no file is opened, nothing is injected, and no
/// console process is spawned.
#[cfg(windows)]
pub fn game_running() -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE || snapshot.is_null() {
            return false;
        }

        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };

        let mut running = false;
        if Process32FirstW(snapshot, &mut entry) != 0 {
            loop {
                if executable_matches(&entry.szExeFile) {
                    running = true;
                    break;
                }
                if Process32NextW(snapshot, &mut entry) == 0 {
                    break;
                }
            }
        }

        CloseHandle(snapshot);
        running
    }
}

#[cfg(not(windows))]
pub fn game_running() -> bool {
    // The app ships for Windows only; a browser/dev build on another OS has no
    // game process to find, so the watcher is never armed there.
    false
}

/// Compare a NUL-terminated UTF-16 process name with [`GAME_EXECUTABLES`]
/// without allocating per process.
#[cfg(windows)]
fn executable_matches(units: &[u16]) -> bool {
    let len = units.iter().position(|&unit| unit == 0).unwrap_or(units.len());
    GAME_EXECUTABLES.iter().any(|executable| {
        executable.len() == len
            && executable
                .bytes()
                .zip(units.iter())
                .all(|(byte, &unit)| unit == u16::from(byte))
    })
}

/// The value the loader's user ini currently holds for one full LHS.
pub fn current_value(content: &str, key: &str) -> Option<String> {
    let wanted = key.trim().to_ascii_lowercase();
    content.lines().find_map(|line| {
        let Some((lhs, value)) = split_assignment(line) else {
            return None;
        };
        (lhs.trim().to_ascii_lowercase() == wanted)
            .then(|| value.trim().trim_matches('"').to_string())
    })
}

/// Merge only the owned keys into `content`. Returns `None` when they already
/// hold the wanted values, so an unchanged file is never rewritten.
pub fn plan_merge(content: &str, owned: &[OwnedKey]) -> Option<String> {
    let unchanged = owned.iter().all(|key| {
        current_value(content, &key.key).as_deref() == Some(key.value.as_str())
    });
    if unchanged {
        return None;
    }

    let mut updated = content.to_string();
    for key in owned {
        if current_value(&updated, &key.key).as_deref() == Some(key.value.as_str()) {
            continue;
        }
        if let Some(next) = variants::write_user_value(&updated, &key.key, &key.value) {
            updated = next;
        }
    }
    Some(updated)
}

fn split_assignment(line: &str) -> Option<(&str, &str)> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with([';', '#']) {
        return None;
    }
    let (key, rest) = trimmed.split_once('=')?;
    let key = key.trim();
    if key.is_empty() {
        return None;
    }
    let value = rest.split(';').next().unwrap_or(rest).trim();
    Some((key, value))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Stamp {
    len: u64,
    modified: Option<SystemTime>,
}

fn stamp_of(path: &Path) -> Option<Stamp> {
    let metadata = std::fs::metadata(path).ok()?;
    Some(Stamp {
        len: metadata.len(),
        modified: metadata.modified().ok(),
    })
}

/// What one `tick` decided. The async watcher maps these to events.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Nothing to do.
    Idle,
    /// The owned values were missing or different and have been written back.
    Reapplied { total: u32 },
    /// The re-application bound for this burst was reached.
    Bound,
    /// The file could not be read or written (locked, read-only, unreadable).
    Blocked(String),
    /// The game exited and its final write has been handled.
    Finished,
}

/// Re-read the file and write back only the owned keys.
fn apply(file: &Path, owned: &[OwnedKey]) -> AppResult<bool> {
    let (content, encoding) = match text::read(file) {
        Ok(pair) => pair,
        Err(AppError::IniNotFound(_)) => (String::new(), Encoding::Utf8),
        Err(error) => return Err(error),
    };

    let Some(updated) = plan_merge(&content, owned) else {
        return Ok(false);
    };

    text::write_atomic(file, &text::encode(&updated, encoding))?;
    Ok(true)
}

/// Watches one file. Time is passed in so tests can drive it without sleeping;
/// the async loop feeds it real elapsed milliseconds.
pub struct Watcher {
    file: PathBuf,
    debounce_ms: u64,
    burst_gap_ms: u64,
    exit_settle_ms: u64,
    bound: u32,
    last_change_ms: u64,
    last_stamp: Option<Stamp>,
    needs_check: bool,
    reapplied_in_burst: u32,
    reapplied: u32,
    /// A terminal decision: once bound, blocked or finished the watcher never
    /// touches the file again.
    stopped: Option<Step>,
}

impl Watcher {
    pub fn new(file: PathBuf) -> Self {
        Self::with_limits(file, DEBOUNCE_MS, BURST_GAP_MS, EXIT_SETTLE_MS, REAPPLY_BOUND)
    }

    fn with_limits(
        file: PathBuf,
        debounce_ms: u64,
        burst_gap_ms: u64,
        exit_settle_ms: u64,
        bound: u32,
    ) -> Self {
        Self {
            file,
            debounce_ms,
            burst_gap_ms,
            exit_settle_ms,
            bound,
            last_change_ms: 0,
            last_stamp: None,
            needs_check: true,
            reapplied_in_burst: 0,
            reapplied: 0,
            stopped: None,
        }
    }

    pub fn reapplications(&self) -> u32 {
        self.reapplied
    }

    fn stop(&mut self, step: Step) -> Step {
        self.stopped = Some(step.clone());
        step
    }

    /// One look at the file. `now_ms` is milliseconds since the watcher started.
    pub fn tick(&mut self, now_ms: u64, game_running: bool, owned: &[OwnedKey]) -> Step {
        if let Some(step) = &self.stopped {
            return step.clone();
        }

        let current = stamp_of(&self.file);
        let quiet_ms = now_ms.saturating_sub(self.last_change_ms);

        if current != self.last_stamp {
            // A quiet gap before this write starts a new burst, so a later F10
            // gets its own bound instead of inheriting an old one.
            if quiet_ms >= self.burst_gap_ms {
                self.reapplied_in_burst = 0;
            }
            self.last_stamp = current;
            self.last_change_ms = now_ms;
            self.needs_check = true;
        } else if self.reapplied_in_burst > 0 && quiet_ms >= self.burst_gap_ms {
            self.reapplied_in_burst = 0;
        }

        // Only touch the file once the loader's write has settled, so a
        // half-written file is never merged and a transient lock is avoided.
        if self.needs_check && now_ms.saturating_sub(self.last_change_ms) >= self.debounce_ms {
            self.needs_check = false;
            match apply(&self.file, owned) {
                Ok(true) => {
                    self.reapplied += 1;
                    self.reapplied_in_burst += 1;
                    // Our own write is not an external rewrite; take its stamp
                    // as the new baseline.
                    self.last_change_ms = now_ms;
                    self.last_stamp = stamp_of(&self.file);
                    if self.reapplied_in_burst >= self.bound {
                        return self.stop(Step::Bound);
                    }
                    return Step::Reapplied {
                        total: self.reapplied,
                    };
                }
                Ok(false) => {}
                Err(error) => return self.stop(Step::Blocked(error.to_string())),
            }
        }

        if !game_running && now_ms.saturating_sub(self.last_change_ms) >= self.exit_settle_ms {
            return self.stop(Step::Finished);
        }

        Step::Idle
    }
}

/// Arm (or extend) the watcher for a save. Call only while the game is running.
pub fn arm(app: &AppHandle, registry: &Arc<Mutex<SyncRegistry>>, plan: TogglePlan) {
    let (keys, start) = {
        let Ok(mut registry) = registry.lock() else {
            log::warn!("Toggle sync registry is poisoned; not watching the saved values");
            return;
        };
        registry.join(&plan.file, &plan.owned)
    };

    if !start {
        return;
    }

    let app = app.clone();
    let registry = Arc::clone(registry);
    let file = plan.file.clone();
    tauri::async_runtime::spawn(async move {
        watch(app, registry, file, keys).await;
    });
}

async fn watch(
    app: AppHandle,
    registry: Arc<Mutex<SyncRegistry>>,
    file: PathBuf,
    keys: Arc<Mutex<Vec<OwnedKey>>>,
) {
    let mut watcher = Watcher::new(file.clone());
    let started = Instant::now();

    loop {
        tokio::time::sleep(POLL_INTERVAL).await;

        // Clone so no guard is held across an await.
        let owned = keys.lock().map(|keys| keys.clone()).unwrap_or_default();
        let now_ms = started.elapsed().as_millis() as u64;

        let step = watcher.tick(now_ms, game_running(), &owned);
        let (state, message) = match &step {
            Step::Idle => continue,
            Step::Reapplied { total } => (
                "applied",
                format!(
                    "3DMigoto rewrote d3dx_user.ini; re-applied the saved value(s) ({total} so far)."
                ),
            ),
            Step::Bound => (
                "bound",
                format!(
                    "3DMigoto keeps rewriting d3dx_user.ini; stopped after {REAPPLY_BOUND} re-applications so the app does not fight the game. Close the game and save the toggle again."
                ),
            ),
            Step::Blocked(reason) => (
                "locked",
                format!(
                    "d3dx_user.ini could not be written ({reason}). The value is kept in ZZMM; close the game and save again to write it to the file."
                ),
            ),
            Step::Finished => (
                "done",
                String::from("The game exited; the saved value(s) are in d3dx_user.ini."),
            ),
        };

        if let Err(error) = app.emit(
            SYNC_EVENT,
            SyncStatus {
                file: file.display().to_string(),
                state,
                reapplications: watcher.reapplications(),
                message,
            },
        ) {
            log::warn!("Could not emit toggle sync status: {error}");
        }

        if !matches!(step, Step::Reapplied { .. }) {
            break;
        }
    }

    if let Ok(mut registry) = registry.lock() {
        registry.finish(&file, &keys);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_file(tag: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "zzmm-toggle-sync-{}-{tag}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("temp dir");
        (dir.join("d3dx_user.ini"), dir)
    }

    fn owned(name: &str, value: &str) -> OwnedKey {
        OwnedKey {
            folder: "hatmod".to_string(),
            key: format!("$\\mods\\hatmod\\hatmod.ini\\{name}"),
            value: value.to_string(),
        }
    }

    const LOADER_WRITE: &str = "; AUTOMATICALLY GENERATED FILE - DO NOT EDIT\r\n\
                                [Constants]\r\n\
                                $\\zzmiv1\\first_run = 0\r\n\
                                $\\mods\\othermod\\x.ini\\jacket = 1\r\n";

    #[test]
    fn merges_only_owned_keys_and_leaves_every_other_line() {
        let owned = [owned("show_hat", "1"), owned("jacket", "0")];
        let merged = plan_merge(LOADER_WRITE, &owned).expect("something to write");

        assert!(merged.contains("$\\mods\\hatmod\\hatmod.ini\\show_hat = 1"));
        assert!(merged.contains("$\\mods\\hatmod\\hatmod.ini\\jacket = 0"));
        // Foreign lines and the header survive untouched.
        assert!(merged.contains("; AUTOMATICALLY GENERATED FILE - DO NOT EDIT"));
        assert!(merged.contains("$\\zzmiv1\\first_run = 0"));
        assert!(merged.contains("$\\mods\\othermod\\x.ini\\jacket = 1"));

        // Re-merging the same values changes nothing, so no write is issued.
        assert!(plan_merge(&merged, &owned).is_none());
    }

    #[test]
    fn a_value_written_with_different_casing_is_the_same_value() {
        let content = "[Constants]\r\n$\\mods\\hatmod\\hatmod.ini\\show_hat = 1\r\n";
        let owned = [OwnedKey {
            folder: "hatmod".to_string(),
            key: "$\\mods\\HatMod\\HatMod.ini\\Show_Hat".to_string(),
            value: "1".to_string(),
        }];
        assert!(plan_merge(content, &owned).is_none());
    }

    #[test]
    fn watcher_reapplies_a_value_the_game_rewrote() {
        let (file, dir) = temp_file("reapply");
        let owned = [owned("show_hat", "1")];
        fs::write(&file, "[Constants]\r\n").expect("seed");
        apply(&file, &owned).expect("initial write");
        assert!(fs::read_to_string(&file)
            .expect("read")
            .contains("show_hat = 1"));

        let mut watcher = Watcher::with_limits(file.clone(), 350, 5_000, 900, 3);
        // Baseline: the file as the save left it.
        assert_eq!(watcher.tick(0, true, &owned), Step::Idle);

        // An external writer (the game) replaces the file.
        fs::write(&file, LOADER_WRITE).expect("game rewrite");
        assert_eq!(watcher.tick(100, true, &owned), Step::Idle);

        // Before the debounce expires nothing is written: the loader may still
        // be mid-write.
        assert_eq!(watcher.tick(300, true, &owned), Step::Idle);
        let during = fs::read_to_string(&file).expect("read");
        assert!(!during.contains("show_hat"), "no write before debounce");

        // One debounce after the rewrite settles the value comes back.
        let step = watcher.tick(500, true, &owned);
        assert_eq!(step, Step::Reapplied { total: 1 });
        let restored = fs::read_to_string(&file).expect("read");
        assert!(restored.contains("$\\mods\\hatmod\\hatmod.ini\\show_hat = 1"));
        assert!(restored.contains("$\\mods\\othermod\\x.ini\\jacket = 1"));
        assert!(restored.contains("$\\zzmiv1\\first_run = 0"));

        // Our own write is not an external rewrite: the next tick does nothing.
        assert_eq!(watcher.tick(900, true, &owned), Step::Idle);
        assert_eq!(watcher.reapplications(), 1);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn watcher_stops_after_the_bound_for_one_rewrite_burst() {
        let (file, dir) = temp_file("bound");
        let owned = [owned("show_hat", "1")];
        let mut watcher = Watcher::with_limits(file.clone(), 300, 5_000, 900, 3);
        assert_eq!(watcher.tick(0, true, &owned), Step::Idle);

        let mut now = 500;
        for attempt in 1..=3 {
            fs::write(&file, LOADER_WRITE).expect("game rewrite");
            // First poll notices the rewrite; the second lands after the debounce.
            assert_eq!(watcher.tick(now, true, &owned), Step::Idle);
            let step = watcher.tick(now + 400, true, &owned);
            if attempt < 3 {
                assert_eq!(step, Step::Reapplied { total: attempt }, "attempt {attempt}");
            } else {
                assert_eq!(step, Step::Bound);
            }
            now += 1_000;
        }
        assert_eq!(watcher.reapplications(), 3);

        // After the bound the watcher is terminal: it must not write again,
        // even though the game keeps clobbering the file.
        fs::write(&file, LOADER_WRITE).expect("game rewrite after bound");
        assert_eq!(watcher.tick(now + 5_000, true, &owned), Step::Bound);
        let untouched = fs::read_to_string(&file).expect("read");
        assert!(!untouched.contains("show_hat"), "the watcher stopped for real");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_quiet_gap_starts_a_new_burst_bound() {
        let (file, dir) = temp_file("burst");
        let owned = [owned("show_hat", "1")];
        let mut watcher = Watcher::with_limits(file.clone(), 300, 1_000, 900, 2);
        assert_eq!(watcher.tick(0, true, &owned), Step::Idle);

        fs::write(&file, LOADER_WRITE).expect("rewrite 1");
        assert_eq!(watcher.tick(100, true, &owned), Step::Idle);
        assert_eq!(watcher.tick(500, true, &owned), Step::Reapplied { total: 1 });

        // Quiet for longer than the burst gap, then another rewrite: the count
        // resets, so this is the first re-application of a new burst rather
        // than the second of the old one (which would hit the bound of 2).
        fs::write(&file, LOADER_WRITE).expect("rewrite 2");
        assert_eq!(watcher.tick(3_000, true, &owned), Step::Idle);
        assert_eq!(watcher.tick(3_400, true, &owned), Step::Reapplied { total: 2 });

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn watcher_keeps_the_value_after_the_game_exits() {
        let (file, dir) = temp_file("exit");
        let owned = [owned("show_hat", "1")];
        let mut watcher = Watcher::with_limits(file.clone(), 300, 5_000, 900, 3);
        assert_eq!(watcher.tick(0, true, &owned), Step::Idle);

        // The game writes its in-memory value on exit for the last time.
        fs::write(&file, LOADER_WRITE).expect("exit write");
        assert_eq!(watcher.tick(100, true, &owned), Step::Idle);
        assert_eq!(watcher.tick(500, true, &owned), Step::Reapplied { total: 1 });

        // Process gone; after the exit settle the watcher finishes, leaving the
        // value in place and every foreign line intact.
        assert_eq!(watcher.tick(800, false, &owned), Step::Idle);
        assert_eq!(watcher.tick(1_600, false, &owned), Step::Finished);
        let saved = fs::read_to_string(&file).expect("read");
        assert!(saved.contains("$\\mods\\hatmod\\hatmod.ini\\show_hat = 1"));
        assert!(saved.contains("$\\mods\\othermod\\x.ini\\jacket = 1"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn a_read_only_file_is_reported_instead_of_retried() {
        let (file, dir) = temp_file("locked");
        let owned = [owned("show_hat", "1")];
        fs::write(&file, LOADER_WRITE).expect("seed");

        let mut permissions = fs::metadata(&file).expect("metadata").permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&file, permissions).expect("readonly");

        let mut watcher = Watcher::with_limits(file.clone(), 0, 5_000, 900, 3);
        let step = watcher.tick(10, true, &owned);
        assert!(matches!(step, Step::Blocked(_)), "{step:?}");

        // The file is left exactly as the loader wrote it.
        assert_eq!(fs::read_to_string(&file).expect("read"), LOADER_WRITE);

        let mut permissions = fs::metadata(&file).expect("metadata").permissions();
        permissions.set_readonly(false);
        fs::set_permissions(&file, permissions).expect("writable");
        let _ = fs::remove_dir_all(&dir);
    }
}