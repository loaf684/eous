//! Minisign verification for the fixer-database feed.
//!
//! The release workflow signs a **domain-separated envelope**, not the bare
//! file: it prepends a fixed ASCII prefix before signing, and verification
//! prepends the same prefix. A database signature therefore cannot be replayed
//! as a Tauri installer signature (or vice versa), even though both use the
//! repository's release key.
//!
//! The trusted public key is compiled into the binary. Signature verification
//! cannot be disabled: a payload without a valid signature is never returned to
//! the caller, let alone activated.

use base64::Engine;
use minisign_verify::{PublicKey, Signature};

/// Base64-armored minisign public key, byte-for-byte the release key already
/// pinned in `plugins.updater.pubkey`. A unit test keeps the two in sync.
pub const PUBLIC_KEY_ARMOR: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDEwQjU2OTE1RkRDRjAwMUQKUldRZEFNLzlGV20xRUlVNk1IaytSbm8vRjVFUm5yTHVaTTQrOFVEVktMM3hSaVBpSEE2WFNZcG4K";

/// Prefix signed with `database.json`.
pub const DATABASE_PREFIX: &[u8] = b"Eous-FIXER-DB-V1\n";
/// Prefix signed with `fixer-db.json` (the small metadata manifest).
pub const MANIFEST_PREFIX: &[u8] = b"Eous-FIXER-DB-MANIFEST-V1\n";

/// Verify a detached signature over `prefix || payload`.
pub fn verify_payload(prefix: &[u8], payload: &[u8], signature: &str) -> Result<(), String> {
    let key = public_key()?;
    let signature = parse_signature(signature)?;
    let signed = signed_bytes(prefix, payload);
    key.verify(&signed, &signature, false)
        .map_err(|error| format!("the fixer-database signature did not verify: {error}"))
}

pub fn signed_bytes(prefix: &[u8], payload: &[u8]) -> Vec<u8> {
    let mut signed = Vec::with_capacity(prefix.len() + payload.len());
    signed.extend_from_slice(prefix);
    signed.extend_from_slice(payload);
    signed
}

pub fn public_key() -> Result<PublicKey, String> {
    let text = unarmor(PUBLIC_KEY_ARMOR, "public key")?;
    PublicKey::decode(&text).map_err(|error| format!("embedded public key is unusable: {error}"))
}

fn parse_signature(armored: &str) -> Result<Signature, String> {
    let text = unarmor(armored, "signature")?;
    Signature::decode(&text).map_err(|error| format!("signature is unusable: {error}"))
}

