//! Strict schema and validation for `database.json`.
//!
//! One parser serves the compiled fallback asset, a downloaded update and the
//! tests. It is deliberately strict:
//!
//! - every struct denies unknown fields, so a payload cannot smuggle `script`,
//!   `exec` or any other code-like key past validation;
//! - every command name and every argument key is allowlisted, with its value
//!   shape and size checked;
//! - counts, the source pin and the command manifest must agree with the data.
//!
//! The schema is versioned. A payload with a different `schemaVersion` is
//! rejected rather than guessed at.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::Deserialize;
use serde_json::{Map, Value};

/// The only database schema this build understands.
pub const SCHEMA_VERSION: u32 = 2;

/// Hard ceiling for a downloaded database. The current asset is ~3.5 MiB; a
/// signed payload that is larger than this is refused before parsing.
pub const MAX_DATABASE_BYTES: usize = 8 * 1024 * 1024;

pub const UPSTREAM_REPO_URL: &str = "https://github.com/Vonksdesu/ZZZ-Mod-Fixer";
pub const DATA_DIR: &str = "Source Codes/Assets/PlayerCharacterPYData";

const MAX_CHARACTERS: u32 = 4096;
const MAX_HASHES: usize = 500_000;
const MAX_COMMANDS_PER_HASH: usize = 64;

