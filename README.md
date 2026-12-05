<div align="center">

# ZZMM

[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Release](https://img.shields.io/github/v/release/loaf684/zzmm)](https://github.com/loaf684/zzmm/releases)
[![Platform](https://img.shields.io/badge/platform-Windows%2010%2F11%20x64-0078D6?logo=windows&logoColor=white)](#requirements)
[![Tauri 2](https://img.shields.io/badge/Tauri-2-24C8D8?logo=tauri&logoColor=white)](https://tauri.app)
[![Rust 1.93+](https://img.shields.io/badge/Rust-1.93%2B-000000?logo=rust&logoColor=white)](https://www.rust-lang.org)
[![TypeScript 5.7](https://img.shields.io/badge/TypeScript-5.7-3178C6?logo=typescript&logoColor=white)](https://www.typescriptlang.org)

<br />

<img src="src-tauri/icons/icon.png" alt="ZZMM icon" width="150" />

# Zenless Zone Mod Manager

A desktop mod manager for Zenless Zone Zero, built for the ZZMI / XXMI (3DMigoto) loader.

[Download](https://github.com/loaf684/zzmm/releases) · [Documentation](docs/TECHNICAL.md) · [Report bug](https://github.com/loaf684/zzmm/issues) · [Request feature](https://github.com/loaf684/zzmm/issues)

</div>

ZZMM keeps a Zenless Zone Zero mod library organized: it scans your Mods folder, groups mods by character, installs `.zip` / `.7z` / `.rar` archives, checks GameBanana for updates, and previews meshes and textures in 3D. Local-first, with no account and no telemetry.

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
- [Credits and license](#credits-and-license)

## Screenshots

<table>
  <tr>
    <td align="center" width="50%">
      <img src="docs/screenshot-installed.png" alt="ZZMM Installed page filtered to Anby, showing two enabled mod cards" width="100%" />
      <br />
      <strong>Installed: mod library grouped by character</strong>
    </td>
    <td align="center" width="50%">
      <img src="docs/screenshot-browse-detail.png" alt="GameBanana mod page inside ZZMM with a one-click install button" width="100%" />
      <br />
      <strong>Browse: GameBanana mod page with one-click install</strong>
    </td>
  </tr>
  <tr>
    <td align="center" width="50%">
      <img src="docs/screenshot-hotkeys.png" alt="ZZMM hotkey editor showing conflicts across enabled mods, inline rebinding controls, and a per-mod notes field" width="100%" />
      <br />
      <strong>Hotkeys: conflict warnings, inline rebinding, per-mod notes</strong>
    </td>
    <td align="center" width="50%">
      <img src="docs/screenshot-preview.png" alt="3D model preview of a Belle mod with part visibility and in-game toggle controls" width="100%" />
      <br />
      <strong>3D preview: mesh, parts, and in-game toggle states</strong>
    </td>
  </tr>
  <tr>
    <td align="center" colspan="2">
      <img src="docs/screenshot-fixer.png" alt="Mod Fixer page showing the scan summary, per-mod fix list, and ignore list" width="100%" />
      <br />
      <strong>Mod Fixer: scan stale hashes, review fixes, keep an ignore list</strong>
    </td>
  </tr>
</table>

## Features

- **Library** — scan the Mods folder, group by character, enable/disable with the `DISABLED_` prefix, and flag hash conflicts between enabled mods. Grouping reads the sidecar, the fixer database's hashes, the folder/INI names, the names of the resources a mod ships, and finally INI comments and readme files, so a hand-installed mod with a generic folder name is still filed by character; names found that way carry a `content` badge and are only accepted when the files agree on one character. Anything that is not a mod — a folder with no INI, a texture dump, a shader cache, a temp or system folder — is not listed at all, and a name that merely resembles a character (`Orphee Magnuson`) lands in **Uncategorized** instead of being guessed from the mod's contents.
- **Loadouts** — snapshot the library's enabled/disabled state and restore it later without touching mods added afterward.
- **GameBanana** — browse, search, filter and sort ZZZ mods, open a mod page, and install without leaving the app.
- **Mod updates** — compare stored file IDs against GameBanana; updates install beside the old folder and disable it instead of deleting.
- **App updates** — check the signed release feed on launch and install a newer ZZMM without leaving the app. The installer upgrades in place; settings, the fixer database, and downloaded mods are kept.
- **Archives** — drop `.zip` / `.7z` / `.rar` anywhere; wrapper folders and multi-mod packs are detected, and existing folders are never overwritten. A new mod is enabled unless another mod for the same character is already installed.
- **Mod Fixer** — scan every INI in the Mods folder against the community hash database, review the proposed rewrites, apply selected fixes with a per-mod undo snapshot, and keep an ignore list for rows that should stay untouched. The page shows the active database version, checks a signed data feed, and can install a newer verified database without downloading or running upstream Python; the bundled asset remains the offline fallback.
- **3D preview** — render a mod's mesh and decoded DDS textures from its INI, with per-part visibility, wireframe, and controls for the mod's part/visibility toggles (bind pose). Closing the panel puts every part back on, so the next visit starts from the whole model. The preview shows the mod's own colour: a Modding Studio mod's recolour pass (its `recolor.hlsl` constants) is applied, so a "Black Dress" whose atlas is red is black here too. Toggle changes are staged in the preview and written to the game only when you press Save.
- **Characters** — the sidebar portrait for a character comes from the bundled roster, and for a category GameBanana added since falls back to GameBanana's own icon from the daily category sync, so a new character needs no app update. Installing a mod ZZMM cannot place (an archive named after nobody, a pack with no character names in it) asks once which character it belongs to, and the mod moves into that group. Any mod's category can also be changed by hand from its detail panel: the picker offers the roster plus the GameBanana categories the daily sync knows, and the choice is stored with the mod (a `manual` badge) so later scans leave it alone until you reset it to automatic detection.
- **Hotkeys** — view and rebind hotkeys inline, detect conflicts across enabled mods, attach notes to a mod, and create a one-time `.ini.bak` on first save.
- **Window memory** — restore the last window position, size, and maximized state, clamped to the current display's work area.

## Requirements

- Windows 10 or 11 (x64)
- [WebView2 runtime](https://developer.microsoft.com/microsoft-edge/webview2/) — preinstalled on Windows 11 and most Windows 10 machines
- XXMI Launcher with ZZMI to load mods in-game

## Install

Download a prebuilt release — two executables, nothing else:

| Asset | Notes |
| --- | --- |
| `ZZMM_<version>_x64-setup.exe` | NSIS installer; per-user, no administrator prompt; upgrades an existing install in place |
| `ZZMM_<version>_x64_portable.exe` | Standalone; nothing installed, needs WebView2 |

`latest.json` in the same release is the signed in-app updater manifest; the
installer's signature lives inside it, so no separate `.sig` files are
published.

The portable executable installs nothing itself, but its in-app updates do: the
`windows-x86_64` updater target is an NSIS installer on purpose. **Check for
updates** run from an unbundled `ZZMM_<version>_x64_portable.exe` therefore
installs or upgrades the per-user NSIS copy under `%LOCALAPPDATA%\ZZMM` — the
installer relaunches that copy — and never rewrites the portable file you
launched, which keeps its version. To stay fully portable, download the new
portable exe instead of updating in place.

The executables are not Authenticode-signed, so Windows SmartScreen may warn
about an unknown publisher. In-app updates are separately signed with the
project's updater key and verified before the installer runs; the updater
private key is never shipped. Running an installer over an existing ZZMM keeps
`%APPDATA%\app.zzmm.desktop` (settings, loadouts, fixer state) and the linked
Mods folder untouched.

### Build from source

Requires Node.js 20+, pnpm 10+, Rust 1.93+ (MSVC), and the C++ Build Tools ("Desktop development with C++").

```bash
pnpm install
pnpm tauri dev      # run the desktop app
pnpm tauri build    # build zzmm.exe and the NSIS installer
```

`pnpm dev` serves only the UI; Tauri commands need `pnpm tauri dev`.

`pnpm tauri build` also signs the updater packages, so it requires
`TAURI_SIGNING_PRIVATE_KEY`. Contributors without the key can build a local
installer with
`pnpm tauri build --config "{\"bundle\":{\"createUpdaterArtifacts\":false}}"`.

| Artifact | Path |
| --- | --- |
| Portable | `src-tauri/target/release/zzmm.exe` |
| NSIS | `src-tauri/target/release/bundle/nsis/ZZMM_<version>_x64-setup.exe` |

## Quick start

1. Install XXMI Launcher and let it set up ZZMI.
2. Link your `.../XXMI Launcher/ZZMI/Mods` folder in **Settings** (auto-detection suggests common paths).
3. Install a mod by dropping an archive or browsing GameBanana. It is enabled
   automatically, unless another mod for the same character is already installed.
4. Press **F10** in-game to reload ZZMI.

## Architecture

Filesystem, archive, INI, mesh, texture, network and text work runs in Rust behind Tauri commands — character detection, the category catalog, GameBanana description parsing and the storefront shelf grouping included. React owns presentation and view state.

| Layer | Choice |
| --- | --- |
| Shell | Tauri v2 (Rust) |
| UI | React 18 + TypeScript + Vite 6 |
| State | Zustand + React Router 7 |
| 3D | three.js + React Three Fiber |
| Archives | `zip`, `sevenz-rust2`, `unrar` |
| HTTP | `reqwest` + on-disk TTL cache |

See [docs/TECHNICAL.md](docs/TECHNICAL.md) for commands, data layout, and API notes, and [docs/rendering-compatibility.md](docs/rendering-compatibility.md) for mesh and texture behavior.

## Privacy and safety

- GameBanana requests and downloads go directly from your machine; there is no ZZMM proxy or central server, and GameBanana sees your IP address.
- Requests use a stable `ZZMM/<version>` User-Agent, a 300 ms gap, and exponential backoff on HTTP 429. Responses are cached for 30 minutes to 12 hours.
- No telemetry. Settings, loadouts, cache, and downloads live in `%APPDATA%\app.zzmm.desktop`; logs are in `%LOCALAPPDATA%\app.zzmm.desktop\logs\zzmm.log`.
- The Mod Fixer checks a signed data feed at most once every six hours (and when you press **Check now**). It downloads a versioned JSON database only, verifies a domain-separated minisign signature, schema and monotonic version, and atomically activates it after staging; the previous database is kept as a backup. It never downloads or runs upstream Python, and offline fixing keeps using the bundled database when the feed is unreachable.
- The feed is built by a scheduled GitHub Action from upstream's literal data with a static AST translator (no upstream code is executed) and published as a signed `fixer-db` release. It never becomes the app's `latest` release.
- App updates come from the signed release feed on GitHub. The updater verifies the package against the public key pinned in the build before running the installer, and `plugins.updater.requireSignedVersion` additionally rejects a feed that announces a version the package was not signed for; signature verification cannot be disabled, and a build without a configured key reports updates as unavailable.
- Mods install as new folders; existing folders are never overwritten, updates disable the old folder, and deletes require confirmation (no Recycle Bin).
- Hotkey saves write a one-time `.ini.bak`; downloaded archives are deleted after installation.

## Known limitations

- Windows only; encrypted ZIP/RAR archives and some 7z codecs are unsupported.
- Character grouping is heuristic; ambiguous names land in **Uncategorized**
  rather than being guessed from a mod's contents. Any mod's category can be
  set by hand from its detail panel — the choice is stored in the mod and later
  scans keep it until you reset it to automatic detection. UI and
  Bangboo-targeted mods group under GameBanana's **UI** and **Bangboo Skins**
  categories instead.
- The 3D preview shows the bind pose (no skinning, morphs, or normal maps); textures are capped at 1024 px and the base mip only.
- Hotkey conflicts compare keys, not `condition` expressions.
- GameBanana descriptions render as plain text, and the API exposes no download-count sort.

See the [technical reference](docs/TECHNICAL.md) for the full list.

## Development

```bash
pnpm typecheck                # tsc --noEmit
pnpm build                    # type-check + bundle
pnpm test:scripts             # release-manifest signature-key guard
cargo test  --manifest-path src-tauri/Cargo.toml
cargo check --manifest-path src-tauri/Cargo.toml
```

`package.json` has no JS lint and no app test script; `test:scripts` covers only
`scripts/`. Regenerate icons with `node scripts/generate-icon.mjs` and `pnpm tauri icon src-tauri/app-icon.png -o src-tauri/icons`.

Signed release builds need `TAURI_SIGNING_PRIVATE_KEY`; see [docs/RELEASING.md](docs/RELEASING.md) for the keypair, the `plugins.updater.pubkey` field, GitHub secrets, and `scripts/make-updater-manifest.mjs`.

## Credits and license

Thanks to [ZZMI/XXMI](https://github.com/SpectrumQT/XXMI-Launcher), [3DMigoto](https://github.com/bo3b/3Dmigoto), and [GameBanana](https://gamebanana.com); built with Tauri, React, Vite, and three.js.

Issues and pull requests are welcome at [loaf684/zzmm](https://github.com/loaf684/zzmm). [MIT](LICENSE) © 2026 bread.
