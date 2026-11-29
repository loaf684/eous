# Mod Fixer upstream data

The Mod Fixer compares INIs against `src-tauri/assets/zzz-mod-fixer/database.json`,
a flattened copy of the community hash data from
[Vonksdesu/ZZZ-Mod-Fixer](https://github.com/Vonksdesu/ZZZ-Mod-Fixer). The Rust
engine is ZZMM's own; only the data comes from upstream.

This page records why the app checks upstream instead of updating itself, and
the reviewed workflow for shipping new data.

## What upstream publishes

Checked 2026-11-29 against the repository:

| Path | Shape | What it is |
| --- | --- | --- |
| `Source Codes/Assets/PlayerCharacterPYData/*.py` | Python modules | The fix data. Each module defines `get_hash_commands(...)` returning `{hash: [(Command, args), ...]}` with `log`, `update_hash`, `add_section_if_missing`, `multiply_section_if_missing`, `comment_commandlists`, buffer remaps, and so on. `generate_database.py` loads these modules with `importlib` and executes them. |
| `Source Codes/ZZZHashIDCharactersDatabase/{1024p,2048p}/Database_<game>/*.json` | JSON arrays | Raw per-component hash catalogs: `component_name`, `draw_vb`, `position_vb`, `texcoord_vb`, `blend_vb`, `ib`, `object_indexes`, `texture_hashes`. They list current hashes, not transitions or fix commands. |
| GitHub releases | `.exe` only | No data asset, manifest, or versioned database is attached. |

Two branch facts matter:

- Upstream's README says source updates now happen only on the `gui-version`
  branch; `main` "will serve solely for providing key information". The
  `gui-version` branch carries newer character modules and catalog folders
  (through game 3.3) than `main`.
- The bundled asset was generated from `main` at
  `0aa483d6abbe40ba83d7a9d4b59f24a43b987c35` (2026-11-21, game version 3.0), as
  recorded in `src-tauri/assets/zzz-mod-fixer/NOTICE.md`. The check therefore
  tracks `gui-version` and shows the bundled `main` commit separately.

### Why the JSON catalogs are not a drop-in replacement

The catalog files are useful as a current-hash inventory, but they cannot drive
this engine:

- They contain no `update_hash` or section/`CommandList` operations. A stale
  mod needs those bundled per hash, not just a new hash value.
- Deriving old-to-new transitions by diffing two game-version folders is
  ambiguous: component names change (`Hair-头发` vs `Hair 头发`), entries repeat
  per object, texture hashes are nested per object, and absent/renamed
  components would silently skip fixes.
- A new catalog folder does not even guarantee changed hashes. Anby's 3.2 and
  3.3 entries were identical when checked; the Python modules are where the
  actual fix set is curated.
- Upstream's own tools do not read the catalog. All five Python tools in
  `Source Codes/` (`zzz-mod-fixer-gui.py`, `zzz-mod-fixer.py`,
  `zzz-mod-fixer-rollback.py`, and the two remappers) contain no
  `ZZZHashID`/`Database_` reference (verified by searching them on the
  `gui-version` branch).

Running the Python modules would mean executing remotely supplied code inside
ZZMM. Parsing them statically in Rust would still be a new interpreter with no
upstream contract. Neither is a safe automatic sync, so the app does not do
either.

## What the app does

`fixer::upstream` (Rust) and `UpstreamPanel` (React) implement the safe boundary:

1. On launch, after a delay, `fixer_upstream_check` runs at most once every six
   hours. The Fixer page's **Check now** button always runs it.
2. The check calls the GitHub API for the `gui-version` branch head and the
   `2048p` catalog listing. It validates the branch name, 40-hex commit SHA,
   commit date, catalog shape, entry count and response size before accepting
   anything.
3. The result is stored in `%APPDATA%\app.zzmm.desktop\fixer-upstream.json` with
   a temp-file + rename. A failure records the error and keeps the previous
   revision; the compiled database is never written.
4. The panel shows the bundled source/revision/game version, the tracked branch
   and remote revision/catalog version, the last successful check, the last
   failure, and whether a port is required.
5. Scan, apply and undo never depend on the check. If GitHub is down or the app
   is offline, the bundled database still fixes mods.

`update-available` is intentionally not an update button. It means the tracked
upstream revision differs from the bundled commit and a maintainer needs to port
it.

## Reviewed port workflow

This is a maintainer change, not something the running app does.

1. Note the tracked revision and catalog version shown by **Check now**, or
   query them directly:

   ```bash
   git ls-remote https://github.com/Vonksdesu/ZZZ-Mod-Fixer refs/heads/gui-version
   ```

2. Review the upstream change in a throwaway checkout. Read the character
   modules; never copy them into ZZMM or run them as part of the app. Look for
   new command classes, changed signatures, and new game-version data.
3. Port anything new to the Rust engine first (`src-tauri/src/fixer/engine.rs`).
   `generate_database.py` fails on an unknown command or parameter, and
   `cargo test` asserts every command the asset declares is implemented or
   explicitly classified as buffer-pass work.
4. Regenerate the asset from the reviewed checkout, from the repository root:

   ```bash
   python src-tauri/assets/zzz-mod-fixer/generate_database.py \
     --source <reviewed-checkout> \
     --out src-tauri/assets/zzz-mod-fixer/database.json
   ```

   `generate_database.py` executes the character modules it reads; that is why
   this step is offline and reviewed, never a runtime download. Do not add a
   network mode to the app.

5. Update `REF`, `REF_DATE`, `GAME_VERSION` and the source note in
   `src-tauri/assets/zzz-mod-fixer/NOTICE.md` to the exact commit and game
   version used. Bump the pin deliberately; never leave it on an implicit
   branch head.
6. Run the narrow checks:

   ```bash
   cargo test --manifest-path src-tauri/Cargo.toml fixer
   cargo check --manifest-path src-tauri/Cargo.toml
   pnpm typecheck
   ```

7. Ship the regenerated `database.json` in a ZZMM release. The asset is
   `include_str!`-compiled, so users get it by updating ZZMM, not by pressing
   **Check now**.

After the release, the status panel reports the new bundled commit; if it still
differs from `gui-version`, the remaining difference is a reviewed decision,
not a failed check.