/// Every command name upstream data may contain. The engine implements some and
/// reports the rest; the point of this list is that a payload cannot introduce a
/// new name.
pub const KNOWN_COMMANDS: [&str; 16] = [
    "log",
    "update_hash",
    "comment_sections",
    "comment_commandlists",
    "remove_section",
    "remove_indexed_sections",
    "capture_section",
    "create_new_section",
    "transfer_indexed_sections",
    "multiply_section_if_missing",
    "add_ib_check_if_missing",
    "add_section_if_missing",
    "skip_unfixable_update",
    "zzz_13_remap_texcoord",
    "zzz_12_shrink_texcoord_color",
    "update_buffer_blend_indices",
];

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DatabaseFile {
    pub schema_version: u32,
    pub database_version: u64,
    pub source: SourceInfo,
    pub characters: u32,
    pub hash_count: u32,
    pub commands: CommandManifests,
    pub hash_commands: HashMap<String, Entry>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SourceInfo {
    pub repo: String,
    #[serde(rename = "ref")]
    pub git_ref: String,
    pub ref_date: String,
    pub game_version: String,
    pub data_dir: String,
    pub license: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CommandManifests {
    pub used: Vec<String>,
    pub buffer_pass: Vec<String>,
}

/// One hash's fix, as written upstream.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub character: String,
    pub label: String,
    pub commands: Vec<RawCommand>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawCommand {
    pub cmd: String,
    #[serde(default)]
    pub args: Value,
}

impl RawCommand {
    pub fn str_arg(&self, name: &str) -> Option<&str> {
        self.args.get(name).and_then(|value| value.as_str())
    }

    /// `equiv_hashes` is a single hash or a list of them upstream.
    pub fn hashes_arg(&self, name: &str) -> Vec<String> {
        match self.args.get(name) {
            Some(Value::String(single)) => vec![single.clone()],
            Some(Value::Array(items)) => items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect(),
            _ => Vec::new(),
        }
    }
}

/// Parse and fully validate a database document.
pub fn validate_document(bytes: &[u8]) -> Result<DatabaseFile, String> {
    if bytes.is_empty() {
        return Err("the database payload is empty".to_string());
    }
    if bytes.len() > MAX_DATABASE_BYTES {
        return Err(format!(
            "the database payload is {} bytes; the limit is {MAX_DATABASE_BYTES}",
            bytes.len()
        ));
    }
    if bytes.contains(&0) {
        return Err("the database payload contains a NUL byte".to_string());
    }

    let file: DatabaseFile = serde_json::from_slice(bytes)
        .map_err(|error| format!("the database payload does not match the schema: {error}"))?;

    validate_file(&file)?;
    Ok(file)
}

fn validate_file(file: &DatabaseFile) -> Result<(), String> {
    if file.schema_version != SCHEMA_VERSION {
        return Err(format!(
            "unsupported database schema {} (this build needs {SCHEMA_VERSION})",
            file.schema_version
        ));
    }
    if file.database_version == 0 {
        return Err("databaseVersion must be a positive integer".to_string());
    }
    if file.source.repo != UPSTREAM_REPO_URL {
        return Err(format!(
            "unexpected source repository {:?}",
            file.source.repo
        ));
    }
    if !is_exact_hash(&file.source.git_ref, 40) {
        return Err("source.ref is not a 40-hex commit".to_string());
    }
    if !is_date(&file.source.ref_date) {
        return Err("source.refDate is not YYYY-MM-DD".to_string());
    }
    if !is_game_version(&file.source.game_version) {
        return Err("source.gameVersion is not major.minor".to_string());
    }
    if file.source.data_dir != DATA_DIR {
        return Err("source.dataDir is not the reviewed upstream path".to_string());
    }
    if file.source.license.is_empty()
        || file.source.license.len() > 512
        || !file.source.license.contains("MIT")
    {
        return Err("source.license is missing or not MIT".to_string());
    }
    if file.characters == 0 || file.characters > MAX_CHARACTERS {
        return Err("characters is outside the accepted range".to_string());
    }
    if file.hash_commands.is_empty() || file.hash_commands.len() > MAX_HASHES {
        return Err("hashCommands is empty or too large".to_string());
    }
    if file.hash_count as usize != file.hash_commands.len() {
        return Err(format!(
            "hashCount {} does not match {} entries",
            file.hash_count,
            file.hash_commands.len()
        ));
    }

    let declared_buffer: BTreeSet<&str> =
        file.commands.buffer_pass.iter().map(String::as_str).collect();
    for command in &file.commands.buffer_pass {
        if !is_buffer_command(command) {
            return Err(format!(
                "commands.bufferPass names a non-buffer command {command:?}"
            ));
        }
    }
    if declared_buffer.len() != file.commands.buffer_pass.len() {
        return Err("commands.bufferPass has duplicates".to_string());
    }

    let declared_used: BTreeSet<&str> =
        file.commands.used.iter().map(String::as_str).collect();
    if declared_used.len() != file.commands.used.len() {
        return Err("commands.used has duplicates".to_string());
    }

    let mut histogram: BTreeMap<&str, u64> = BTreeMap::new();
    for (hash, entry) in &file.hash_commands {
        if !is_exact_hash(hash, 8) {
            return Err(format!("{hash:?} is not a lowercase 8-hex hash"));
        }
        validate_plain(&entry.character, "character", 128)?;
        validate_plain(&entry.label, "label", 1024)?;
        if entry.commands.is_empty() || entry.commands.len() > MAX_COMMANDS_PER_HASH {
            return Err(format!("{hash}: invalid command count"));
        }
        for command in &entry.commands {
            if !KNOWN_COMMANDS.contains(&command.cmd.as_str()) {
                return Err(format!("{hash}: unknown command {:?}", command.cmd));
            }
            validate_args(&command.cmd, &command.args, hash)?;
            *histogram.entry(command.cmd.as_str()).or_default() += 1;
        }
    }

    let observed: BTreeSet<&str> = histogram.keys().copied().collect();
    if !observed.is_subset(&declared_used) {
        return Err(format!(
            "commands.used omits commands present in the payload (declared {declared_used:?}, observed {observed:?})"
        ));
    }

    Ok(())
}

pub fn is_buffer_command(command: &str) -> bool {
    matches!(
        command,
        "zzz_13_remap_texcoord"
            | "zzz_12_shrink_texcoord_color"
            | "update_buffer_blend_indices"
    )
}

fn validate_args(command: &str, args: &Value, hash: &str) -> Result<(), String> {
    let args = args
        .as_object()
        .ok_or_else(|| format!("{hash}: {command} args must be an object"))?;
    let where_ = format!("{hash}: {command}");

    match command {
        "log" => {
            exact_keys(args, &["text"], &where_)?;
            let text = args
                .get("text")
                .and_then(Value::as_array)
                .ok_or_else(|| format!("{where_}.text must be a list"))?;
            if !(1..=16).contains(&text.len()) {
                return Err(format!("{where_}.text has an invalid length"));
            }
            for item in text {
                let item = item
                    .as_str()
                    .ok_or_else(|| format!("{where_}.text holds a non-string"))?;
                validate_plain(item, &where_, 1024)?;
            }
        }
        "update_hash" => {
            exact_keys(args, &["new_hash"], &where_)?;
            require_hash(args, "new_hash", &where_, 32)?;
        }
        "add_ib_check_if_missing" => exact_keys(args, &[], &where_)?,
        "add_section_if_missing" => {
            exact_keys(
                args,
                &["equiv_hashes", "section_title", "section_content"],
                &where_,
            )?;
            require_hashes(args, "equiv_hashes", &where_)?;
            require_plain(args, "section_title", &where_, 256)?;
            require_text(args, "section_content", &where_, 8192)?;
        }
        "multiply_section_if_missing" => {
            exact_keys(args, &["equiv_hashes", "extra_title"], &where_)?;
            require_hashes(args, "equiv_hashes", &where_)?;
            require_plain(args, "extra_title", &where_, 256)?;
        }
        "skip_unfixable_update" => {
            exact_keys(args, &["component", "era"], &where_)?;
            require_plain(args, "component", &where_, 256)?;
            require_plain(args, "era", &where_, 256)?;
        }
        "transfer_indexed_sections" => {
            allowed_keys(
                args,
                &["src_indices", "trg_indices", "trg_counts", "fix"],
                &where_,
            )?;
            require_index_list(args, "src_indices", &where_)?;
            require_index_list(args, "trg_indices", &where_)?;
            if let Some(value) = args.get("trg_counts") {
                if !value.is_null() {
                    require_index_list(args, "trg_counts", &where_)?;
                }
            }
            if let Some(value) = args.get("fix") {
                if !value.is_null() && !value.is_boolean() {
                    return Err(format!("{where_}.fix must be a boolean"));
                }
            }
        }
        "comment_sections" => exact_keys(args, &[], &where_)?,
        "comment_commandlists" => {
            exact_keys(args, &["commandlist_title"], &where_)?;
            optional_plain(args, "commandlist_title", &where_, 256)?;
        }
        "remove_section" | "capture_section" => {
            exact_keys(args, &["capture_content", "capture_position"], &where_)?;
            optional_plain(args, "capture_content", &where_, 8192)?;
            optional_plain(args, "capture_position", &where_, 256)?;
        }
        "remove_indexed_sections" => {
            exact_keys(
                args,
                &["capture_content", "capture_indexed_content", "capture_position"],
                &where_,
            )?;
            optional_plain(args, "capture_content", &where_, 8192)?;
            optional_plain(args, "capture_indexed_content", &where_, 8192)?;
            optional_plain(args, "capture_position", &where_, 256)?;
        }
        "create_new_section" => {
            exact_keys(
                args,
                &["section_content", "saved_position", "capture_position"],
                &where_,
            )?;
            require_text(args, "section_content", &where_, 8192)?;
            optional_plain(args, "saved_position", &where_, 256)?;
            optional_plain(args, "capture_position", &where_, 256)?;
        }
        "zzz_13_remap_texcoord" => {
            exact_keys(
                args,
                &["id", "old_format", "new_format", "blend_hash"],
                &where_,
            )?;
            require_plain(args, "id", &where_, 64)?;
            require_string_list(args, "old_format", &where_, 32, 8)?;
            require_string_list(args, "new_format", &where_, 32, 8)?;
            if let Some(value) = args.get("blend_hash") {
                if !value.is_null() {
                    require_hash(args, "blend_hash", &where_, 32)?;
                }
            }
        }
        "zzz_12_shrink_texcoord_color" => {
            exact_keys(args, &["id"], &where_)?;
            require_plain(args, "id", &where_, 64)?;
        }
        "update_buffer_blend_indices" => {
            exact_keys(args, &["hash", "old_indices", "new_indices"], &where_)?;
            require_hash(args, "hash", &where_, 32)?;
            require_int_list(args, "old_indices", &where_)?;
            require_int_list(args, "new_indices", &where_)?;
        }
        other => return Err(format!("{where_}: unclassified command {other:?}")),
    }

    Ok(())
}

fn exact_keys(args: &Map<String, Value>, expected: &[&str], where_: &str) -> Result<(), String> {
    allowed_keys(args, expected, where_)?;
    for key in expected {
        if !args.contains_key(*key) {
            return Err(format!("{where_}: missing argument {key:?}"));
        }
    }
    Ok(())
}

fn allowed_keys(args: &Map<String, Value>, allowed: &[&str], where_: &str) -> Result<(), String> {
    for key in args.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(format!("{where_}: unexpected argument {key:?}"));
        }
    }
    Ok(())
}

