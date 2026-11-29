# Fixer data: static translation and the signed feed

The Mod Fixer compares INIs against a versioned JSON database. The data comes
from [Vonksdesu/ZZZ-Mod-Fixer](https://github.com/Vonksdesu/ZZZ-Mod-Fixer); the
Rust engine in `src-tauri/src/fixer/` is ZZMM's own implementation. Upstream's
fix data is Python, so the only safe boundary is:

- **never execute upstream source** — a static AST translator reads the modules
  and writes JSON;
- **never trust a downloaded database without a signature** — the release
  workflow signs a domain-separated envelope with the repository release key;
- **never replace a working database with an unverified one** — the app stages,
  validates and only then atomically activates, keeping the previous file.

## Upstream shape (verified 2026-11-29)

`Source Codes/Assets/PlayerCharacterPYData/*.py` on `gui-version` (100 modules at
`aac198dad41ec519e3fe75e74e34ae2c06e30736`) is pure data. Every module is:

```python
CHARACTER_INFO = {"name": "...", "game_versions": ["2.2", ..., "3.3"]}

def get_hash_commands(log, update_hash, ...):
    """docstring"""
    return {
        "d131acb1": [
            (log, ("2.1: ... Hash",)),
            (add_ib_check_if_missing,),
        ],
        ...
    }
```

There is no control flow, no function call in the returned data, no computed
argument, and no module-level effect beyond the `CHARACTER_INFO` literal. The
translator enforces exactly that shape and rejects everything else, so a future
upstream change cannot be silently mistranslated.

Commands used by that revision: `log`, `add_ib_check_if_missing`,
`add_section_if_missing`, `multiply_section_if_missing`, `update_hash`,
`skip_unfixable_update`, `transfer_indexed_sections`,
`zzz_13_remap_texcoord`, `zzz_12_shrink_texcoord_color`,
`update_buffer_blend_indices`.

The versioned JSON catalogs under `ZZZHashIDCharactersDatabase/` are **not** used:
they list current per-component hashes only, with no `update_hash`, section or
`CommandList` transitions. Derivations from them would invent behavior.

## Translator

`src-tauri/assets/zzz-mod-fixer/translate_database.py`:

- parses with Python's `ast` module only (no `importlib`, `exec`, `eval`,
  `compile` or subprocess);
- allows only literal constants, tuples, lists and dicts, plus `CHARACTER_INFO`
  and the command parameter names;
- binds positional arguments to reviewed parameter names, so an upstream
  signature change fails rather than shifting arguments;
- derives `source.gameVersion` from the maximum `CHARACTER_INFO.game_versions`;
- emits deterministic JSON with `schemaVersion: 2` and a caller-supplied
  monotonically increasing `databaseVersion`;
- performs no network access.

Tests: `python -m unittest test_translate_database` (7 tests) covers literal
extraction, argument binding, duplicate-hash last-wins, deterministic output,
rejection of control flow/calls/unknown commands, and a module containing a
side effect proving the source is never executed.

Regenerate the bundled fallback deliberately:

```bash
python src-tauri/assets/zzz-mod-fixer/translate_database.py \
  --source <text-only checkout> \
  --out src-tauri/assets/zzz-mod-fixer/database.json \
  --ref <40-hex> --ref-date <YYYY-MM-DD> --version <next>
```

## Signed publication

`.github/workflows/fixer-database.yml` runs every six hours and on demand:

1. checks out the upstream **data directory only** (as text);
2. rejects the run when the upstream revision equals the published manifest's
   `ref` (unless forced);
3. runs the translator with `databaseVersion = max(published, bundled) + 1`;
4. writes `fixer-db.json` (schema, version, game version, ref, date, size,
   SHA-256);
5. signs two canonical envelopes with the repository release key:

   ```
   ZZMM-FIXER-DB-V1\n          + database.json
   ZZMM-FIXER-DB-MANIFEST-V1\n  + fixer-db.json
   ```

   Only those exact bytes are signed. Signatures are never printed.
