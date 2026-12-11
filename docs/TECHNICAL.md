# Eous technical reference

> This is the detailed implementation, release, and API reference. For the
> project overview and quick start, see the [README](../README.md).

A desktop mod manager for every game the **XXMI Launcher** can mod, built on the
**ZZMI / XXMI** (3DMigoto) loaders: Zenless Zone Zero, Genshin Impact, Honkai:
Star Rail, Wuthering Waves, Arknights: Endfield and Honkai Impact 3rd.

> **Status: complete (Phases 1–7).** Settings, per-game profiles for every XXMI
> importer, installed-mod management, the
> mod detail panel (previews, embedded 3D preview, notes, rename and hotkey
> editing), local archive installation (zip/7z/rar), mod-root detection,
> drag-and-drop, hash conflict detection, GameBanana browsing/installing/update
> checks, the lossless INI parser, the CSP/error-handling pass and the packaging
> documentation are all implemented.

---

## Stack

| Layer      | Choice                                                                 |
| ---------- | ---------------------------------------------------------------------- |
| Shell      | Tauri v2 (Rust), v2 plugins + capabilities                             |
| UI         | React 18 + TypeScript + Vite 6                                         |
| Styling    | TailwindCSS 3.4 (dark, ZZZ-inspired theme)                             |
| State      | Zustand                                                                |
| Routing    | React Router 7 (`HashRouter`, safe under the Tauri protocol)           |
| Icons      | lucide-react                                                           |
| 3D         | three.js + @react-three/fiber + @react-three/drei                       |
| Mesh codec | meshoptimizer (`meshopt` crate; the viewer decodes with the Wasm build three bundles) |
| Logging    | `tauri-plugin-log` (rotating file + console)                           |
| Dialog     | `tauri-plugin-dialog` (native folder picker, called from Rust)         |
| Thumbnails | Tauri asset protocol, scope granted at runtime                         |
| Archives   | `zip` (pure-Rust codecs), `sevenz-rust2` (pure Rust), `unrar` (vendored C++) |
| HTTP       | `reqwest` (SChannel TLS on Windows, no OpenSSL) + TTL file cache       |
| Package mgr| pnpm 12                                                                |


## Requirements

- **Windows 10 or 11** (x64)
- **Node.js 20+** (tested on 26)
- **pnpm 10+** (tested on 12.16)
- **Rust stable 1.93+** with the MSVC toolchain (tested on 1.99)
- **Microsoft C++ Build Tools** with the "Desktop development with C++" workload
  (also required to build the vendored UnRAR extractor)
- **WebView2 runtime** — preinstalled on Windows 11 and most Windows 10
  machines. If missing, `pnpm tauri dev` fails to open a window; install the
  Evergreen WebView2 Runtime, or build with the bundled bootstrapper (already
  configured for the installer).

## Run

```bash
pnpm install
pnpm tauri dev
```

`pnpm dev` alone serves the UI in a browser, but every Tauri command fails with a
"desktop backend is not available" error — use `pnpm tauri dev` for the real app.

## Build and package

```bash
pnpm tauri build
```

Artifacts (release profile: LTO, `opt-level = "s"`, symbols stripped):

| Artifact | Path |
| -------- | ---- |
| NSIS installer | `src-tauri/target/release/bundle/nsis/Eous_<version>_x64-setup.exe` |
| Portable exe | `src-tauri/target/release/zzmm.exe` (needs WebView2 on the machine) |

`bundle.targets` is `nsis` only: the MSI the project used to ship was retired, so
a release carries exactly these two executables plus `latest.json`.

The installer is per-user (`nsis.installMode: currentUser`), so it installs
to `%LOCALAPPDATA%\Programs\Eous` without prompting for administrator rights.
That matters here: the app only ever writes to user-owned folders (its config
folder and the user-chosen Mods folder).

WebView2 is downloaded during installation when missing
(`webviewInstallMode: downloadBootstrapper`). Machines without internet access
need the Evergreen Runtime installed beforehand.

The NSIS installer uses a pinned custom template
(`src-tauri/windows/installer.nsi`, copied from Tauri v2.12.5) with only the
`Already Installed / Uninstall before installing` page omitted. Running the
installer over an existing Eous therefore upgrades it in place: it reuses the
install directory recorded in the registry (`RestorePreviousInstallLocation`)
and never touches `%APPDATA%\app.zzmm.desktop` or the user's Mods folder.

### Release checklist

1. `pnpm typecheck && pnpm build` — type and bundle check.
2. `cargo fmt --manifest-path src-tauri/Cargo.toml && cargo test --manifest-path
   src-tauri/Cargo.toml` — Rust format and tests. Lints are optional and need
   the component first: `rustup component add clippy`, then `cargo clippy
   --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings`.
3. Bump `version` in `package.json`, `src-tauri/Cargo.toml` and
   `src-tauri/tauri.conf.json` (all three must agree).
4. Export the updater signing key (`TAURI_SIGNING_PRIVATE_KEY`, plus
   `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` if set) and run `pnpm tauri build`.
   Without the key the build fails at the bundle step because
   `createUpdaterArtifacts` is on. A local installer-only build can disable
   signing explicitly:
   `pnpm tauri build --config "{\"bundle\":{\"createUpdaterArtifacts\":false}}"`.
5. Assemble `latest.json` with `node scripts/make-updater-manifest.mjs` (it
   checks the installer's `.sig` against `plugins.updater.pubkey` before
   writing) and upload it beside the setup and portable executables.
6. Install the NSIS artifact over an existing install and run through: link a
   Mods folder, install an archive, install from GameBanana, edit a hotkey,
   preview a model, close and reopen the window, check Settings → Updates.
7. Check the log at `%LOCALAPPDATA%\app.zzmm.desktop\logs\eous.log` for `ERROR`
   or `WARN` lines produced during that pass.

See [RELEASING.md](RELEASING.md) for the keypair, public-key config field,
GitHub secrets, and the tag workflow.

Unsigned builds trigger Windows SmartScreen ("unknown publisher"). Signing needs
a code-signing certificate wired into `bundle.windows.certificateThumbprint` or
`signCommand`; none is configured in this repository.

## Verify

```bash
pnpm typecheck
pnpm build
pnpm test:scripts
cargo test --manifest-path src-tauri/Cargo.toml
cargo check --manifest-path src-tauri/Cargo.toml
```

## Where data lives

Both paths are shown in **Settings → Storage & logs**.

