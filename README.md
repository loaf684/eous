<div align="center">

# Eous

[![Release](https://img.shields.io/github/v/release/loaf684/eous)](https://github.com/loaf684/eous/releases)
[![Platform](https://img.shields.io/badge/platform-Windows%2010%2F11%20x64-0078D6?logo=windows&logoColor=white)](#requirements)
[![Tauri 2](https://img.shields.io/badge/Tauri-2-24C8D8?logo=tauri&logoColor=white)](https://tauri.app)
[![Rust 1.93+](https://img.shields.io/badge/Rust-1.93%2B-000000?logo=rust&logoColor=white)](https://www.rust-lang.org)
[![TypeScript 5.7](https://img.shields.io/badge/TypeScript-5.7-3178C6?logo=typescript&logoColor=white)](https://www.typescriptlang.org)

<br />

<img src="src-tauri/icons/icon.png" alt="Eous icon" width="150" />

### Mod manager for every XXMI game

Zenless Zone Zero, Genshin Impact, Honkai: Star Rail, Wuthering Waves, Arknights: Endfield and Honkai Impact 3rd — one mod library per game, on the ZZMI / XXMI (3DMigoto) loaders.

[Download](https://github.com/loaf684/eous/releases) · [Documentation](docs/TECHNICAL.md) · [Report bug](https://github.com/loaf684/eous/issues) · [Request feature](https://github.com/loaf684/eous/issues)

</div>

Eous keeps one mod library per game organized: link the Mods folder of every XXMI model importer you use, and it scans them, groups mods by character, installs unpacked folders and `.zip` / `.7z` / `.rar` archives, checks GameBanana for updates, and previews meshes and GPU-native DDS textures in 3D. Local-first, with no account and no telemetry.

## Contents

- [Screenshots](#screenshots)
- [Features](#features)
- [Requirements](#requirements)
- [Install](#install)
- [Build from source](#build-from-source)
- [Quick start](#quick-start)
- [Architecture](#architecture)
- [Privacy and safety](#privacy-and-safety)
- [Known limitations](#known-limitations)
- [Development](#development)
- [Credits](#credits)

## Screenshots

<table>
  <tr>
    <td align="center" colspan="2">
      <img src="docs/screenshot-preview.png" alt="Expanded 3D Studio preview with Anime shading, LightMap/MaterialMap support, camera presets, 3D thumbnail snapshot, live in-game toggle rail, and per-part visibility" width="100%" />
      <br />
      <strong>Expanded 3D Preview: GPU-native DDS textures, Studio / Anime / Flat shading, LightMap &amp; MaterialMap (<code>Mat</code>), camera presets, 3D snapshot, live in-game toggles, and part chips</strong>
    </td>
  </tr>
  <tr>
    <td align="center" width="50%">
      <img src="docs/screenshot-installed.png" alt="Installed library grouped by character with folder and archive install buttons, sorting, card size slider, and character sidebar" width="100%" />
      <br />
      <strong>Installed Library: character grouping, folder &amp; archive install, quick search (<code>Ctrl+K</code>), and sort controls</strong>
    </td>
    <td align="center" width="50%">
      <img src="docs/screenshot-sfw-blur.png" alt="Full mod library with titlebar SFW privacy blur toggle active" width="100%" />
      <br />
      <strong>SFW Privacy Blur (<code>Ctrl+Shift+B</code>): instant blur across Installed and Browse thumbnails</strong>
    </td>
  </tr>
  <tr>
    <td align="center" width="50%">
      <img src="docs/screenshot-detail.png" alt="Mod detail drawer with docked 3D preview in Studio mode, MaterialMap shading, in-game toggles, favorite star, and quick actions" width="100%" />
      <br />
      <strong>Mod Inspector: docked 3D Studio viewer, favorite star, prev/next navigation, and quick actions</strong>
    </td>
    <td align="center" width="50%">
      <img src="docs/screenshot-hotkeys.png" alt="Mod details panel showing custom tag editor, hotkey conflict warnings across enabled mods, and inline key rebinding" width="100%" />
      <br />
      <strong>Tags &amp; Hotkeys: custom tags, cross-mod hotkey conflict warnings, and inline key rebinding</strong>
    </td>
  </tr>
  <tr>
    <td align="center" width="50%">
      <img src="docs/screenshot-conflicts.png" alt="Hash conflict resolution panel listing colliding INI sections with inline Inspect and Disable buttons" width="100%" />
      <br />
      <strong>Hash Conflict Resolution: inspect colliding INI overrides and disable conflicting mods inline</strong>
    </td>
    <td align="center" width="50%">
      <img src="docs/screenshot-loadouts.png" alt="Per-game loadouts panel to snapshot, overwrite, and restore enabled mod setups" width="100%" />
      <br />
      <strong>Per-Game Loadouts: snapshot, overwrite, and switch enabled mod setups with automatic backups</strong>
    </td>
  </tr>
  <tr>
    <td align="center" width="50%">
      <img src="docs/screenshot-browse.png" alt="GameBanana storefront with featured hero banner, trending shelves, SFW filter, and direct GameBanana URL paste jump" width="100%" />
      <br />
      <strong>GameBanana Storefront &amp; URL Paste: featured hero, curated shelves, SFW filter, and instant <code>Open #ID</code> URL jump</strong>
    </td>
    <td align="center" width="50%">
      <img src="docs/screenshot-browse-detail.png" alt="GameBanana mod detail page with image gallery, download stats, archive file selector, and one-click Install to Mods folder button" width="100%" />
      <br />
      <strong>GameBanana Mod Page: gallery navigation, archive file picker, and one-click install</strong>
    </td>
  </tr>
  <tr>
    <td align="center" width="50%">
      <img src="docs/screenshot-fixer.png" alt="Mod Fixer showing verified signed hash database status, INI scan summary, selectable mod fixes, undo snapshot option, and ignore list" width="100%" />
      <br />
      <strong>Mod Fixer: signed hash database feed, INI scan summary, per-mod fixes, undo snapshots, and ignore list</strong>
    </td>
    <td align="center" width="50%">
      <img src="docs/screenshot-settings.png" alt="Settings page with 6-game XXMI profile switcher open for ZZZ, Genshin, HSR, Wuthering Waves, Endfield, and HI3rd alongside Mods directory detection" width="100%" />
      <br />
      <strong>Multi-Game XXMI Profiles &amp; Settings: switch between ZZMI, GIMI, SRMI, WWMI, EFMI, and HIMI with auto-detected Mods folders</strong>
    </td>
  </tr>
</table>

## Features

- **Game profiles** — Eous detects every XXMI model importer on the machine (`ZZMI`, `GIMI`, `SRMI`, `WWMI`, `EFMI`, `HIMI`). The switcher at the top of the sidebar shows the active game with that game's own icon and points the whole app — Installed, Browse, Fixer and Preview — at it. Each game keeps its own Mods folder link, GameBanana category tree and character roster, so switching never mixes two libraries.
- **Library** — Scan the Mods folder, group mods by character, search quickly (`Ctrl+K`), sort (character, favorites, name, enabled, hotkeys), and enable or disable mods with the `DISABLED_` prefix. Hash conflicts between enabled mods are flagged with inline inspect and disable actions.
  - Grouping uses the `.zzmm.json` sidecar, the fixer database's hashes, folder and INI names, resource names, and finally INI comments and readmes — so a hand-installed mod with a generic folder name is still filed correctly.
  - A name read from a mod's files carries a `content` badge, and is only accepted when those files agree on one character.
  - Folders with no INI, texture dumps, shader caches, and temp/system folders are not listed as mods.
  - Ambiguous names land in **Uncategorized** instead of being guessed.
- **Favorites, tags & SFW blur** — Star-pin favorite mods, assign custom tags with autocomplete (stored in `.zzmm.json`), filter by Favorites or Tag, and toggle **SFW / Privacy Blur** from the titlebar or with `Ctrl+Shift+B` to blur thumbnails and galleries across Installed and Browse.
- **Bulk actions** — Multi-select mods via checkboxes, `Ctrl`-click, or `Shift`-range (`Esc` to clear) and run batch **Enable**, **Disable**, **Assign Character**, **Add Tag**, **Save Loadout**, or **Delete**.
- **Characters** — Each game lists its own characters, straight from its GameBanana category tree: Zenless's `Character Skins`, Genshin's and Star Rail's `Skins/Characters`, Wuthering Waves' flat `Skins`, Endfield's `Skins/Operators`. Every one of them has an icon — GameBanana's own image, or, on Zenless, the Zenless Zone Zero Wiki's portrait — and the list is what Browse's character filter, the sidebar and the mod picker offer, so a new character needs no app update.
  - A mod Eous cannot place asks once which character it belongs to (with a **Skip all** option), then moves into that group.
  - You can also change any mod's category by hand from its detail panel. The choice is stored with the mod (a `manual` badge) and kept on later scans until you reset it to automatic detection.
- **GameBanana & download queue** — Browse, search, filter and sort the active game's mods, see **Installed** badges on cards, paste any `gamebanana.com/mods/<id>` URL anywhere in the app to open its page immediately, and install without leaving Eous. A collapsible bottom-left **Download Queue** manages up to 2 concurrent downloads with live progress, cancel, retry, and dismiss controls.
- **Folders & archives** — Drop unpacked mod folders or `.zip` / `.7z` / `.rar` archives anywhere (or pick them from the toolbar). Wrapper folders, multi-part outfits (`body/`, `face/`) and multi-mod packs are detected, and existing folders are never overwritten. A new mod is enabled unless another mod for the same character is already installed.
- **Mod updates** — Compare stored file IDs against GameBanana, inspect expandable **Notes & files** changelogs, pick a specific archive file, or click **Update all**. Updates install beside the old folder and disable it instead of deleting it.
- **Mod Fixer** — Scan every INI in the Mods folder against the community hash database, review the proposed rewrites, and apply the selected fixes with a per-mod undo snapshot. Keep an ignore list for rows that must stay untouched. The database is Zenless Zone Zero's patch data, so a profile the fixer has no data for shows a plain "no Mod Fixer for this game" page — no scan, ignore list or undo — instead of the other game's; its ignore list and undo snapshots are kept per game.
  - The page shows the active database version, checks a signed data feed, and can install a newer verified database without downloading or running upstream Python. The bundled asset stays as the offline fallback.
- **3D preview** — Render a mod's mesh and textures across XXMI loaders (including compute-skinned pool buffers, ORFix normal/diffuse precedence, and WWMI `vb4` texcoords) using a **GPU-native DDS pipeline** (direct BC1/BC3/BC5/BC7 uploads up to native 8K with embedded mipmaps and shader-side normal Z reconstruction) and zero-copy binary `ZZMP` mesh IPC.
  - Switch between **Studio**, **Anime**, and **Flat** shading, toggle LightMap/MaterialMap shading (`Mat`), ink outline, wireframe, floor grid, backdrop tone, turntable spin, camera presets (Front / Back / Face), per-part visibility/solo, and in-game toggle states.
  - A mod's own recolour pass is applied, so a "Black Dress" whose atlas is red is black here too.
  - **Capture 3D view as thumbnail** snapshots the current 3D pose directly to `preview.png` inside the mod folder.
  - Full viewer hotkeys: `1`/`2`/`3` shading, `O` outline, `W` wireframe, `M` material maps, `G` floor, `Space` spin, `R` reset camera, `F` expand.
  - Toggle changes are staged in the preview and written to the game only when you press Save. Closing the panel restores the saved view.
- **Hotkeys** — View and rebind hotkeys inline, detect conflicts across enabled mods, keep per-mod notes, and write a one-time `.ini.bak` on the first save.
- **Loadouts** — Snapshot which mods are enabled (or save directly from a bulk selection), overwrite existing loadouts, and switch back later without touching mods added afterward. Loadouts are kept per game, so switching profiles never lists another game's setups.

## Requirements

- Windows 10 or 11 (x64)
- [WebView2 runtime](https://developer.microsoft.com/microsoft-edge/webview2/) — preinstalled on Windows 11 and most Windows 10 machines
- [XXMI Launcher](https://github.com/SpectrumQT/XXMI-Launcher) with the model importer for the game you mod (ZZMI, GIMI, SRMI, WWMI, EFMI or HIMI)

## Install

Download a prebuilt release — two executables, nothing else:

| Asset | Notes |
| --- | --- |
| `Eous_<version>_x64-setup.exe` | NSIS installer; per-user, no administrator prompt; upgrades an existing install in place |
| `Eous_<version>_x64_portable.exe` | Standalone; nothing installed, needs WebView2 |

`latest.json` in the same release is the signed in-app updater manifest; the installer's signature lives inside it, so no separate `.sig` files are published.

> **Portable users, read this first:** Check for updates from the portable exe installs/upgrades the per-user NSIS copy under `%LOCALAPPDATA%\Eous` — the installer relaunches that copy — and never rewrites the portable file you launched, which keeps its version. To stay fully portable, download the new portable exe instead of updating in place.

The executables are not Authenticode-signed, so Windows SmartScreen may warn about an unknown publisher. In-app updates are separately signed with the project's updater key and verified before the installer runs; the updater private key is never shipped. Running an installer over an existing Eous keeps `%APPDATA%\app.zzmm.desktop` (settings, loadouts, fixer state) and the linked Mods folder untouched.

### Build from source

Requires Node.js 20+, pnpm 10+, Rust 1.93+ (MSVC), and the C++ Build Tools ("Desktop development with C++").

```bash
pnpm install
pnpm tauri dev      # run the desktop app
pnpm tauri build    # build zzmm.exe and the NSIS installer
```

`pnpm dev` serves only the UI; Tauri commands need `pnpm tauri dev`.

`pnpm tauri build` also signs the updater packages, so it requires `TAURI_SIGNING_PRIVATE_KEY`. Contributors without the key can build a local installer with `pnpm tauri build --config "{\"bundle\":{\"createUpdaterArtifacts\":false}}"`.

| Artifact | Path |
| --- | --- |
| Portable | `src-tauri/target/release/zzmm.exe` |
| NSIS | `src-tauri/target/release/bundle/nsis/Eous_<version>_x64-setup.exe` |

## Quick start

1. Install XXMI Launcher and let it set up the model importer for your game.
2. Pick the game in **Settings → Game profile**, then link its `.../XXMI Launcher/<importer>/Mods` folder (auto-detection suggests common paths for every supported game).
3. Install a mod by dropping an unpacked folder or archive, pasting a GameBanana URL, or browsing GameBanana. It is enabled automatically, unless another mod for the same character is already installed.
4. Press **F10** in-game to reload the importer.

## Architecture

Filesystem, archive, INI, mesh, texture, network and text work runs in Rust behind Tauri commands — the per-game profile table, character detection, the category catalog, GameBanana description parsing and the storefront shelf grouping included. React owns presentation and view state.

| Layer | Choice |
| --- | --- |
| Shell | Tauri v2 (Rust) |
| UI | React 18 + TypeScript + Vite 6 (lazy-split routes & 3D chunks) |
| State | Zustand + React Router 7 |
| 3D | three.js + React Three Fiber (GPU-native DDS BC1/BC3/BC5/BC7 + CPU fallback) |
| Mesh codec | meshoptimizer (`meshopt`) over zero-copy binary `ZZMP` IPC |
| Archives | `zip`, `sevenz-rust2`, `unrar` |
| HTTP | `reqwest` + on-disk TTL cache |
| Tests | Rust unit tests (`cargo test`), Vitest + `ts-rs` IPC contract tests, Node script tests |

See [docs/TECHNICAL.md](docs/TECHNICAL.md) for commands, data layout, and API notes, and [docs/rendering-compatibility.md](docs/rendering-compatibility.md) for mesh and texture behavior.

## Privacy and safety

- GameBanana requests and downloads go directly from your machine; there is no Eous proxy or central server, and GameBanana sees your IP address.
- Requests use a stable `Eous/<version>` User-Agent, a 300 ms gap, and exponential backoff on HTTP 429. Responses are cached for 30 minutes to 12 hours.
- No telemetry. Settings, loadouts, cache, and downloads live in `%APPDATA%\app.zzmm.desktop`; logs are in `%LOCALAPPDATA%\app.zzmm.desktop\logs\eous.log`.
- The Mod Fixer checks a signed data feed at most once every six hours (and when you press **Check now**). It downloads a versioned JSON database only, verifies a domain-separated minisign signature, schema and monotonic version, and atomically activates it after staging; the previous database is kept as a backup. It never downloads or runs upstream Python, and offline fixing keeps using the bundled database when the feed is unreachable.
- The feed is built by a scheduled GitHub Action from upstream's literal data with a static AST translator (no upstream code is executed) and published as a signed `fixer-db` release. It never becomes the app's `latest` release.
- App updates come from the signed release feed on GitHub. The updater verifies the package against the public key pinned in the build before running the installer, and `plugins.updater.requireSignedVersion` additionally rejects a feed that announces a version the package was not signed for; signature verification cannot be disabled, and a build without a configured key reports updates as unavailable.
- Mods install as new folders; existing folders are never overwritten, updates disable the old folder, and deletes require confirmation (no Recycle Bin).
- Hotkey saves write a one-time `.ini.bak`; downloaded archives are deleted after installation.

## Known limitations

- Windows only; encrypted ZIP/RAR archives and some 7z codecs are unsupported.
- Character grouping is heuristic; ambiguous names land in **Uncategorized** rather than being guessed. UI and Bangboo-targeted mods group under GameBanana's **UI** and **Bangboo Skins** categories instead.
- The 3D preview shows the bind pose (no skeletal animation or morph targets; game-specific HLSL shaders are approximated with Studio, Anime, and Flat PBR lighting over diffuse, normal, light, and material maps). GPU-compressed DDS textures upload with embedded mipmaps up to the GPU's texture size limit (up to 8192 px), while CPU-decoded fallbacks cap at 4096 px.
- Hotkey conflicts compare keys, not `condition` expressions.
- GameBanana descriptions render as plain text, and the API exposes no download-count sort.

See the [technical reference](docs/TECHNICAL.md) for the full list.

## Development

```bash
pnpm typecheck                # tsc --noEmit
pnpm test                     # Vitest frontend + ts-rs IPC contract tests
pnpm test:scripts             # release-manifest signature-key guard
pnpm build                    # type-check + production bundle
cargo check --all-targets --manifest-path src-tauri/Cargo.toml
cargo test  --lib         --manifest-path src-tauri/Cargo.toml
```

`cargo test --lib` also regenerates `ts-rs` TypeScript bindings under `src/types/generated/`, which `pnpm test` checks for compile-time lockstep with `src/types/preview.ts`. The icon source is the 1024 px squircle artwork `src-tauri/app-icon.png`; regenerate the platform set with `pnpm tauri icon src-tauri/app-icon.png -o src-tauri/icons`, then copy `src-tauri/icons/icon.png` over `src/assets/app-icon.png` (the browser favicon).

Signed release builds need `TAURI_SIGNING_PRIVATE_KEY`; see [docs/RELEASING.md](docs/RELEASING.md) for the keypair, the `plugins.updater.pubkey` field, GitHub secrets, and `scripts/make-updater-manifest.mjs`.

## Credits

Thanks to [ZZMI/XXMI](https://github.com/SpectrumQT/XXMI-Launcher), [3DMigoto](https://github.com/bo3b/3Dmigoto), and [GameBanana](https://gamebanana.com); built with Tauri, React, Vite, and three.js.

Issues and pull requests are welcome at [loaf684/eous](https://github.com/loaf684/eous). © 2026 bread.