fn require_hash(args: &Map<String, Value>, key: &str, where_: &str, max: usize) -> Result<(), String> {
    let value = args
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{where_}.{key} must be a string"))?;
    if !is_hash(value, max) {
        return Err(format!("{where_}.{key} is not lowercase hex"));
    }
    Ok(())
}

fn require_hashes(args: &Map<String, Value>, key: &str, where_: &str) -> Result<(), String> {
    match args.get(key) {
        Some(Value::String(value)) => {
            if !is_hash(value, 8) {
                return Err(format!("{where_}.{key} is not a lowercase 8-hex hash"));
            }
        }
        Some(Value::Array(values)) if !values.is_empty() && values.len() <= 64 => {
            for value in values {
                let value = value
                    .as_str()
                    .ok_or_else(|| format!("{where_}.{key} holds a non-string"))?;
                if !is_hash(value, 8) {
                    return Err(format!("{where_}.{key} holds a bad hash"));
                }
            }
        }
        _ => return Err(format!("{where_}.{key} must be a hash or a list of hashes")),
    }
    Ok(())
}

fn require_plain(
    args: &Map<String, Value>,
    key: &str,
    where_: &str,
    max: usize,
) -> Result<(), String> {
    let value = args
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{where_}.{key} must be a string"))?;
    validate_plain(value, &format!("{where_}.{key}"), max)
}

