/**
 * Minisign key parsing shared by the release manifest generator and its tests.
 *
 * Both `plugins.updater.pubkey` and the `.sig` beside a signed bundle are
 * base64-armored minisign files, which is exactly what the updater plugin hands
 * to `minisign-verify` before it checks the Ed25519 signature:
 *
 *   public key: "untrusted comment: ...\n<base64 of 42 bytes>\n"
 *   signature:  "untrusted comment: ...\n<base64 of 74 bytes>\ntrusted comment: ...\n<base64 of 64 bytes>\n"
 *
 * Only the 8 key-ID bytes are read here, never the key or signature material:
 * whether a release is installable is decided by that ID alone, and computing it
 * needs no secret. Every parse failure throws, so a caller can fail closed.
 */

export class MinisignError extends Error {
  constructor(message) {
    super(message);
    this.name = "MinisignError";
  }
}

const BASE64 = /^[A-Za-z0-9+/]+={0,2}$/;
const KEY_ID_BYTES = 8;
const PUBLIC_KEY_BYTES = 42;
const SIGNATURE_BYTES = 74;
const GLOBAL_SIGNATURE_BYTES = 64;

/** base64 -> bytes, rejecting anything `Buffer.from` would silently repair. */
function decodeBase64(value, what) {
  const compact = String(value ?? "").replace(/\s+/g, "");
  if (!compact || !BASE64.test(compact) || compact.length % 4 !== 0) {
    throw new MinisignError(`${what} is not base64`);
  }

  const bytes = Buffer.from(compact, "base64");
  // Buffer.from drops characters outside the alphabet, so round-trip the result.
  if (bytes.toString("base64") !== compact) {
    throw new MinisignError(`${what} is not base64`);
  }
  return bytes;
}

/** Decode the outer base64 armor into the text it wraps. */
function unarmor(armored, what) {
  const bytes = decodeBase64(armored, what);
  try {
    return new TextDecoder("utf-8", { fatal: true }).decode(bytes);
  } catch {
    throw new MinisignError(`${what} does not decode to UTF-8`);
  }
}

/** Lines of an armored file, matching `minisign-verify`'s `str::lines()`. */
function armorLines(armored, what) {
  const lines = unarmor(armored, what).replace(/\r\n/g, "\n").split("\n");
  while (lines.length > 0 && lines[lines.length - 1] === "") {
    lines.pop();
  }
  return lines;
}

/** minisign prints the ID as its little-endian bytes reversed, in upper case. */
function displayKeyId(bytes) {
  return Buffer.from(bytes).reverse().toString("hex").toUpperCase();
}

function keyIdOf(blob) {
  const bytes = Buffer.from(blob.subarray(2, 2 + KEY_ID_BYTES));
  return { bytes, hex: displayKeyId(bytes) };
}

function assertEd25519(blob, what) {
  if (blob[0] !== 0x45 || (blob[1] !== 0x64 && blob[1] !== 0x44)) {
    throw new MinisignError(`${what} does not carry the Ed25519 minisign algorithm`);
  }
}

/**
 * Key ID of a base64-armored minisign public key file (or the base64 of one, as
 * in `plugins.updater.pubkey`). Throws when the armor, the comment ID, or the
 * key body is malformed.
 */
export function publicKeyId(armored) {
  const lines = armorLines(armored, "public key");
  if (lines.length < 2) {
    throw new MinisignError("public key has no base64 key line");
  }

  const [untrustedComment, keyLine] = lines;
  const blob = decodeBase64(keyLine, "public key");
  if (blob.length !== PUBLIC_KEY_BYTES) {
    throw new MinisignError(
      `public key is ${blob.length} bytes, expected ${PUBLIC_KEY_BYTES}`,
    );
  }
  assertEd25519(blob, "public key", "public key");

  const id = keyIdOf(blob);
  // minisign repeats the ID in the untrusted comment (`minisign public key: <ID>`).
  // A disagreement means the configured value is not the key file it claims to be.
  const commentId = untrustedComment.match(/\b[0-9A-Fa-f]{16}\b/);
  if (commentId && commentId[0].toUpperCase() !== id.hex) {
    throw new MinisignError(
      `public key comment says ${commentId[0].toUpperCase()} but the key body says ${id.hex}`,
    );
  }
  return id;
}

/**
 * Key ID of a base64-armored minisign signature box (or the base64 of one, as in
 * a bundle's `.sig`). Throws when the armor or the box layout is malformed.
 */
export function signatureKeyId(armored) {
  const lines = armorLines(armored, "signature");
  if (lines.length < 4) {
    throw new MinisignError("signature is not a complete minisign signature box");
  }
  if (!lines[2].startsWith("trusted comment: ")) {
    throw new MinisignError("signature is missing its trusted comment");
  }

  const blob = decodeBase64(lines[1], "signature");
  if (blob.length !== SIGNATURE_BYTES) {
    throw new MinisignError(
      `signature is ${blob.length} bytes, expected ${SIGNATURE_BYTES}`,
    );
  }
  assertEd25519(blob, "signature", "signature");

  const global = decodeBase64(lines[3], "signature");
  if (global.length !== GLOBAL_SIGNATURE_BYTES) {
    throw new MinisignError(
      `signature global signature is ${global.length} bytes, expected ${GLOBAL_SIGNATURE_BYTES}`,
    );
  }
  return keyIdOf(blob);
}