6. verifies both signatures independently with `minisign` against the pinned
   public key;
7. uploads `database.json`, `database.json.sig`, `fixer-db.json` and
   `fixer-db.json.sig` to a dedicated published release tagged `fixer-db`.

The release is created with `--latest=false`. That matters: the app updater uses
`releases/latest/download/latest.json`, and an ordinary data release would
otherwise take over that URL. Database clients use the fixed tag URL
`https://github.com/loaf684/zzmm/releases/download/fixer-db/...`.

### Signing key and threat model

No dedicated database key secret exists. The workflow therefore uses the
existing repository-held release key (`TAURI_SIGNING_PRIVATE_KEY`), which is also
the key pinned in `plugins.updater.pubkey`. Constraints:

- signing happens only in the protected GitHub workflow, over the canonical
  envelope bytes above;
- the app verifies with the compile-time pinned public key using prehashed
  Ed25519 only (`allow_legacy = false`);
- a database signature cannot be replayed as an installer signature because the
  signed bytes and domain prefix differ, and an installer cannot pass the strict
  database schema even if presented as one;
- blast radius: compromise of the shared release key affects both app updates
  and the database feed. Migrating to a dedicated key requires the owner to
  create `FIXER_DATABASE_SIGNING_KEY` / `_PASSWORD`, update the workflow to prefer
  them, and replace the pinned public key in `src-tauri/src/fixer/verify.rs`
  (plus `plugins.updater.pubkey` if the app key is rotated too). No key material
  is generated or committed by this repository.

## App update behavior

`fixer_database_status` reads no network. `fixer_database_check` and
`fixer_database_update` implement:

1. **Manifest check** — bounded fetch, detached signature verified over
   `ZZMM-FIXER-DB-MANIFEST-V1\n` + bytes, schema/pin/date/size/hash validated.
2. **Download** — bounded `database.json`, signature verified over
   `ZZMM-FIXER-DB-V1\n` + bytes, size and SHA-256 matched, then the full strict
   schema (unknown fields rejected, command/argument allowlists, counts, source
   pin, bounded strings).
3. **Monotonicity** — `databaseVersion` must be greater than the active version;
   the candidate's game version may not be older. Equal/older payloads are
   never installed.
4. **Staging** — write `fixer-db.json.new`, re-read it, validate the exact bytes.
5. **Backup + activation** — copy the active database to
   `fixer-db.backup.json`, then atomically rename the staged file over
   `fixer-db.json`, then load it through the same validator scan/apply use.
6. **Fallback** — any download, signature, schema, version, staging or rename
   failure records `lastError` and leaves the previous active database in place.
   If the active file is later corrupted, `Database::load_active` falls back to
   the compiled asset.

Automatic checks are throttled to one attempt every six hours and run only when
the `fixerAutoUpdate` setting is on (default on). An automatic check installs a
newer verified database. **Check now** bypasses the throttle and the switch.
**Update fixer database** always downloads on demand, even when automatic
updates are off. The page shows active version/provenance, latest published
version, last checked, last successful check, installed version and the last
error.

## Behavior the data cannot make ZZMM execute

The translation is complete for the data, but the Rust engine intentionally does
not implement every command upstream's Python can:

- `zzz_13_remap_texcoord`, `zzz_12_shrink_texcoord_color` and
  `update_buffer_blend_indices` rewrite `.buf` files. ZZMM detects and reports
  them as `requires the buffer pass`; the INI half is still fixed and the file is
  marked partly fixed. A half-applied buffer edit would corrupt geometry, so
  nothing is written for them.
- `transfer_indexed_sections` and `skip_unfixable_update` are reported as
  `not ported`. Upstream's `skip_unfixable_update` only warns (it writes
  nothing), so reporting it is safe; both remain visible in the scan result.
- `comment_sections`, `comment_commandlists`, `remove_section` and the capture
  commands are allowed by the schema but are not used by the current data.

No upstream operation is silently dropped: every emitted command is either
executed, classified as buffer-pass work, or listed in `unsupported` with a
reason.