fn optional_plain(
    args: &Map<String, Value>,
    key: &str,
    where_: &str,
    max: usize,
) -> Result<(), String> {
    match args.get(key) {
        Some(Value::Null) | None => Ok(()),
        Some(Value::String(value)) => validate_plain(value, &format!("{where_}.{key}"), max),
        Some(_) => Err(format!("{where_}.{key} must be a string or null")),
    }
}

fn require_text(
    args: &Map<String, Value>,
    key: &str,
    where_: &str,
    max: usize,
) -> Result<(), String> {
    let value = args
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{where_}.{key} must be a string"))?;
    if value.len() > max || value.contains('\0') {
        return Err(format!("{where_}.{key} is too long or contains NUL"));
    }
    if value
        .chars()
        .any(|character| character.is_control() && !matches!(character, '\n' | '\r' | '\t'))
    {
        return Err(format!("{where_}.{key} contains a control character"));
    }
    Ok(())
}

fn require_string_list(
    args: &Map<String, Value>,
    key: &str,
    where_: &str,
    max_items: usize,
    max_len: usize,
) -> Result<(), String> {
    let values = args
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("{where_}.{key} must be a list"))?;
    if values.is_empty() || values.len() > max_items {
        return Err(format!("{where_}.{key} has an invalid length"));
    }
    for value in values {
        let value = value
            .as_str()
            .ok_or_else(|| format!("{where_}.{key} holds a non-string"))?;
        validate_plain(value, &format!("{where_}.{key}"), max_len)?;
    }
    Ok(())
}

