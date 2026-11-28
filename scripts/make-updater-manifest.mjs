#!/usr/bin/env node
/**
 * Build the Tauri updater static manifest (`latest.json`) from the signed
 * bundles produced by `pnpm tauri build`.
 *
 * The manifest names one entry per updater target:
 *   windows-x86_64       portable exe (no bundle type) -> NSIS installer
 *   windows-x86_64-nsis  NSIS install                   -> NSIS installer
 *   windows-x86_64-msi   MSI install                    -> MSI installer
 *
 * It refuses to run without `plugins.updater.pubkey`, without a non-empty `.sig`
 * beside every bundle, or when a `.sig` was made with a different minisign key
 * ID than that public key names, so a release can never advertise a package no
 * client can verify. Nothing is written before both signatures are checked.
 *
 * Usage:
 *   node scripts/make-updater-manifest.mjs
 *   node scripts/make-updater-manifest.mjs --tag v1.0.5 --repo loaf684/zzmm
 */

import { existsSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { basename, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { publicKeyId, signatureKeyId } from "./lib/minisign.mjs";

const root = resolve(fileURLToPath(new URL("..", import.meta.url)));
const args = process.argv.slice(2);

function option(name, fallback) {
  const index = args.indexOf(`--${name}`);
  return index >= 0 && args[index + 1] !== undefined ? args[index + 1] : fallback;
}

function fail(message) {
  console.error(`make-updater-manifest: ${message}`);
  process.exit(1);
}

const configPath = resolve(
  option("config", join(root, "src-tauri", "tauri.conf.json")),
);
const config = JSON.parse(readFileSync(configPath, "utf8"));
const version = option("version", config.version);
const tag = option("tag", `v${version}`);
const repo = option("repo", "loaf684/zzmm");
const bundleDir = resolve(
  option("bundle-dir", join(root, "src-tauri", "target", "release", "bundle")),
);
const out = resolve(option("out", join(root, "latest.json")));
const notes = option("notes", "");

const pubkey = (config.plugins?.updater?.pubkey ?? "").trim();
if (!pubkey) {
  fail(
    "plugins.updater.pubkey is empty; refusing to write a manifest no client can verify",
  );
}
if (!/^[^/\s]+\/[^/\s]+$/.test(repo)) {
  fail("--repo must be owner/name");
}

// `fail` exits, so this is either a usable key ID or no process left to use it.
let pinnedKey;
try {
  pinnedKey = publicKeyId(pubkey);
} catch (error) {
  fail(`plugins.updater.pubkey is not a usable minisign public key: ${error.message}`);
}

function bundleFile(directory, matches) {
  if (!existsSync(directory)) {
    fail(`missing bundle directory: ${directory}`);
  }

  const files = readdirSync(directory).filter(matches);
  if (files.length !== 1) {
    fail(
      `expected exactly one matching file in ${directory}, found ${files.length}: ${files.join(", ")}`,
    );
  }

  return join(directory, files[0]);
}

function platform(artifact) {
  const signaturePath = `${artifact}.sig`;
  if (!existsSync(signaturePath)) {
    fail(`missing signature: ${signaturePath}`);
  }

  const signature = readFileSync(signaturePath, "utf8").trim();
  if (!signature) {
    fail(`empty signature: ${signaturePath}`);
  }

  // Every client pins `plugins.updater.pubkey`, so a bundle signed by another
  // key is refused at install time. Stop the release here instead of publishing
  // a draft whose installer can never be used.
  let signedKey;
  try {
    signedKey = signatureKeyId(signature);
  } catch (error) {
    fail(`unusable signature ${signaturePath}: ${error.message}`);
  }
  if (!signedKey.bytes.equals(pinnedKey.bytes)) {
    fail(
      `signature ${signaturePath} was made with key ${signedKey.hex}, but plugins.updater.pubkey is ${pinnedKey.hex}`,
    );
  }

  return {
    signature,
    url: `https://github.com/${repo}/releases/download/${encodeURIComponent(tag)}/${encodeURIComponent(basename(artifact))}`,
  };
}

const nsis = bundleFile(join(bundleDir, "nsis"), (name) =>
  name.endsWith("-setup.exe"),
);
const msi = bundleFile(join(bundleDir, "msi"), (name) => name.endsWith(".msi"));

// Both signatures are validated first (a bad one exits the process), so
// `latest.json` only ever exists for a release whose packages verify.
const platforms = {
  "windows-x86_64": platform(nsis),
  "windows-x86_64-nsis": platform(nsis),
  "windows-x86_64-msi": platform(msi),
};

const manifest = {
  version,
  notes,
  pub_date: option("pub-date", new Date().toISOString()),
  platforms,
};

writeFileSync(out, `${JSON.stringify(manifest, null, 2)}\n`);
console.log(
  `Wrote ${out} for ${repo}@${tag}: ${Object.keys(manifest.platforms).join(", ")}`,
);