/// Tauri and minisign write signatures as base64 of the armored text; tests and
/// some tools hand over the armored text directly. Accept exactly those two
/// encodings, never a string that merely looks similar.
fn unarmor(input: &str, what: &str) -> Result<String, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(format!("the {what} is empty"));
    }
    let normalized = trimmed.replace("\r\n", "\n");
    if normalized.starts_with("untrusted comment:") {
        return Ok(normalized);
    }

    let compact: String = normalized.chars().filter(|ch| !ch.is_whitespace()).collect();
    if compact.is_empty() {
        return Err(format!("the {what} is empty"));
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&compact)
        .map_err(|_| format!("the {what} is not valid base64"))?;
    let text = String::from_utf8(bytes)
        .map_err(|_| format!("the {what} does not decode to UTF-8"))?;
    if !text.starts_with("untrusted comment:") {
        return Err(format!("the {what} is not an armored minisign file"));
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    // The well-known test vector shipped by the minisign-verify crate.
    const TEST_PUBLIC_KEY: &str =
        "RWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3";
    const TEST_SIGNATURE_LEGACY: &str = "untrusted comment: signature from minisign secret key
RWQf6LRCGA9i59SLOFxz6NxvASXDJeRtuZykwQepbDEGt87ig1BNpWaVWuNrm73YiIiJbq71Wi+dP9eKL8OC351vwIasSSbXxwA=
trusted comment: timestamp:1555779966\tfile:test
QtKMXWyYcwdpZAlPF7tE2ENJkRd1ujvKjlj1m9RtHTBnZPa5WKU5uWRs5GoP5M/VqE81QFuMKI5k/SfNQUaOAA==";
    const TEST_SIGNATURE_PREHASHED: &str = "untrusted comment: signature from minisign secret key
RUQf6LRCGA9i559r3g7V1qNyJDApGip8MfqcadIgT9CuhV3EMhHoN1mGTkUidF/z7SrlQgXdy8ofjb7bNJJylDOocrCo8KLzZwo=
trusted comment: timestamp:1556193335\tfile:test
y/rUw2y8/hOUYjZU71eHp/Wo1KZ40fGy2VJEDl34XMJM+TX48Ss/17u3IvIfbVR1FkZZSNCisQbuQY+bHwhEBg==";

    #[test]
    fn embedded_public_key_matches_the_release_configuration() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../../tauri.conf.json")).expect("config");
        assert_eq!(
            config["plugins"]["updater"]["pubkey"]
                .as_str()
                .expect("pubkey"),
            PUBLIC_KEY_ARMOR
        );

        let key = public_key().expect("embedded key parses");
        assert_eq!(
            key.untrusted_comment(),
            Some("untrusted comment: minisign public key: 10B56915FDCF001D")
        );
    }

    #[test]
    fn the_two_supported_armor_encodings_are_accepted() {
        let armored = unarmor(PUBLIC_KEY_ARMOR, "public key").expect("base64 armor");
        assert!(armored.starts_with("untrusted comment: minisign public key"));
        let direct = unarmor(&armored, "public key").expect("raw armor");
        assert_eq!(armored.trim(), direct.trim());

        assert!(unarmor("not base64!", "public key").is_err());
        assert!(unarmor("", "public key").is_err());
    }

    #[test]
    fn a_valid_signature_verifies_and_tampering_is_rejected() {
        let key = PublicKey::from_base64(TEST_PUBLIC_KEY).expect("key");
        let legacy = Signature::decode(TEST_SIGNATURE_LEGACY).expect("signature");
        key.verify(b"test", &legacy, true).expect("legacy signature");

        let prehashed = Signature::decode(TEST_SIGNATURE_PREHASHED).expect("signature");
        key.verify(b"test", &prehashed, false).expect("prehashed signature");
        assert!(key.verify(b"Test", &prehashed, false).is_err());
        assert!(key.verify(b"tampered", &prehashed, false).is_err());
    }

    #[test]
    fn a_signature_from_another_key_is_rejected() {
        let key = public_key().expect("embedded key");
        let signature = Signature::decode(TEST_SIGNATURE_PREHASHED).expect("signature");
        // The test vector was made with a different key ID, so this fails before
        // any cryptography is attempted.
        assert!(key.verify(b"test", &signature, false).is_err());
    }

    #[test]
    fn malformed_and_tampered_signatures_are_rejected() {
        assert!(verify_payload(DATABASE_PREFIX, b"{}", "AAAA").is_err());
        assert!(verify_payload(DATABASE_PREFIX, b"{}", "").is_err());

        let key = PublicKey::from_base64(TEST_PUBLIC_KEY).expect("key");
        let signature = Signature::decode(TEST_SIGNATURE_PREHASHED).expect("signature");
        let signed = signed_bytes(DATABASE_PREFIX, b"test");
        assert!(key.verify(&signed, &signature, false).is_err());
    }

    #[test]
    fn the_database_and_manifest_domains_are_distinct() {
        assert_ne!(
            signed_bytes(DATABASE_PREFIX, b"{}"),
            signed_bytes(MANIFEST_PREFIX, b"{}")
        );
        assert!(DATABASE_PREFIX.ends_with(b"\n"));
        assert!(MANIFEST_PREFIX.ends_with(b"\n"));
    }

    /// The feed is signed in CI and verified here, in two languages that cannot
    /// share a constant: the workflow builds the envelope bytes with the prefix
    /// it hard-codes, and this module checks them against the one it hard-codes.
    /// The two drifted once (the pre-rebrand `ZZMM-` prefix stayed in the
    /// workflow), which made every published database unverifiable: the app
    /// reported "Check failed" while the feed's `.sig` was perfectly valid.
    #[test]
    fn the_publishing_workflow_signs_the_envelopes_this_module_verifies() {
        let workflow = include_str!("../../../.github/workflows/fixer-database.yml");
        for prefix in [DATABASE_PREFIX, MANIFEST_PREFIX] {
            let literal = format!("b{:?}", String::from_utf8_lossy(prefix));
            assert!(
                workflow.contains(&literal),
                "the fixer database workflow does not sign {literal}; published databases would be rejected"
            );
        }
        assert!(
            !workflow.contains("ZZMM-FIXER-DB"),
            "the workflow signs a pre-rebrand prefix this module rejects"
        );
    }
}