| Data     | Location                                                   |
| -------- | ---------------------------------------------------------- |
| Settings | `%APPDATA%\app.zzmm.desktop\settings.json`                  |
| Loadouts | `%APPDATA%\app.zzmm.desktop\loadouts-<ID>.json`, one per importer |
| Fixer ignore list | `%APPDATA%\app.zzmm.desktop\fixer-<ID>.json`, one per importer |
| Fixer database state | `%APPDATA%\app.zzmm.desktop\fixer-db-state.json`      |
| Installed fixer database | `%APPDATA%\app.zzmm.desktop\fixer-db.json` (old copy: `fixer-db.backup.json`) |
| Fixer undo snapshots | `%APPDATA%\app.zzmm.desktop\fixer-undo\<ID>\<mod>\`   |
| State backups | `%APPDATA%\app.zzmm.desktop\backups\mod-state-*.json`  |
| Logs     | `%LOCALAPPDATA%\app.zzmm.desktop\logs\eous.log`           |
| API cache| `%APPDATA%\app.zzmm.desktop\cache\gamebanana\*.json`        |
| Downloads| `%APPDATA%\app.zzmm.desktop\downloads\` (deleted after install) |
| Window geometry | `%APPDATA%\app.zzmm.desktop\.window-state.json`      |

The window-state file stores size, position and the maximized flag per window
label. Minimized geometry is never written; on launch the saved bounds are
clamped into the current monitor's work area, so unplugging a display or
changing its resolution cannot leave the window off-screen. The bound applies to
the outer (framed) window, while only the client size can be set, so the clamp
shrinks the client rect by the measured frame delta.

Settings are written atomically (temp file + sync + rename). A corrupt settings
file is moved to `settings.json.corrupt-<unix-seconds>` instead of being
overwritten. Relative folder paths are resolved to absolute paths on save.

`settings.json` shape:

```json
{
  "schemaVersion": 2,
  "game": "ZZMI",
  "modsDir": "C:\\XXMI Launcher\\ZZMI\\Mods",
  "modsDirs": { "ZZMI": "C:\\XXMI Launcher\\ZZMI\\Mods" },
  "fixerAutoUpdate": true
}
```

Unknown fields are ignored on load, so a file written by an older build that
still carries `oneActivePerCharacter` keeps working. A `schemaVersion` 1 file —
one `modsDir` and no game — loads as the default `ZZMI` profile with that folder
linked, and an importer id no profile names falls back to `ZZMI` with a warning
instead of failing to start.

### Per-mod metadata

A mod can contain `.zzmm.json`. Manually added mods without one still appear and
are flagged **Unlinked**. Unknown or missing fields are tolerated.

```json
{
  "source": "gamebanana",
  "gameBananaModId": 252471,
  "gameBananaFileId": 1046460,
  "name": "Ellen Joe — Streetwear",
  "character": "Ellen Joe",
  "version": "1.3",
  "installedAt": "2026-11-03T12:34:56Z",
  "thumbnailUrl": "https://images.gamebanana.com/img/ss/mods/....jpg"
}
```

## Features

### Game profiles

One XXMI Launcher install holds one folder per model importer, each with its own
`Mods` folder. `src-tauri/src/games.rs` is the whole table — importer id, game
name, short tag, importer name, executable names, game folder names and the
GameBanana game row that browse, search and the category sync are keyed to:

| Importer | Game | GameBanana |
| --- | --- | --- |
| `ZZMI` (default) | Zenless Zone Zero | 19567 |
| `GIMI` | Genshin Impact | 8552 |
| `SRMI` | Honkai: Star Rail | 18366 |
| `WWMI` | Wuthering Waves | 20357 |
| `EFMI` | Arknights: Endfield | 21842 |
| `HIMI` | Honkai Impact 3rd | 10349 |

- `settings.game` is the active importer and `settings.mods_dirs` keeps one
  linked folder per importer, so switching back and forth never loses a link.
  `settings.mods_dir` stays the single path every feature reads, which makes a
  switch one assignment. An id written by an older build — or hand-edited into
  `settings.json` — resolves to `ZZMI` with a warning instead of failing.
- `api::active_game()` is a process-wide pointer, set from the saved settings at
  startup and on every switch; it is what browse, the category sync, the
  character map and the fixer's game check read.
- Detection (`settings/detect.rs`) probes `XXMI Launcher/<importer>/Mods` for
  every profile, plus standalone loader locations, and labels each hit with the
  game it belongs to.
- Character grouping is per game, and so is the vocabulary it groups under.
  Zenless keeps its bundled roster and wiki portraits; every other game resolves
  the category row named in `GameProfile::character_path` (`Skins/Characters`,
  `Skins/Operators`, a flat `Skins`) and registers exactly those subcategories,
  each with GameBanana's own icon. A row the live tree does not have is a
  reported failure — no guessing — so a sidebar can be empty but never wrong, and
  no ZZZ agent name is offered or matched while another profile is active.
- The switcher sits at the top of the sidebar, so the profile is reachable from
  every page: the button shows the active game's own icon and its importer id,
  and the list switches games. `get_game_icons` resolves one icon per game from
  GameBanana — apiv11 exposes a game's icon only on a submission payload, so it
  is one `Mod/Index?...&_csvModelInclusions=Game` request per game, cached per
  game for twelve hours. A game with no icon, or an offline launch, is drawn as a
  tile with the game's own initials, and the command always resolves, so the
  switcher can never fail to render. Settings keeps the active profile's
  importer, Mods folder and GameBanana row without a second copy of the control.
- Every piece of per-game state is a per-importer file, so a switch swaps all of
  it at once: loadouts in `loadouts-<ID>.json`, the fixer's ignore list in
  `fixer-<ID>.json` and its snapshots under `fixer-undo/<ID>/`, the character
  mapping in `character-map-<gameBananaId>.json` (`character-map.json` for
  Zenless, the pre-profile name). Upgrading from the shared layout adopts
  the old `loadouts.json`, `fixer.json` and flat `fixer-undo/*` for the default
  game (`ZZMI`) exactly once. The UI follows: switching profiles drops the
  previous game's client state (`src/lib/gameScope.ts`) and remounts the page.
- The Mod Fixer has data for one game: `GameProfile::fixer` is true for Zenless
  Zone Zero only, because the bundled hash database and its INI rewrites are
  ZZZ patch data. `fixer/commands.rs` refuses every other profile with
  `fixer_unsupported_game`, and the Fixer page renders a single "no Mod Fixer for
  this game" notice instead of the database panel, ignore list and undo history.
  The launch-time feed check skips profiles without data for the same reason.

### Settings

- Native folder picker (Rust-side dialog), manual path editing, and debounced
  validation.
- Saving rejects paths that do not exist or are not directories.
- Bounded auto-detection of common XXMI Launcher / XXMI / ZZMI install folders.
- Shows local settings/log locations and the app version.

### Installed mods

- Scans immediate subfolders of the Mods folder, including nested INIs up to
  four levels deep, and tolerates unreadable entries.
- Only folders that actually hold mod content are listed. A folder with no INI
  at all (ZZMI loads mods from INIs, so there is nothing to load) is skipped, and
  so are system/tool folders (`$RECYCLE.BIN`, `System Volume Information`,
  `__MACOSX`, `ShaderFixes`, `ReShade-shaders`, ...) and hidden or temporary
  names (dot files, `~$*`, `*.tmp`, `*.bak`, `*.old`, `*.orig`, `*.log`,
  `Thumbs.db`). The same filter runs inside a mod: a `desktop.ini`, a `d3dx*
  .ini` or an archived copy contributes no character hint.
- Detects the ZZMI `DISABLED_` prefix case-insensitively; enabling removes it.
- Enable/disable, delete (with confirmation), and open-in-Explorer per mod, plus
  a button to open the Mods folder itself.
- Groups mods by character, strongest evidence first: a **manual** label the
  user picked in the detail panel (`characterManual`, returned verbatim and never
  re-derived), the installer's `.zzmm.json` label,
  GameBanana's `UI` / `Bangboo Skins` targets, the fixer database via the mod's
  `hash =` lines, the folder/display/INI names, the names of the resources the
  mod ships (`.ib` / `.buf` / `.dds` / `.png`, e.g. `GracebodyA.ib`), then
  bounded free text from INI bodies/comments and `readme` / `.txt` / `.md` /
  `.json` files in the root and one level down. A weaker source only suggests a
  name; it never overrides a stronger one.
- The two content sources are **corroboration, not evidence**: a character is
  accepted from resource names or free text only when at least two independent
  labels name it and no other character is named as often. One shared texture
  from another character's pack, or one credit line, names nobody — the mod
  stays **Uncategorized** so the dialog can ask. A folder name that *resembles*
  a character without naming one (`Orphee Magnuson` for `Orphie Magnusson`,
  `Ellen Jo`) blocks those sources outright: a typo or an unreleased character
  is never filled in from whatever its files happen to mention.
- UI and Bangboo mods are recognized as
  the non-character targets they are — **UI** and **Bangboo Skins**,
  GameBanana's own root-category names — using the game's root category when it
  is known and otherwise only safe folder/display name hints (never INI names,
  since character skins routinely ship a `ui.ini`). A UI token beats a character
  name (`UI Reskin Phoenix` is a UI mod); a Bangboo token beside a confident
  character name is ambiguous and keeps the character.
- Every source is matched on whole tokens against the roster and the GameBanana
  character map — never a bare substring, so the audit's `contains` trap cannot
  repeat. The roster keeps its longest-alias rule; an auto-registered GameBanana
  category (a subcategory the roster does not name, see *Character categories*
  below) matches whole tokens only and is consulted only when no roster name
  matches the source at all, so it can never steal a match from the roster.
  Generic words (`body`, `hair`, `suit`, `normal`, ...) never name a character on
  their own, and two different
  candidates that tie on the longest match in one source resolve to
  **Uncategorized** rather than a coin flip. A name found only in the mod's
  contents is flagged in the UI (a `content` badge) instead of being presented
  as certain. The character can be overridden from the detail panel, where the
  picker is the backend's own category catalog (`list_character_categories`:
  roster, then the GameBanana names the daily sync saw, then `UI`,
  `Bangboo Skins`, `Uncategorized`); the choice is stored in the sidecar with
  `characterManual`, shows a `manual` badge, and is returned by every later scan
  (a label that spells a known name keeps the catalog's spelling, anything else
  is kept exactly as typed). "Reset to automatic detection" clears it and the
  next scan re-derives the category. An installer-written label is likewise
  never replaced by automatic detection.
- The sidebar owns the primary library filters: search (`q`), enabled state
  (`state=all|enabled|disabled`) and character (`character`). The page mirrors
  them as URL params, so the sidebar, the compact toolbar and deep links stay in
  sync. The library defaults to a dense flat grid; an optional **Group** toggle
  restores per-character sections. Hotkey/conflict filters, Updates, Loadouts
  and the hash-conflict panel live in one toolbar row, so conflicts no longer
  push the grid down. Grid/list views, card size and grouping are remembered
  locally.
- **Loadouts** snapshot the enabled state of every current mod. Applying one
  only switches mods that still exist, reports missing entries, and never
  touches mods installed after the loadout was saved.
- Batch operations write `backups/mod-state-*.json` before renaming folders, and
  report per-mod failures instead of aborting the whole batch.
- After any change that 3DMigoto only notices on reload (enable/disable, delete,
  rename, install, hotkey save) a throttled toast reminds you to press **F10**
  in-game.
- A mod card/detail image comes only from a root-level image whose file name
  contains `preview` (case-insensitive); shortest name wins, then alphabetical,
  so `Preview.png` beats `Preview_2.png`. Diffuse, normal, light, material and
  other texture images are never eligible, and no preview means the neutral
  placeholder. Local previews are served through Tauri's asset protocol; the
  remote `thumbnailUrl` is the fallback when no local preview exists.
- Emits `mods:scan-progress` events during scans.
- Delete, rename, and open commands accept only a single folder name and verify
  it resolves to a direct child of the configured Mods folder.
- Clicking a card opens a slide-over detail panel with an **Image / 3D** viewer,
  character, author, version, source, install date, folder size, folder name,
  editable character and personal notes. Actions cover enable/disable, open
  folder, rename, delete, change preview and open the GameBanana page.
- The panel finds INIs in subfolders (up to four levels), but only parses files
  that actually contain a `[Key…]` header. `DISABLED*.ini` and `desktop.ini` are
  skipped. Hotkeys are grouped by file and show keyboard badges, action type,
  option count and `condition`. Mods without bindings show an explicit empty
  state, and keyboard indicators on cards come from the same scan (no extra pass
  over the Mods folder).
- Hotkey reports are cached per mod with each file's relative path, size and
  modified time, so reopening the panel reuses the result unless an INI changed.
  The scan runs on a blocking worker, never the UI thread.
- Hotkeys are edited inline in the panel: capture a new key combination, change
  the action type (`activate`, `hold`, `toggle`, `cycle`) and save. Only the
  `key` and `type` settings are written — there is no raw/text INI editor. After
  a save the panel reloads that mod's bindings and refreshes conflict badges.
- Hotkey conflict checks run when the panel opens, comparing only enabled mods
  and warning when another mod can fire on the same key press. The conflict scan
  applies the same file rules as the panel, so bindings inside `DISABLED*.ini` /
  `desktop.ini` never produce a warning.
- The old dedicated Hotkeys and Preview pages are gone; `/hotkeys` and
  `/preview` redirect to `/installed`, and the sidebar lists Installed, Browse,
  Fixer and Settings. The sidebar opens with the game switcher — the active
  game's own icon, its name and its importer id — and puts search, status and
  the character list at the top-left under it.

### Installing archives

- Drop `.zip`, `.7z`, or `.rar` files **anywhere in the window**. Multiple files
  can be dropped at once.
- Archive type is detected from magic bytes, not just the extension.
- Extraction happens in a hidden staging folder inside the Mods directory
  (`.zzmm-install-*`), which is always cleaned up. Same-volume moves make the
  final install fast, and failed downloads never leave half-mods behind.
- **Mod-root detection**: the extracted tree is walked until folders that
  directly contain `.ini` files are found. Wrapper folders are transparent, and
  nested folders below a root stay part of that mod. This supports both a single
  mod wrapped in folders and packs containing several mods.
- **Multi-part outfits**: sibling folders that each hold an INI named after the
  folder (`body/body.ini`, `face/face.ini`, `Glow/glow.ini`) are parts of one
  outfit, so they collapse back into their shared wrapper — or into the archive
  root when there is no wrapper. One outfit stays one Mods folder instead of
  scattering a library entry per part. A wrapper that also contains a standalone
  mod keeps every folder separate.
- Multiple mods in one archive are installed as separate folders.
- Installed folders land enabled, unless another mod for the same confidently
  identified character is already installed: that new folder gets the ZZMI
  `DISABLED_` prefix so two outfits for a character are never active at once.
  The rule covers both entry points (dropped archive and GameBanana download),
  never touches pre-existing mods, and errs on the side of enabling when the
  character is **Uncategorized** or only guessed from a `[Tag]` prefix that is
  not a known ZZZ roster name.
- Folder names are sanitized for Windows (invalid characters, reserved names,
  leading dots) and collisions get a ` (2)`, ` (3)` suffix instead of
  overwriting an existing mod.
- If the archive contains the INI at its root, the archive filename becomes the
  mod folder name.
- Drag-and-drop shows a full-window overlay; progress is shown in a floating
  panel and streamed via `install:progress`.
- After an install, the folders whose character the scan could not settle are
  offered in one dialog ("Which character is this mod for?"): a folder called
  `eldreda`, a pack whose INIs name nobody, or a name read only out of the mod's
  own contents. The answer is written to the sidecar through `set_mod_character`,
  so the mod moves into that character's group in the sidebar and the Installed
  page immediately — no rescan, no rename. Skipping leaves it where it is, and
  the detail panel can always change it later. Only installs ask: a library the
  user has curated for months is never nagged about on startup.
- `__MACOSX`, `.DS_Store`, `Thumbs.db`, `desktop.ini` and similar packaging noise
  are removed before installation.

### Browsing GameBanana

- **Browse** (`/browse`) lists the active game's mods — GameBanana's game row
  comes from the profile (`19567` for Zenless) — with a card grid: thumbnail,
  name, author, likes and version.
- Search, category filter (GameBanana root categories), character filter,
  content filter and sorting, with infinite scroll and a manual *Load more*
  fallback.
- **Trending shelves** scroll horizontally with the native scrollbar hidden:
  compact previous/next buttons (disabled at each end, labelled per shelf) step
  one screenful, and the track also scrolls by touch, wheel and Arrow/Home/End
  keys while focused.
- **Content filter** (`All` / `SFW` / `NSFW`) reads GameBanana's mature-content
  metadata: `_sInitialVisibility` (`show` / `warn` / `hide`), corroborated by
  `_bHasContentRatings` on the list endpoints and `_aContentRatings` on the
  profile page. `show` with no ratings is the only thing treated as safe; a
  payload carrying neither field is *unknown* and appears only under **All**.
  The three modes partition the catalogue, the choice persists in
  `localStorage`, and it applies to the storefront hero and shelves as well as
  the result feed. The default is **SFW**.
- **Detail page** (`/browse/:modId`): gallery with thumbnails, stats, file list
  with sizes/dates/versions, and an install button.
- **Install** downloads the chosen file into the app data `downloads` folder
  (with a byte-accurate progress bar), then hands it to the same archive
  installer used for drag-and-drop. Each installed folder gets a `.zzmm.json`
  with the mod ID, file ID, version, root-category-derived grouping label,
  install date and thumbnail URL.
- **Concurrent downloads**: a GameBanana download no longer blocks another mod's
  download button. Each download owns its own cancel flag and progress, so
  cancelling one leaves the others running, duplicate clicks on the same mod are
  refused (the mod ID is reserved for the duration), and the *In queue* hero
  stat counts every download in flight. Downloads stream in parallel; the
  extract-and-move phase is serialized behind one lock because destination
  naming and per-character enable decisions read the shared Mods folder. A
  download that reaches that phase while another install runs reports
  "Waiting for another install to finish..." instead of racing it. Archive paths
  are reserved with `create_new`, so two downloads that pick the same friendly
  file name cannot share one file.
- **Update checks** on the Installed page compare the stored file ID (or version
  when the ID is missing) against the newest GameBanana file. Updating installs
  the new file as a new folder and **disables** the old one instead of deleting
  it, so nothing is lost; the new folder lands disabled too, so nothing loads
  until the user enables it. A file with the *same version* is the release the
  user already has — an author re-upload or a second file of one release is not
  offered as an update — and a file whose ID precedes the installed one is not
  newer, so a mod that was just installed is never reported as its own update.

#### Character categories

- Every game has its own character vocabulary, and the category that holds it is
  named differently in each GameBanana tree: Zenless files them under
  *Character Skins* (`ModCategory/30305/SubCategories`, pinned by id because the
  bundled roster was built from it), Genshin, Star Rail and HI3 under
  `Skins/Characters`, Wuthering Waves flat under `Skins`, Endfield under
  `Skins/Operators`. `GameProfile::character_path` holds that chain and the sync
  walks it against the live root categories; a row that does not exist is a
  reported failure, not a guess, because filing weapons or UI under characters is
  worse than an empty list.
- The mapping is synced once a day, or on demand from *Settings → Character
  categories*, and persisted per game as `character-map-{gameBananaId}.json` —
  `character-map.json` for Zenless, the pre-profile file name, so an installed
  copy is adopted rather than rebuilt. The bundled
  `assets/character-map.baseline.json` is Zenless's offline fallback and carries
  the same entries; another game starts empty and fills its list on the first
  sync.
- Switching profiles loads that game's file, so Installed grouping, the Browse
  character filter, the picker in the mod detail panel and the post-install
  dialog all offer the active game's own names — never another game's. The
  bundled roster describes Zenless only: while another profile is active no ZZZ
  agent name is offered, matched or grouped.
- A subcategory the roster does not name is **auto-registered**: its display name
  is GameBanana's own, it groups and sorts like every other category, and there
  is no manual mapping step and no "unmapped" state anywhere in the UI. Two
  GameBanana names that differ only by case or punctuation are one entry. For a
  game other than Zenless every category is GameBanana's own; that is the whole
  vocabulary, and the settings panel says so instead of counting misses against a
  roster that does not describe the game.
- A subcategory that holds only further subcategories is a **container**
  (GameBanana's `Sunbringer` holds Eldreda, Lindverne and Dracaene). Its
  children are the characters; the container names nobody, is registered
  nowhere, and offers no icon, so a group can never become a category of its
  own. A mod whose names only mention the group is left unnamed and offered by
  the post-install dialog rather than being filed under it — and a mod whose
  names mention a child (`Eldreda Sunbringer Black Dress`) resolves to that
  child even though both names are on the category path. The container probe runs
  for Zenless only: a game whose character row was already resolved by name has
  nothing to look for, and probing there would ask a dozen unnamed categories for
  children that never come.
- When a later roster (or a GameBanana rename) names one of these, the next sync
  re-evaluates every subcategory against the current roster and converges it onto
  the roster name. The category string a mod is filed under is unchanged, and the
  per-mod toggles (folder names) and the fixer ignore list (INI hashes) are keyed
  independently, so nothing the user has is lost. A GameBanana rename keeps the
  old name resolvable as well, because installed mods are still labelled with it.
- A failed or offline sync keeps the last good map — auto entries included,
  because they live in the same cached file — and any unknown subcategory not in
  the map still resolves to its GameBanana name rather than `Uncategorized`.
- Every category carries GameBanana's own image (`_sIconUrl`), and that is the
  character's icon in every game. On Zenless a portrait from the Zenless Zone
  Zero Wiki overrides it: the `Agent <Name> Circle Icon.png` files the bundled
  roster icons were generated from, queried 50 titles at a time through the
  MediaWiki API. The wiki's CDN refuses browser requests (403 for a real user
  agent, 404 for any referer) and answers the scaled variant with 503 for some
  characters, so the sync downloads the original file itself into
  `character-icons/` and the sidebar renders that copy over the asset protocol;
  the URL stays as provenance and as a fallback. GameBanana's images are served
  to the webview directly (the CSP allows `*.gamebanana.com` in `img-src`), and a
  cache of the wiki files is only pruned by a sync that owns them, so another
  game's sync can never delete them. A wiki lookup that misses (an outage, a
  renamed file) keeps the portrait the previous sync resolved. The bundled webp
  files still win for the characters the app ships, so the sidebar is fully
  offline for them.
- A refresh is bound to the game it started for. The category row, the map file
  and the published map are all resolved from that profile, so switching games
  while the network is in flight cannot resolve this game's categories, write
  them into the next game's file or leave them in the scanner's vocabulary; only
  a previous map of the *same* category root may contribute names to a new one.
- `auto` in the status payload feeds the diagnostics panel only, which lists the
  GameBanana-named categories under neutral wording. The Browse and Installed
  cards carry no trace of it.

#### API details and constraints

- Endpoints used: `Mod/Index` (browse, newest first), `Game/{id}/Subfeed`
  (trending / recently updated), `Util/Search/Results` (search),
  `Mod/{id}/ProfilePage` (detail + files), `Game/{id}/ProfilePage` (root
  categories).
- **Sorting**: GameBanana rejects `_sSort` on `Mod/Index` and only accepts
  `default`, `new` and `updated` on the game subfeed, and no endpoint exposes a
  download-count ordering. So the sorts are *Newest* (index order), *Trending*
  (GameBanana's engagement-ordered subfeed) and *Recently updated*.
- **Category filter** works server-side only on `Mod/Index`. For search and the
  sorted subfeed the category is matched against each record's root category,
  which is why one request may walk a few pages to fill a screen.
- **Character filter** matches GameBanana's subcategory name (e.g. "Ellen Joe")
  by substring. The subcategory tree is synced separately (*Character
  categories* above), so the field offers the roster plus the auto-registered
  GameBanana names as suggestions but accepts any text.
- **Content filter** has no server-side equivalent either: no apiv11 endpoint
  can filter by visibility, so it is applied while walking pages (bounded by the
  same lookahead cap) and the browse cache key includes the selected mode.
- **Descriptions** are HTML fragments in GameBanana's `_sText` field (with
  `<br>`, `<b>`, `<font>`, `&nbsp;`, and occasional BBCode). Eous parses them
  into readable plain text — preserving paragraph and line breaks, list bullets
  and link labels/URLs — and renders that as text, so no raw markup or script is
  injected.
- Responses are cached on disk: browse/search 30 minutes, detail 2 hours,
  update checks 30 minutes, categories 12 hours. Cached pages are labelled
  `cached`.
- Requests use a stable `Eous/<version> (ZZMI mod manager; +https://github.com/loaf684/zzmm)`
  User-Agent, a 300 ms gap between request starts, and exponential backoff with
  `Retry-After` support on HTTP 429. Update checks remain capped at 25 mods and
  are serialized by the shared client.

### Archive support and the RAR trade-off

- **ZIP** uses the `zip` crate with only pure-Rust codecs (`deflate` via
  zlib-rs, deflate64, LZMA/XZ, PPMd) and rejects unsafe paths via
  `enclosed_name`. Encrypted ZIPs are not supported.
- **7z** uses `sevenz-rust2`, a pure-Rust implementation. LZMA/LZMA2 and the
  common BCJ/delta filters work; optional C-backed codecs are disabled. The
  high-level extractor performs traversal checks.
- **RAR** uses the `unrar` crate, which statically links RARLab's UnRAR
  extractor. Trade-offs:
  - It requires compiling C++ (the MSVC Build Tools are already required by
    Tauri), but there is **no DLL and no system dependency at runtime**.
  - It carries the UnRAR license terms (extraction/listing only; it cannot
    create archives).
  - RAR entry paths are validated against absolute/`..` components before
    extraction.
  - The pure-Rust `rar` crate was not chosen because it is older and less
    complete for solid/current RAR archives.

GameBanana downloads reuse this same installer pipeline: the archive is
downloaded to a temporary file first and then installed exactly like a dropped
archive.

### 3D preview

- Parses `[Resource*]` sections for `filename`, `stride` and `format`, matching
  ZZZ's split buffers (Position / Blend / Texcoord / IB) by component name. A
  relative `filename` resolves against the folder of the INI that declares it
  (3DMigoto semantics, also accepted as the same path from the mod root); a
  path-qualified name never resolves by bare name, and every resolved file must
  be a real file inside the mod folder. Variant ranking, the "declared by the
  mod-root INI" tiebreak and texture scopes all compare that resolving folder
  (`IniResource::scope_dir`), while `base_dir` keeps the caller's INI path for
  provenance and duplicate checks.
- When the INI is incomplete, ZZZ's default layout is used and **validated
  against the file sizes**: position stride 40 (falling back to
  36/32/24/20/16/12), texcoord stride 20 (or whichever stride yields exactly the
  position vertex count), and 16-bit indices unless the vertex count needs
  32-bit.
- `DXGI_FORMAT_R16_UINT` and `DXGI_FORMAT_R32_UINT` are honoured. A missing
  index format is inferred and the guess is rejected when any index exceeds the
  vertex count.
- Normals are computed in Rust (area-weighted) because the position buffer does
  not carry usable ones.
- DDS textures are decoded in Rust: BC1/BC2/BC3/BC4/BC5/BC6/BC7 plus
  uncompressed RGBA/BGRA/masked layouts. Only the base mip is read, and a source
  larger than 2048 px is decoded from every second (or Nth) block first, so a
  4K atlas costs a quarter of the decoder work for a preview that cannot show
  the difference; the result is box-downscaled to 2048 px. Decoded previews are
  cached for the life of the process, keyed by the file's path, length and
  modification time, so switching a mod's in-game toggle (which rebuilds the
  preview) or opening the same mod again re-decodes nothing.
- Each colour map crosses the IPC bridge once: `MeshPreview.textures` holds the
  data URL by key and every part points at it, so a mod that binds one atlas to
  six parts sends it six times less than it used to. The viewer uploads one GPU
  texture per key too, and releases whatever the current model no longer uses.
- Every part's geometry goes through meshoptimizer (`mesh_loader/optimize.rs`)
  before it crosses the IPC bridge. Vertices no triangle references are dropped
  and binary-identical ones collapse, which is what a dumped buffer needs most:
  a mod that draws 1,056 triangles out of a 38,536-vertex buffer ships 752
  vertices instead. The survivors and the triangles are then ordered for the
  GPU's post-transform cache and its fetch units (`optimize_vertex_cache` +
  `optimize_vertex_fetch_remap`), the same triangles with the same attributes,
  so the rendered frame is unchanged.
- The streams are then encoded with meshoptimizer's codecs and sent as base64 of
  the encoded bytes: the vertex codec per attribute stream and the index codec
  (16-bit triangle codec while the part's vertex count fits it, the 32-bit
  sequence codec beyond that, reported as `indexFormat`). The viewer decodes them
  with the same library's WebAssembly decoder, fetched on demand with the first
  preview. Measured on the library this was built against: 11.4 MB → 1.7 MB for
  a 250k-vertex dump, 1.75 MB → 0.84 MB for an already-tight one. The vertex
  codec is pinned to format version 0, because version 1 needs meshoptimizer
  0.23+ on the decoding side and three ships an older build.
- A triangle whose index reaches past the position buffer - a mis-decoded dump -
  is dropped before the codecs see it, and the viewer's own pass keeps the same
  drop as a safety net. The library indexes the vertex buffer with every index
  it is handed, so it must never be given one out of range.
- Geometry crosses the IPC bridge as base64 of those encoded bytes, and the
  preview log line reports what it costs (`mesh X MB on the wire (Y MB packed
  from Z MB of buffers)`).
- Viewer: embedded in the mod detail panel behind an **Image / 3D** tab, with
  orbit / zoom / pan, per-component visibility, an expand control that fills the
  window with the stage (Escape or the restore button docks it back), and
  automatic camera framing from the mesh bounds. Which parts are hidden belongs
  to the look the panel is giving the mod, not to the mod: closing the panel
  clears the selection, so the next visit starts from the whole model (the
  decoded mesh stays cached, so it comes back instantly), and a part a toggle
  drops is pruned from the selection instead of hiding a future part.
- **Shading**: the surface pass is a viewer-owned shader, not a PBR light sum:
  the mod's own texel (after the mod's recolour pass, below) multiplied by one
  ambient term and one soft key, `ambient + key * smoothstep(-0.35, 0.75, ndl)`
  with ambient `0.5` and key `0.5`. The two sum to exactly 1 on a surface facing
  the light, so a lit texel is reproduced unchanged and only the shadow side is
  a fraction of it: the preview shows the colour the mod means, from black
  leather to pale skin, with no exposure or tone curve of its own and therefore
  no darkening or bleaching the mod did not ask for. The key is aimed from the
  viewer's upper left and rotated by the camera's orientation once per frame
  (one quaternion rotation, no allocation), so the lit side follows the orbit
  the way the game lights the character relative to the view; pinned to the
  world, the visible half fell into shadow and the shading read as baked.
  There is no cel ramp, no rim, no highlight and no per-texel "shadow lift":
  each of those moved the authored colour (the rim and the lift had to be
  gated and measured against each other to stop halos and flat black), and the
  owner asked for the mod's own render instead of the viewer's.
  There is no ground plane and no shadow map, so the preview casts **no**
  shadow at all: what reads as a shadow is the ramp above plus the ink shell,
  and both follow the view with the light.
  Normals flip on back faces because mod meshes are not consistently wound.
  - **The mod's own recolour**: a Modding Studio mod ships a compute shader
    (`StudioSliders/recolor.hlsl`) that it runs over a diffuse before the game
    shades it, driven by `$ms_color_<id>_*` constants and one
    `run = CommandListMSColor_<id>` per recoloured object. The loader records the
    id per draw range (the same range split that already tracks the colour map),
    turns the constants into a spec, and the viewer applies the same transform to
    the sampled texel — including the mod's own gate, so a pass with `strength 0`
    or the untouched reset triple is left off. Without it a mod whose atlas is
    red but whose pass paints it black (`Eldreda Sunbringer Black Dress`) showed
    the raw red texture in the preview and black in game.
  - The Outline switch inks the shaded pass (a back-face shell); the Wire switch
    draws the same shaded material as triangle edges. There is no separate
    unlit/diffuse mode: the shaded pass already is the mod's own colour.
  - Ink is a back-face shell pushed in clip space, so its thickness is a
    constant number of CSS pixels at any zoom or window size; cut-out parts drop
    the shell over transparent texels so hair cards are not traced.
  - The backdrop is a neutral CSS gradient with a soft vignette, so the canvas
    stays transparent (no full-screen clear) and dark hair still separates from
    it.
- **Toggle controls**: the viewer lists the mod's `$variable` toggles that can
  change the rendered mesh and lets you switch them (e.g. show/hide a part)
  without editing the INI. A variable is offered only when a `[Key*]` section
  binds it with a `$var = ...` assignment — the mod's actual in-game controls —
  so `[Constants]` defaults, `[Present]`-derived guards, and condition-only
  internal flags are never exposed even when they change geometry. It must also
  be used in an `if` / `elif` / `else if` condition, have at least two known
  numeric values (from `$var = n` and comma-separated `$var = a, b` assignments
  plus `$var == n`/`$var != n` comparisons; a lone `0`/`1` is completed to the
  boolean pair), and have at least one alternative that changes the model
  fingerprint:
  renderable resources bound on an active path, the colour map resolved for each
  part and index buffer, and the `drawindexed` ranges with their colour maps.
  Normal/light/glow/mask maps and null placeholders are excluded from the
  fingerprint because the viewer never renders them, so a toggle that only
  rebinds one earns no control. `currentValue` is always one of `options`, and
  numeric options are ordered by value. Overrides are applied before `[Present]`
  replay (so a selector propagates to its derived guards) and again after it (so
  a direct override of a derived guard wins); only names the mod gates on and
  numeric values are accepted. Each change rebuilds the preview, keeping the
  last mesh visible until the new one lands and pruning hidden parts that the
  new mesh no longer contains. A change is **staged**: the preview shows it and
  the game keeps loading the saved values, so a variant can be tried on without
  touching `d3dx_user.ini`. **Save** writes the staged values to the loader's
  `d3dx_user.ini` and to the app's own store
  (`preview-toggles.json` in the app config folder, keyed by the mod folder and
  the INI that declares each variable). **Reset** is the undo: it drops the
  staged values and puts the preview back on the ones the game already loads.
  The panel marks
  staged values the game does not have yet ("Not saved", an amber badge on the
  stage) and disables Save while nothing differs; a stored value the preview has
  no control for is ignored when deciding that, so it cannot leave the row
  permanently dirty.
- **Applying a toggle while the game runs**: 3DMigoto restores every
  `global persist $var` from `d3dx_user.ini` at start and writes the file back
  from its in-memory values on exit and on F10 (`config_reload`), so a value
  written mid-session is clobbered at the loader's next save. When a save
  happens while the game process (`ZenlessZoneZero.exe`, checked with a
  Toolhelp process snapshot) exists, Eous arms one watcher per `d3dx_user.ini`.
  It polls only the file's size and modified time every 400 ms, waits 350 ms of
  quiet after a rewrite before reading (so a half-written file is never
  merged), and rewrites **only the keys Eous owns** — this mod's declared
  toggles under the INI that declares them; every other line the loader wrote
  is left byte-for-byte. Re-application is bounded per rewrite burst: 3
  applications, with a 5 s quiet gap starting a new burst, then the watcher
  stops and reports `bound`. After the game exits the watcher handles the final
  write and finishes with the values still in the file. A file that cannot be
  written (locked, read-only) reports `locked` instead of retrying silently.
  Status events (`preview:toggles-sync`) drive the note next to Reset. The
  store format is unchanged; the watcher keeps only the exact lines it wrote.
  Verified against the loader's documented behaviour (auto-save on exit/F10)
  and a simulated rewrite in `mesh_loader::sync` tests, not a live game run.
- The mesh is built only when the 3D tab is opened. Loading and failure states
  are shown in place with a retry button; warnings (missing UVs, inferred
  strides, undecodable textures) are listed separately instead of failing the
  whole preview.
- Blend buffers and skinning are not applied: the preview is the bind pose.

### Hotkeys

- **Lossless, line-based parser**: sections, comments, blank lines, ordering,
  inline comments and CRLF/LF endings survive every edit. A save rewrites only
  the characters of the key/type value being changed.
- `[Key*]` sections are flattened per mod for the detail panel: file, section,
  binding, action type (`activate` default, `hold`, `toggle`, `cycle`), option
  count, `condition`, `$variables` and settings. Only sections with a real key
  are offered for editing.
- **Key capture**: click *Rebind* and press a combination. Modifiers are written
  in `CTRL ALT SHIFT` order, browser keys map to 3DMigoto tokens (`VK_F1`,
  `VK_NUMPAD0`, `VK_OEM_4`, `VK_PRIOR`, …), and *Require no modifiers* writes
  `NO_MODIFIERS`.
- **Conflict warnings** across all enabled mods. Bindings are grouped when they
  can fire on the same key press: positive modifiers are additive in 3DMigoto,
  so `F1` and `CTRL F1` conflict, while `NO_CTRL F1` and `CTRL F1` do not.
- **Backups**: the first save of a file creates `<name>.ini.bak` (never
  overwritten) before an atomic temp-file + rename write.
- Encodings are preserved: UTF-8, UTF-8 with BOM, UTF-16LE and a byte-exact
  single-byte fallback for legacy ANSI files.
- Path safety: only relative `.ini` paths inside the selected mod folder are
  accepted (no `..`, drive letters, ADS names or control characters).

### Hash conflicts

- Reads enabled mods' `*.ini` files and extracts `hash = ...` lines from
  `[TextureOverride*]` sections, handling inline comments, `0x` prefixes and
  UTF-16LE INIs.
- Flags hashes shared by two or more **enabled** mods, with file/section/line
  details.

## Mod fixer (ZZZ-Mod-Fixer port)

Skin mods break after a game update because their INIs still contain the
character/IB/texture hashes of an older game version. The fixer rewrites those
hashes from a hash database bundled with the app, so it works offline and
without a Python install.

The engine is a port of
[ZZZ-Mod-Fixer](https://github.com/Vonksdesu/ZZZ-Mod-Fixer) (MIT, a continuation
of petrascyll's original). Only its **data** is reused - 100 per-character Python
modules flattened into `src-tauri/assets/zzz-mod-fixer/database.json` by
`translate_database.py`; see `NOTICE.md` there for provenance and the licence
text. The engine itself is independent Rust (`src-tauri/src/fixer/`).

### Command surface

| Command           | Inputs                              | Result |
| ----------------- | ----------------------------------- | ------ |
| `fixer_scan`      | `modsDir`                           | `{ scanned, skipped, ignored, files: [{ folder, iniPath, character, characters, updated: [{from,to,label,key,ignored}], additions: [{section,hash,label,key,ignored}], unsupported: [{command,hash,label,reason}], needsBufferPass, ignored, ignoredScope?, error? }] }` |
| `fixer_apply`     | `modsDir`, `iniPaths[]`, `snapshot` | `{ applied: [{iniPath, folder, character, fixedAt, snapshot, updated, additions, unsupported, needsBufferPass}], failed: [{iniPath,error}], needsBufferPass: [{iniPath, commands}], unchanged: [iniPath], ignored: [iniPath] }` |
| `fixer_undo`      | `modsDir`, `folder`                 | `{ restored: [iniPath], failed: [{iniPath,error}] }` |
| `fixer_state`     | -                                   | `{ ignored: [{folder, iniPath, key, label, ignoredAt}], snapshots: [{folder, capturedAt, files, iniPaths}] }` |
| `fixer_ignore`    | `folder`, `iniPath?`, `key?`, `label`, `ignored` | The new `fixer_state` view |
| `fixer_database_status` | -                           | Active database version/provenance + last check/install state |
| `fixer_database_check` | `manual`                     | Checks the signed feed; automatic checks are throttled and honour the auto-update setting, and auto-install a newer verified database |
| `fixer_database_update` | -                           | Downloads, verifies, stages and activates the published database (never a downgrade) |

- `fixer_scan` is read-only: no file, folder or snapshot is created.
- `apply`/`undo` refuse paths outside `modsDir` (canonicalised, so `..` and
  symlinks cannot escape). `undo` reads the stored originals from its snapshot
  folder, never from the caller.
- `files` lists only INIs that need something: updates, additions, unsupported
  commands, or an `error` when the file could not be processed (such a file is
  never written). A mod- or file-scoped ignore is not listed at all - `ignored`
  counts those INIs so the UI can point at the ignore list - while a file whose
  every recommendation is ignored one by one stays visible, marked `ignored`.
- A file whose only remaining work is buffer-level ends up in
  `needsBufferPass`, not in `applied`/`restored`: v1 does not touch `.buf` files,
  and the per-file `unsupported` list names the commands, so the UI can say the
  mod is *partly* fixed instead of claiming success.

### Signed fixer database updates

The fixer database is versioned JSON data translated from upstream's literal
Python data by `translate_database.py` (AST only; upstream is never imported or
executed). `schemaVersion` is 2 and `databaseVersion` is monotonic.

- The bundled asset is compiled in with `include_str!` and is the offline
  fallback. `Database::load_active` prefers
  `%APPDATA%\app.zzmm.desktop\fixer-db.json` when it passes the strict schema,
  and falls back to the bundled asset if it is absent or invalid.
- `fixer_scan` and `fixer_apply` load the active database per call and pass it to
  the engine, so a verified update changes what the next scan/apply uses.
- `fixer_database_status` reads disk only. `fixer_database_check` fetches a small
  signed manifest (`fixer-db.json`), validates its pin/date/size/SHA-256/schema,
  and records the last attempt/success/error. Automatic checks run at most every
  six hours, do nothing when `fixerAutoUpdate` is false, and install a newer
  database themselves. **Check now** bypasses both. `fixer_database_update` is
  the explicit button and works even with automatic updates off.
- A download is bounded (8 MiB), its detached minisign signature is verified
  over `Eous-FIXER-DB-V1\n` + payload with the compile-time pinned public key,
  then its size, SHA-256 and full schema are checked. Unknown fields (including
  code-like keys), unknown commands, unknown argument keys, malformed hashes and
  inconsistent counts are rejected.
- `databaseVersion` must be greater than the active version and the game version
  may not go backwards. Equal/older payloads are refused.
- The verified bytes are written to `fixer-db.json.new`, re-read and revalidated,
  the previous active database is copied to `fixer-db.backup.json`, and only then
  is the staged file atomically renamed into place. Any failure keeps the
  previous database; nothing is written for a failed check.
- The signed feed lives on the dedicated `fixer-db` release (created with
  `--latest=false`), so it cannot replace the app updater's `latest.json`.
  `.github/workflows/fixer-database.yml` does the translation, signing,
  independent `minisign` verification and upload. See `docs/fixer-upstream.md`.
- Offline fixing is unaffected: no network call is required for scan, apply or
  undo, and feed failures only change the database panel.

### Undo snapshots

Upstream's `Ini.save()` moves every original into
`(.ini) Caches` as `DISABLED_BACKUP_<unixtime>_<basename>.txt`, i.e. one more
copy on every run; mods fixed after several game updates leave a pile nobody can
tell apart, and its rollback has to guess which copy to put back. Eous keeps a
**bounded, per-mod** snapshot instead (`fixer::undo`):

```
%APPDATA%\app.zzmm.desktop\fixer-undo\<ID>\<mod>-<fingerprint>\
  manifest.json         { version, folder, capturedAt, files: [{ iniPath, stored }] }
  000.bin, 001.bin ...  the pre-fix bytes of each ini this run wrote
```

The importer id is part of the path because two games can both hold a mod folder
with the same name: without it, the second game's snapshot would overwrite the
first one's.

- `fixer_apply` captures the bytes it read **before** rewriting, one snapshot per
  mod written in that run. A later apply on the same mod **replaces** the
  snapshot (`remove_dir_all` + `rename` of a temp folder), so there is at most
  one snapshot per mod however many times it is fixed, and undo always goes back
  to the state right before the **most recent** fix - not one from two updates
  ago.
- A second apply that finds nothing to do does not touch the snapshot, so the
  last fix stays undoable until something newer replaces it.
- Applying with `snapshot: false` **discards** any snapshot the mod still had:
  undo can then never claim to reverse a fix it has no originals for.
- The folder name is the readable mod name plus an FNV-1a fingerprint of the
  normalized path, so the mapping is stable across app versions and has no index
  to keep in sync. Stored files are indexed and named in the manifest, so two
  INIs called `merged.ini` in one mod stay distinguishable (upstream's rollback
  cannot tell them apart).
- `fixer_state` lists every snapshot it can read, newest capture first; a folder
  without a readable manifest (a leftover temp folder, a hand-broken snapshot) is
  not offered.
- `fixer_undo(modsDir, folder)` validates each recorded ini against the Mods
  folder, writes the stored bytes back with the project's temp-file + rename, and
  consumes the files that came back. A file that could not be restored (deleted
  mod, missing stored copy, locked file) stays in the manifest, so the retry
  redoes only the failure instead of a partly applied undo losing the rest.
- Nothing is written into the mod folder, and no `.buf` copies are made because
  no `.buf` file is rewritten.

A file fixed by upstream's tool can still be rolled back by it; Eous's undo does
not read those `DISABLED_BACKUP_*` files.

### Ignoring a fix

Some mods simply do not work with a hash rewrite (the tool they were built for
disagrees with the fix, or the author's own patch is in the file). The Mod Fixer
therefore keeps a **persistent ignore list**, at three scopes, most specific
first:

| Scope | How it is stored | What it does |
| ----- | ---------------- | ------------ |
| One recommendation | `iniPath` + `key` (`hash:<from>><to>`, `section:<hash>:<section>`) | That one hash rewrite or section insert is skipped |
| One ini | `iniPath` only | Every fix in that file is skipped, and the row is hidden from the scan |
| One mod | `folder` only | Every fix in every ini under that folder is skipped, and all of them are hidden |

- Storage: `fixer-<ID>.json` in the app config folder (`fixer::store`, one file
  per importer), written with
  the project's temp-file + rename; a file that cannot be parsed is moved aside
  instead of being overwritten. Ignoring **never touches a mod's ini** - only
  this file changes. A file written by the version that also kept a per-fix
  history still loads: the unknown field is dropped and the ignore list is
  preserved as it is.
- `fixer_scan` **hides** an ini ignored as a mod or a file: the row is not
  reported and the file is not even read. `FixerScanResult::ignored` counts them
  so the UI can say how many are hidden, and the ignore list panel is where they
  are unignored again. A file whose every recommendation is ignored one by one is
  still listed (marked `ignored`, with each fix `ignored`) so those single fixes
  stay visible and unignorable.
- `fixer_apply` enforces the list itself: a file- or mod-scoped ignore is checked
  before the file is even read, and an ignored recommendation is skipped inside
  the engine (`engine::run_with_ignore`), so the UI cannot bypass it.
- Fixes are bundled per stale hash in the database: a hash's entry usually holds
  `update_hash` plus the section insert and IB check that only make sense once
  the file carries the newer hash. Ignoring the rewrite therefore skips that
  whole bundle, and all of its rows are reported as ignored. Ignoring only a
  section insert leaves the hash rewrite (and the IB check for the same hash)
  working.
- Scan and apply run the *same* filtered engine, so a report never promises a
  write that an apply with the same list will not make (no INI is mutated in
  either direction while ignoring).

### The Mod Fixer page

The page reads `fixer_state` on mount, so the ignore list and the undo snapshots
survive leaving the route and coming back (and an app restart). It shows the
scan (minus hidden rows), the ignore list, and one "Undo" row per mod with a
snapshot; per-fix history is deliberately gone - a fix accumulates nothing and
the only question the page answers afterwards is "put this mod back one fix".

### Deviations from upstream

Every one of these is deliberate; `cargo test` covers the ones that could regress
quietly.

| Upstream | Eous | Why |
| -------- | ---- | --- |
| Reads and writes the whole file in Python text mode, so every line ending becomes the platform's (CRLF on Windows, LF elsewhere; a mixed-endings file is normalised) | Keeps each line's own ending; inserted lines use the file's dominant ending | A fix should be a minimal diff that looks right in any editor, and CRLF must survive on any platform |
| `splitlines()` + `'\n'.join()` for captured and reinserted sections | Line objects with their original endings | Same reason - unrelated lines stay byte-identical |
| `comment_sections`/`comment_commandlists`/`remove_section`/`transfer_indexed_sections` | Not run; reported as unsupported | Unused by the shipped data (and `transfer_indexed_sections` reads a field its own constructor rejects) |
| Rebuilds a hash's IB sections (remove + reinsert) | Edits `run = CommandListSkinTexture` in place | Upstream drops repeated unindexed sections and can reorder sections of one hash; in-place editing keeps the file's structure |
| `gb2312` else abort the file | `gb2312` when it round-trips, else a byte-preserving single-byte fallback | A file that is neither still gets fixed instead of being skipped, and never gets corrupted |
| `hash` scan skips a hash on the file's first line (`\n` prefix) | Scans every line | Upstream's regex artefact; matching a hash literally is never wrong |
| `hash = abc` as a *prefix* matches target `abc` | Exact (case-insensitive) comparison | Never rewrites a line whose hash merely starts with a known one |
| Always "touches" a file whose hash is known | Touches only when a line actually changed | Keeps the second run a true no-op |
| Rewrites into an `update_hash` cycle (Grace `89d903ba` <-> `d21f32ad`) | Detects the cycle, reports it, writes nothing | Upstream rewrites both ways on every run: the file gains two comment lines each time and never settles |

## Architecture

All filesystem, archive, INI, mesh, texture, network and text work happens in
Rust as Tauri commands, including character detection, the category catalog,
GameBanana description parsing and the storefront shelf grouping. React owns
presentation and view state only (components, filtered views, toasts,
localStorage preferences, and the bundled portrait asset lookup, which is a
Vite build-time concern).

```
src/
  lib/api/            Typed wrappers around invoke() + ApiError normalisation
  store/              Zustand stores (settings, mods, hotkeys, browse, preview)
  components/         Reusable UI primitives, app shell, drag-drop overlay
  features/installed/ Scan results, grouping, cards, detail panel, loadouts
  features/browse/    GameBanana grid and mod detail page
  features/hotkeys/   KeyCapture control used by the mod detail panel
  features/preview/   Shared three.js ModelViewer
  features/settings/  Settings page
src-tauri/src/
  error.rs            thiserror enum serialised as { code, message }
  games.rs            XXMI importer table: id, game, exe/folder names, GameBanana row
  state.rs            App state (settings cache + paths)
  settings/           model, atomic store, path resolution, detection, commands
  mods/               scanner, metadata, characters, category catalog, actions, asset scope, commands
  installer/          archive detection/extraction, root detection, install, commands
  ini_parser/         lossless INI parser, encodings, bindings, conflicts, commands
  fixer/              ZZZ-Mod-Fixer port: hash database, rewrite engine, undo snapshots, ignore list, upstream revision check, commands
  mesh_loader/        resource scanning, buffer decoding, preview command, toggle watcher
  texture/            DDS header parsing, BCn decoding, PNG previews
  api/                GameBanana client, TTL cache, browse/detail/updates, storefront shelves, description parsing, download, commands
  updater/            signed in-app update check/download/install + progress events
  window_state.rs     post-restore work-area clamp for the main window
  util.rs             dependency-free RFC 3339 timestamps
```

IPC commands:

| Command              | Purpose                                                |
| -------------------- | ------------------------------------------------------ |
| `get_settings`       | Persisted settings + resolved paths + folder state     |
| `save_settings`      | Validate, normalise, persist, refresh thumbnail scope  |
| `validate_mods_dir`  | Cheap existence/shape check for the edited path        |
| `choose_mods_folder` | Native folder picker (returns `null` on cancel)        |
| `detect_mods_dirs`   | Ranked list of detected Mods folders                   |
| `scan_mods`          | Scan installed mods, metadata, hashes and conflicts    |
| `set_mod_enabled`    | Toggle `DISABLED_`, then rescan                         |
| `delete_mod`         | Permanently delete a mod folder, then rescan           |
| `open_mod_folder`    | Open a mod (or the Mods root) in Explorer              |
| `get_mod_details`    | Preview images, folder size, install date and notes    |
| `set_mod_notes`      | Persist per-mod notes in `.zzmm.json`, then rescan      |
| `rename_mod`         | Rename a folder while preserving its enabled state      |
| `change_mod_preview` | Pick and copy a new `preview.*` image                   |
| `open_external_url`  | Open an http(s) URL in the default browser              |
| `apply_mod_states`   | Apply many enable/disable changes with a safety backup |
| `set_mod_character`  | Persist a manual character override (`characterManual`) |
| `list_character_categories` | Roster + synced GameBanana categories + targets  |
| `list_loadouts`      | Saved loadout summaries                                |
| `save_loadout`       | Snapshot the current enabled/disabled state            |
| `delete_loadout`     | Remove a saved loadout                                 |
| `apply_loadout`      | Switch to a saved state, reporting missing/failed mods |
| `install_archives`   | Extract/install local archives, then report outcomes   |
| `browse_gamebanana`  | One page of GameBanana mods (cursor-based)             |
| `get_gamebanana_mod` | Mod detail, gallery and file list                      |
| `get_gamebanana_categories` | GameBanana root mod categories                 |
| `browse_gamebanana_rails` | Dashboard shelf: trending character mods, grouped |
| `install_gamebanana_mod` | Download a file and install it, with progress      |
| `check_mod_updates`  | Compare installed file IDs with GameBanana             |
| `list_mod_ini_files` | INI files inside one mod folder                       |
| `get_mod_hotkeys`    | Active bindings flattened across one mod's INI files  |
| `read_mod_ini`       | Parsed document + sections + hotkeys (backend only)    |
| `save_mod_ini_raw`   | Raw save endpoint, not exposed in the UI              |
| `update_ini_setting` | Change/insert one setting, losslessly (hotkey saves)   |
| `scan_hotkey_conflicts` | Bindings from all enabled mods that overlap        |
| `load_mod_preview`   | Buffers + textures for one mod; accepts toggle overrides |
| `get_preview_toggles` | The toggle values the app remembers for one mod        |
| `save_preview_toggles` | Persist one mod's toggle values for preview and game  |
| `fixer_scan`         | Read-only: which mods carry outdated hashes            |
| `fixer_apply`        | Rewrite chosen INIs, snapshotted per mod for undo      |
| `fixer_undo`         | Put one mod back from its single undo snapshot         |
| `fixer_state`        | The persistent ignore list and restorable snapshots    |
| `fixer_ignore`       | Ignore/unignore a mod, an INI or one recommendation    |
| `check_app_update`   | Signed manifest check; `configured: false` without a pubkey |
| `install_app_update` | Download, verify, and hand the package to the installer |

## Application updates

`tauri-plugin-updater` reads `plugins.updater.endpoints` (the `latest.json`
asset on the newest GitHub release) and verifies the downloaded package against
`plugins.updater.pubkey`. The signature check runs before the installer is
launched and cannot be disabled; `dangerousInsecureTransportProtocol` and the
invalid-certificate overrides stay off. When `pubkey` is missing or empty the
plugin is not registered at all, the check command returns `configured: false`,
and the UI never offers a download — a local build therefore stays update-inert
instead of trusting an unsigned file.

`plugins.updater.requireSignedVersion` adds a second check on that signature: the
Tauri CLI records the app version in the signature's trusted comment, which the
signature covers, and the plugin rejects a manifest whose `version` differs — so
a tampered feed cannot pair a new version number with the (validly signed)
installer of an older release.

A check that finds nothing newer also reads the feed's own `version` (the same
`latest.json`, as a plain GET with the shared HTTP client). The plugin only
reports "there is an update" or "there is not", so without that field a local or
not-yet-published build — one *newer* than the feed — is indistinguishable from a
release that is simply current, and the panel would claim "newest published
release" for a feed that is behind. With it the panel says which of the two it
is, and a failure to read the manifest only costs the label.

The private key is supplied only through `TAURI_SIGNING_PRIVATE_KEY` while
building the release bundles; it is never committed. `latest.json` is generated
by `scripts/make-updater-manifest.mjs`, which refuses to run without a public
key, without a `.sig` for each bundle, or when a `.sig` carries a different
minisign key ID than `plugins.updater.pubkey` names, so a release signed with the
wrong key stops before the manifest exists. `pnpm test:scripts` covers that
guard.

## Thumbnail access (asset protocol)

`app.security.assetProtocol` is enabled with an empty static scope. When settings
are saved, at startup, and before each scan, Rust grants the asset protocol
recursive access to the configured Mods folder. `convertFileSrc` then serves a
preview image such as `preview.png` or `xxx_preview.webp` without copying files
or base64-encoding them.

## Security

### Webview CSP

Release builds use a strict policy (`app.security.csp` in `tauri.conf.json`):

```
default-src 'self';
connect-src 'self' ipc: http://ipc.localhost;
img-src 'self' asset: http://asset.localhost data: https://*.gamebanana.com;
style-src 'self' 'unsafe-inline';
script-src 'self' 'wasm-unsafe-eval';
font-src 'self' data:;
worker-src 'none';
media-src 'self';
object-src 'none'; frame-src 'none'; base-uri 'self';
form-action 'none'; frame-ancestors 'none'
```

Each relaxation is there for a specific feature:

| Source                        | Needed by                                             |
| ----------------------------- | ----------------------------------------------------- |
| `ipc:`, `http://ipc.localhost` | Tauri's command and event bridge                     |
| `asset:`, `http://asset.localhost` | Local thumbnails via the asset protocol          |
| `data:` on `img-src`          | DDS texture previews, sent as PNG data URLs           |
| `https://*.gamebanana.com`    | Remote thumbnails, galleries and avatars              |
| `'unsafe-inline'` on `style-src` | React `style` props (card sizes, drag overlay)    |
| `'wasm-unsafe-eval'` on `script-src` | `WebAssembly.instantiate`, i.e. three's meshopt decoder that unpacks the preview geometry |

`script-src` stays `'self'` apart from `'wasm-unsafe-eval'`: the production
bundle loads no CDN script, uses no `eval`, and contains no inline script.
`'wasm-unsafe-eval'` permits `WebAssembly.compile`/`instantiate` only, which the
preview's meshopt decoder needs — it does not enable `eval` or `new Function`.
Tauri appends its own nonces and hashes to the policy at build time for the code
it injects.

`app.security.devCsp` is a separate, slightly relaxed policy used only by
`pnpm tauri dev` — it adds `http://localhost:1420` and `ws://localhost:1420` so
Vite's inline React-refresh preamble and HMR socket work. It is never shipped.

### Error handling

- Rust commands return `AppError` (`thiserror`), serialised as
  `{ code, message }`. `src/lib/api/client.ts` normalises every `invoke` result
  into an `ApiError`, and `toUserMessage` turns anything thrown — including raw
  strings and non-`Error` values — into toast text.
- Feature stores keep failures in state (`scanError`, `detailError`,
  `hotkeyError`, `conflictError`, `loadError`, …) and render the shared
  dismissible `Notice` component with a retry action. Dismissing an error keeps
  the page usable while a background request stays failed. Actions that change
  the disk (enable, delete, install, save hotkey) raise toasts.
- A render crash is caught by `src/components/ErrorBoundary.tsx`, which shows
  the message, the component stack, and a reload button instead of leaving a
  blank window.
- Unhandled promise rejections are logged and surfaced as a toast in
  `main.tsx`, so a missed `catch` is visible rather than silent.
- Backend panics are avoided in command paths: `unwrap`/`expect` appear only in
  `#[cfg(test)]` code, HTTP client construction failure becomes a network
  error, and a failed event loop is logged before exiting non-zero (the release
  profile sets `panic = "abort"`, so a panic would otherwise close the app with
  no message).

## Regenerating the app icon

The icon source is the 1024 px artwork `src-tauri/app-icon.png` — the finished
image, already masked to a squircle (superellipse exponent 5, so the corners are
transparent and the shape reaches every edge midpoint). The platform icon set is
generated from it:

```bash
pnpm tauri icon src-tauri/app-icon.png -o src-tauri/icons
```

Then copy `src-tauri/icons/icon.png` over `src/assets/app-icon.png`.

Windows uses `icon.ico` (taskbar, Start menu, the NSIS installer and its
uninstaller), and the bundler also emits the
`Square*Logo.png` / `StoreLogo.png` sizes for the Microsoft Store. `index.html`
uses the same image as the favicon. The sidebar's brand slot belongs to the game
switcher, which draws each game's own icon, so there is nothing to keep in sync
between the two.

The command also writes `ios/` and `android/` folders into the output directory.
This app is Windows-only and does not track them — delete both after a
regeneration.

## Known limitations / notes

- The Mod Fixer is Zenless Zone Zero only: another game's Fixer page says there
  is no fixer for it, and the commands behind it answer
  `fixer_unsupported_game`, because the hash database and the INI rewrites built
  on it are ZZZ patch data.
- Bundled character portraits and the built-in roster are Zenless Zone Zero's. A
  group synced from another game's GameBanana tree uses GameBanana's own icon and
  has no bundled portrait.
- Character grouping for unlinked mods is heuristic; ambiguous names fall into
  **Uncategorized**. UI and Bangboo targets are recognized from the folder and
  display name only, so a local mod whose title never says "UI" or "Bangboo" has
  to be categorized from the detail panel.
- Delete is permanent (no Recycle Bin integration) and is confirmed in the UI.
- Installing a mod with an existing name creates a suffixed copy rather than
  replacing files in place. Updates install a new folder and disable the old
  one; the old folder is not deleted automatically.
- The character filter is a substring match on GameBanana subcategory names, so
  unusual names ("Jane", "Pulchra") may also match unrelated mods.
- GameBanana has no download-count sort in apiv11, and encrypted archives can
  never be installed automatically.
- Encrypted ZIP/RAR archives and unusual 7z codecs are not supported.
- Hash conflict detection covers `[TextureOverride*]` `hash` lines only.
- The mod fixer handles the INI half of ZZZ-Mod-Fixer only: texcoord remaps,
  colour-format shrinks and blend-index updates need a pass over `.buf` files
  (v1) and are reported as `requires the buffer pass` instead of being applied,
  so the affected GLB-sized files keep their old layout until that pass exists.
  Files that need it are marked in the scan/apply results; the mod itself is
  still partly fixed (its hashes and sections are rewritten).
- The fixer's hash database is versioned data translated from upstream's
  literal modules (`src-tauri/assets/zzz-mod-fixer/NOTICE.md`). The app updates
  it from the signed feed without downloading or executing upstream Python; the
  versioned JSON hash catalogs are not a substitute for the fix commands. Buffer
  commands remain detected but not applied - see `docs/fixer-upstream.md`.
- The fixer scans every line, so a hash on an INI's first line is found and
  rewritten (upstream's `\n`-prefixed pattern misses it). It never follows
  symlinked folders while scanning, and a fix that adds or multiplies a section
  needs that hash's own `[TextureOverride...]`/`[ShaderOverride...]` section:
  when the INI has none, the run reports the file as an error and writes
  nothing rather than a partial fix.
- The INI parser treats every physical line independently, so 3DMigoto line
  continuations are preserved but not understood as one value.
- The UI exposes only hotkey key/type editing; raw INI editing is not available.
- GameBanana descriptions are converted to plain text, so author-chosen colours,
  font sizes and inline images are not reproduced.
- Hotkey conflicts compare bindings only, not `condition` expressions, so two
  mods with mutually exclusive conditions are still reported.
- The 3D preview ignores the blend buffer, so models are shown in bind pose;
  vertex colours and morphs are not applied.
- Texture previews are capped at 2048 px and only the base mip is decoded.
- Merged or custom vertex layouts that fit no known stride are skipped with a
  warning instead of guessed further.
- The CSP still allows inline **styles** (`'unsafe-inline'` on `style-src`),
  because React `style` props (card sizes, drag overlay) cannot be nonced from
  this codebase. Scripts are restricted to `'self'` and no web workers are
  allowed (`worker-src 'none'`).
- `devCsp` is deliberately looser than the shipped policy (Vite HMR needs
  inline scripts and a websocket); treat only release builds as hardened.
- No Authenticode code signing is configured; Windows SmartScreen will warn on
  unsigned installers. Updater packages carry a separate minisign signature
  that the app verifies before launching the installer.
- Automatic updates require `plugins.updater.pubkey` to match the key that
  signed the release; a build without it reports updates as not configured.
- Updating a portable `zzmm.exe` installs the regular per-user build; the
  portable file itself is not replaced.