fn require_index_list(
    args: &Map<String, Value>,
    key: &str,
    where_: &str,
) -> Result<(), String> {
    let values = args
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("{where_}.{key} must be a list"))?;
    if values.is_empty() || values.len() > 256 {
        return Err(format!("{where_}.{key} has an invalid length"));
    }
    for value in values {
        match value {
            Value::String(text) if is_index_text(text) => {}
            Value::Number(number) if number.as_u64().is_some_and(|value| value <= 65535) => {}
            _ => return Err(format!("{where_}.{key} holds a bad index")),
        }
    }
    Ok(())
}

fn require_int_list<'a>(
    args: &'a Map<String, Value>,
    key: &str,
    where_: &str,
) -> Result<Vec<u64>, String> {
    let values = args
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("{where_}.{key} must be a list"))?;
    if values.is_empty() || values.len() > 256 {
        return Err(format!("{where_}.{key} has an invalid length"));
    }
    let mut out = Vec::with_capacity(values.len());
    for value in values {
        let number = value
            .as_u64()
            .filter(|value| *value <= 65535)
            .ok_or_else(|| format!("{where_}.{key} holds a bad index"))?;
        out.push(number);
    }
    Ok(out)
}

fn is_index_text(value: &str) -> bool {
    if value.is_empty() || value.len() > 8 {
        return false;
    }
    let digits = value.strip_prefix('-').unwrap_or(value);
    !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
}

fn validate_plain(value: &str, what: &str, max: usize) -> Result<(), String> {
    if value.is_empty() {
        return Err(format!("{what} is empty"));
    }
    if value.len() > max {
        return Err(format!("{what} is longer than {max} bytes"));
    }
    if value.chars().any(char::is_control) {
        return Err(format!("{what} contains a control character"));
    }
    Ok(())
}

pub fn is_hash(value: &str, max: usize) -> bool {
    let len = value.len();
    len >= 8 && len <= max && value.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn is_exact_hash(value: &str, len: usize) -> bool {
    value.len() == len && value.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn is_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    if value.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return false;
    }
    let digits = |range: std::ops::Range<usize>| {
        bytes[range]
            .iter()
            .all(|byte| byte.is_ascii_digit())
    };
    if !digits(0..4) || !digits(5..7) || !digits(8..10) {
        return false;
    }
    let month: u32 = value[5..7].parse().unwrap_or(0);
    let day: u32 = value[8..10].parse().unwrap_or(0);
    (1..=12).contains(&month) && (1..=31).contains(&day)
}

pub fn is_game_version(value: &str) -> bool {
    let Some((major, minor)) = value.split_once('.') else {
        return false;
    };
    let numeric = |part: &str| {
        !part.is_empty()
            && part.len() <= 2
            && (part == "0" || !part.starts_with('0'))
            && part.bytes().all(|byte| byte.is_ascii_digit())
            && part.parse::<u32>().is_ok()
    };
    numeric(major) && numeric(minor)
}

