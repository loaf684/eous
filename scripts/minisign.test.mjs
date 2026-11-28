/**
 * Checks for the release signature guard: neither `latest.json` nor a draft may
 * exist unless both bundle `.sig` files were made with the key ID that
 * `plugins.updater.pubkey` pins.
 *
 * No signing secret is needed: key IDs are public, and a minisign signature box
 * is only parsed here, never verified.
 *
 * Run with: node --test scripts
 */
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";

import { MinisignError, publicKeyId, signatureKeyId } from "./lib/minisign.mjs";

const root = resolve(fileURLToPath(new URL("..", import.meta.url)));
const manifestScript = join(root, "scripts", "make-updater-manifest.mjs");
const config = JSON.parse(
  readFileSync(join(root, "src-tauri", "tauri.conf.json"), "utf8"),
);
const pinnedKey = publicKeyId(config.plugins.updater.pubkey);

function armor(text) {
  return Buffer.from(text, "utf8").toString("base64");
}

/** A minisign signature box; only its key ID matters to the manifest script. */
function signatureBox(keyId, { version = config.version } = {}) {
  const body = Buffer.concat([Buffer.from("Ed", "latin1"), keyId, Buffer.alloc(64, 0x11)]);
  const globalSignature = Buffer.alloc(64, 0x22);
  return armor(
    [
      "untrusted comment: signature from minisign secret key",
      body.toString("base64"),
      `trusted comment: timestamp:1700000000\tfile:zzmm\tversion:${version}`,
      globalSignature.toString("base64"),
    ].join("\n"),
  );
}

function anotherKeyId() {
  const bytes = Buffer.from(pinnedKey.bytes);
  bytes[0] ^= 0xff;
  return bytes;
}

/** A bundle tree with one NSIS and one MSI artifact, as `tauri build` leaves it. */
function stageBundles(directory, { nsisSignature, msiSignature = signatureBox(pinnedKey.bytes) }) {
  const nsis = join(directory, "nsis", "ZZMM_1.0.5_x64-setup.exe");
  const msi = join(directory, "msi", "ZZMM_1.0.5_x64_en-US.msi");

  mkdirSync(join(directory, "nsis"), { recursive: true });
  mkdirSync(join(directory, "msi"), { recursive: true });
  writeFileSync(nsis, "installer");
  writeFileSync(`${nsis}.sig`, nsisSignature);
  writeFileSync(msi, "installer");
  writeFileSync(`${msi}.sig`, msiSignature);
}

/** Runs the generator, returning its exit status and captured stderr. */
function runGenerator(bundles, out) {
  try {
    return {
      status: 0,
      stdout: execFileSync(
        process.execPath,
        [manifestScript, "--bundle-dir", bundles, "--out", out],
        { encoding: "utf8" },
      ),
    };
  } catch (error) {
    return { status: error.status, stderr: String(error.stderr) };
  }
}

function withTempDirectory(run) {
  const directory = mkdtempSync(join(tmpdir(), "zzmm-manifest-"));
  try {
    return run(directory);
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
}

test("the pinned pubkey decodes to the ID repeated in its comment", () => {
  assert.equal(pinnedKey.hex, "10B56915FDCF001D");
});

test("a signature made with the pinned key reports that key ID", () => {
  const box = signatureBox(pinnedKey.bytes);

  assert.deepEqual(signatureKeyId(box).bytes, pinnedKey.bytes);
  assert.equal(signatureKeyId(box).hex, pinnedKey.hex);
});

test("a signature from another key reports a different key ID", () => {
  assert.notEqual(signatureKeyId(signatureBox(anotherKeyId())).hex, pinnedKey.hex);
});

test("empty, malformed, and truncated signatures throw", () => {
  assert.throws(() => signatureKeyId(""), MinisignError);
  assert.throws(() => signatureKeyId("  \n"), MinisignError);
  assert.throws(() => signatureKeyId("not!base64!"), MinisignError);
  // Text armor whose base64 word is not a 74-byte signature body.
  assert.throws(
    () =>
      signatureKeyId(
        armor(
          [
            "untrusted comment: signature from minisign secret key",
            Buffer.alloc(73, 1).toString("base64"),
            "trusted comment: timestamp:1700000000",
            Buffer.alloc(64, 2).toString("base64"),
          ].join("\n"),
        ),
      ),
    MinisignError,
  );
  // A box cut off after the signature body, with no trusted comment.
  assert.throws(
    () =>
      signatureKeyId(
        armor(
          [
            "untrusted comment: signature from minisign secret key",
            Buffer.alloc(74, 1).toString("base64"),
          ].join("\n"),
        ),
      ),
    MinisignError,
  );
});

test("matching signatures produce a manifest for every target", () => {
  withTempDirectory((directory) => {
    const bundles = join(directory, "bundle");
    const out = join(directory, "latest.json");
    stageBundles(bundles, { nsisSignature: signatureBox(pinnedKey.bytes) });

    const result = runGenerator(bundles, out);

    assert.equal(result.status, 0, result.stderr);
    const manifest = JSON.parse(readFileSync(out, "utf8"));
    assert.deepEqual(Object.keys(manifest.platforms).sort(), [
      "windows-x86_64",
      "windows-x86_64-msi",
      "windows-x86_64-nsis",
    ]);
    for (const entry of Object.values(manifest.platforms)) {
      assert.equal(entry.signature, signatureBox(pinnedKey.bytes));
      assert.match(entry.url, /^https:\/\/github\.com\/loaf684\/zzmm\/releases\/download\//);
    }
  });
});

test("an installer signed by another key fails before latest.json exists", () => {
  withTempDirectory((directory) => {
    const bundles = join(directory, "bundle");
    const out = join(directory, "latest.json");
    stageBundles(bundles, { nsisSignature: signatureBox(anotherKeyId()) });

    const result = runGenerator(bundles, out);

    assert.equal(result.status, 1);
    assert.match(result.stderr, /was made with key .* but plugins\.updater\.pubkey is 10B56915FDCF001D/);
    assert.equal(existsSync(out), false);
  });
});

test("an empty installer signature fails before latest.json exists", () => {
  withTempDirectory((directory) => {
    const bundles = join(directory, "bundle");
    const out = join(directory, "latest.json");
    stageBundles(bundles, { nsisSignature: "\n" });

    const result = runGenerator(bundles, out);

    assert.equal(result.status, 1);
    assert.match(result.stderr, /empty signature/);
    assert.equal(existsSync(out), false);
  });
});

test("an unparseable installer signature fails before latest.json exists", () => {
  withTempDirectory((directory) => {
    const bundles = join(directory, "bundle");
    const out = join(directory, "latest.json");
    stageBundles(bundles, { nsisSignature: "this is not a minisign signature" });

    const result = runGenerator(bundles, out);

    assert.equal(result.status, 1);
    assert.match(result.stderr, /unusable signature/);
    assert.equal(existsSync(out), false);
  });
});
