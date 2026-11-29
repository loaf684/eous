# Releasing ZZMM

ZZMM ships signed updater packages. The app verifies every download against the
minisign public key pinned in `src-tauri/tauri.conf.json`
(`plugins.updater.pubkey`) and refuses to install anything that does not match.
The private key is never committed.

## One-time signing setup

Generate the keypair once (the owner keeps the private key):

```powershell
pnpm tauri signer generate -w $env:USERPROFILE\.tauri\zzmm.key
```

This writes:

- `zzmm.key` — private key. Never commit or upload it anywhere except the
  GitHub Actions secret below.
- `zzmm.key.pub` — public key. Safe to commit and publish.

Put the **public key** (the single line in `zzmm.key.pub`) into
`src-tauri/tauri.conf.json`:

```json
"plugins": {
  "updater": {
    "endpoints": [
      "https://github.com/loaf684/zzmm/releases/latest/download/latest.json"
    ],
    "pubkey": "<contents of zzmm.key.pub>"
  }
}
```

A missing or empty `pubkey` means "updates not configured": the plugin is not
registered, the app never checks and never downloads, and the release workflow
refuses to build. No placeholder key is committed.

`plugins.updater.requireSignedVersion` is `true` in the same config: a client
then also rejects a feed whose `version` differs from the version recorded in
the signature's trusted comment, so a tampered manifest cannot pair a new
version number with the (validly signed) installer of an older release. The
Tauri CLI writes that version itself (`tauri build` since 2.12.0); a signature
made by hand needs `tauri signer sign --app-version`. Releases signed before the
CLI recorded a version carry none and are rejected, so re-sign and re-publish
any release users can still update from before relying on this flag — none exist
yet, because no updater-enabled release has been published.

## GitHub secrets

Repository → Settings → Secrets and variables → Actions:

| Secret | Value |
| --- | --- |
| `TAURI_SIGNING_PRIVATE_KEY` | The **contents** of `zzmm.key` (recommended for Actions; a path only works when that file exists on the runner). |
| `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | The key's password, if one was set. Omit the secret when the key has no password. |

## Release flow

1. Merge the release PR after owner approval.
2. Bump `version` in `package.json`, `src-tauri/Cargo.toml` and
   `src-tauri/tauri.conf.json` (all three must agree).
3. Push the tag:

   ```bash
   git tag v1.0.5
   git push origin v1.0.5
   ```

4. `.github/workflows/release.yml` runs `pnpm tauri build` with the signing key,
   stages the portable executable, generates `latest.json`, and creates a
   **draft** release.
5. Inspect the draft: both installers, both `.sig` files, the portable exe, and
   `latest.json`. Confirm the manifest has `windows-x86_64`,
   `windows-x86_64-nsis`, `windows-x86_64-msi` and non-empty `signature` values.
6. Publish the draft. Until then `releases/latest/download/latest.json` still
   resolves to the previous release, so nobody is offered the new build.

## Manual release (no Actions)

```powershell
$env:TAURI_SIGNING_PRIVATE_KEY = "<contents of zzmm.key>"
$env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = "<password, if any>"
pnpm tauri build

$version = (Get-Content src-tauri/tauri.conf.json -Raw | ConvertFrom-Json).version
node scripts/make-updater-manifest.mjs
Copy-Item src-tauri/target/release/zzmm.exe "ZZMM_${version}_x64_portable.exe"

gh release create "v$version" --draft --generate-notes `
  "src-tauri/target/release/bundle/nsis/ZZMM_${version}_x64-setup.exe" `
  "src-tauri/target/release/bundle/nsis/ZZMM_${version}_x64-setup.exe.sig" `
  "src-tauri/target/release/bundle/msi/ZZMM_${version}_x64_en-US.msi" `
  "src-tauri/target/release/bundle/msi/ZZMM_${version}_x64_en-US.msi.sig" `
  "ZZMM_${version}_x64_portable.exe" `
  latest.json
```

The artifact names come from the Tauri bundler; verify them if the product
name or locale changes.

## Rules

- Never disable signature verification (`dangerousInsecureTransportProtocol`,
  invalid-certificate overrides) and never turn off `createUpdaterArtifacts` in
  a release build.
- Never commit the private key, paste it into an issue, or attach it to a
  release. Only the public key belongs in the repository.
- Never publish a draft whose `.sig` files are missing or whose manifest was
  generated without the key. `scripts/make-updater-manifest.mjs` refuses to write
  `latest.json` unless every bundle `.sig` is a parseable minisign signature made
  with the key ID named by `plugins.updater.pubkey`, so a release signed with the
  wrong key stops before the draft. `pnpm test:scripts` covers that guard,
  including malformed and empty signatures.
- Keep `plugins.updater.requireSignedVersion` at `true` (the release workflow
  checks it) so an update cannot be pinned to a version it was not signed for.
- Keep previous release tags and assets (v1.0.0–v1.0.6): users on old versions
  still need their own signed manifests to update.
- Rotating the keypair cannot be pushed by an update: clients verify against
  the key baked into their running build. Ship a transitional release signed
  with the old key that embeds the new public key, or require a manual
  reinstall.