/// Numeric `(major, minor)` for ordering; `None` for a malformed version.
pub fn game_version_tuple(value: &str) -> Option<(u32, u32)> {
    if !is_game_version(value) {
        return None;
    }
    let (major, minor) = value.split_once('.')?;
    Some((major.parse().ok()?, minor.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn good() -> Value {
        serde_json::json!({
            "schemaVersion": SCHEMA_VERSION,
            "databaseVersion": 4,
            "source": {
                "repo": UPSTREAM_REPO_URL,
                "ref": "a".repeat(40),
                "refDate": "2026-11-21",
                "gameVersion": "3.3",
                "dataDir": DATA_DIR,
                "license": "MIT (test)"
            },
            "characters": 1,
            "hashCount": 1,
            "commands": { "used": ["update_hash"], "bufferPass": [] },
            "hashCommands": {
                "0123abcd": {
                    "character": "Alice",
                    "label": "Alice test",
                    "commands": [
                        { "cmd": "update_hash", "args": { "new_hash": "deadbeef" } }
                    ]
                }
            }
        })
    }

    #[test]
    fn a_valid_document_passes() {
        let text = serde_json::to_vec(&good()).expect("json");
        assert!(validate_document(&text).is_ok());
    }

    #[test]
    fn schema_and_source_pins_are_enforced() {
        for (pointer, value) in [
            ("/schemaVersion", serde_json::json!(1)),
            ("/databaseVersion", serde_json::json!(0)),
            ("/source/ref", serde_json::json!("abc")),
            ("/source/gameVersion", serde_json::json!("three")),
            ("/source/dataDir", serde_json::json!("elsewhere")),
            ("/source/license", serde_json::json!("proprietary")),
            ("/hashCount", serde_json::json!(2)),
        ] {
            let mut document = good();
            *document.pointer_mut(pointer).expect("pointer") = value;
            let text = serde_json::to_vec(&document).expect("json");
            assert!(validate_document(&text).is_err(), "{pointer} was accepted");
        }
    }

    #[test]
    fn code_like_fields_are_rejected_at_every_level() {
        let mut document = good();
        document["script"] = serde_json::json!("print('hi')");
        assert!(validate_document(&serde_json::to_vec(&document).expect("json")).is_err());

        let mut document = good();
        document["hashCommands"]["0123abcd"]["python"] = serde_json::json!("import os");
        assert!(validate_document(&serde_json::to_vec(&document).expect("json")).is_err());

        let mut document = good();
        document["hashCommands"]["0123abcd"]["commands"][0]["args"]["exec"] =
            serde_json::json!("rm -rf");
        assert!(validate_document(&serde_json::to_vec(&document).expect("json")).is_err());
    }

    #[test]
    fn unknown_commands_and_bad_arguments_are_rejected() {
        for args in [
            serde_json::json!({ "cmd": "run_script", "args": {} }),
            serde_json::json!({ "cmd": "update_hash", "args": { "new_hash": "../../x" } }),
            serde_json::json!({ "cmd": "log", "args": { "text": ["ok", 7] } }),
            serde_json::json!({ "cmd": "log", "args": { "text": ["ok\nrm"] } }),
            serde_json::json!({ "cmd": "add_section_if_missing", "args": {
                "equiv_hashes": "0123abcd", "section_title": "x", "section_content": "y",
                "script": "x"
            }}),
        ] {
            let mut document = good();
            document["hashCommands"]["0123abcd"]["commands"] = serde_json::json!([args]);
            document["commands"]["used"] = serde_json::json!([
                document["hashCommands"]["0123abcd"]["commands"][0]["cmd"]
            ]);
            let text = serde_json::to_vec(&document).expect("json");
            assert!(validate_document(&text).is_err(), "{}", String::from_utf8_lossy(&text));
        }
    }

    #[test]
    fn a_tampered_command_manifest_is_rejected() {
        let mut document = good();
        document["commands"]["used"] = serde_json::json!(["log"]);
        assert!(validate_document(&serde_json::to_vec(&document).expect("json")).is_err());
    }

    #[test]
    fn oversized_and_nul_payloads_are_rejected_before_parsing() {
        let too_big = vec![b' '; MAX_DATABASE_BYTES + 1];
        assert!(validate_document(&too_big).is_err());
        assert!(validate_document(b"{\"a\":\0}").is_err());
    }

    #[test]
    fn game_versions_order_numerically() {
        assert_eq!(game_version_tuple("3.10"), Some((3, 10)));
        assert!(game_version_tuple("3.9") < game_version_tuple("3.10"));
        assert!(game_version_tuple("3").is_none());
        assert!(game_version_tuple("3.3.1").is_none());
        assert!(game_version_tuple("03.3").is_none());
    }
}