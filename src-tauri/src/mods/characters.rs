use std::collections::HashSet;
use std::sync::{LazyLock, RwLock};

use crate::mods::metadata::ModMetadata;

/// The authoritative ZZZ roster: the exact display name the app shows, followed
/// by every spelling that turns up in mod folders, INI file names, sidecar
/// metadata and GameBanana categories. Matching is case-insensitive and the
/// longest alias wins, so a full name always beats a shorter prefix
/// (`Starlight Billy` over `Billy Kid`, `Soldier 0 Anby` over `Anby Demara`).
/// Nothing outside this list becomes a character; an unrecognised mod stays
/// `Uncategorized`, so a free-text folder tag can never invent a category.
const ROSTER: &[(&str, &[&str])] = &[
    (
        "Alexandrina Sebastiane",
        &["alexandrina sebastiane", "alexandrina", "rina"],
    ),
    ("Alice Thymefield", &["alice thymefield", "alice"]),
    ("Anby Demara", &["anby demara", "anby"]),
    ("Anton Ivanov", &["anton ivanov", "anton"]),
    ("Aria", &["aria"]),
    ("Asaba Harumasa", &["asaba harumasa", "harumasa"]),
    ("Astra Yao", &["astra yao", "astra"]),
    ("Banyue", &["banyue"]),
    ("Belle", &["belle"]),
    ("Ben Bigger", &["ben bigger", "ben"]),
    ("Billy Kid", &["billy kid", "billy"]),
    ("Burnice White", &["burnice white", "burnice"]),
    ("Caesar King", &["caesar king", "caesar"]),
    ("Cissia", &["cissia"]),
    ("Claret Flint", &["claret flint", "claret"]),
    ("Corin Wickes", &["corin wickes", "corin"]),
    ("Dialyn", &["dialyn"]),
    ("Ellen Joe", &["ellen joe", "ellen"]),
    ("Evelyn Chevalier", &["evelyn chevalier", "evelyn"]),
    ("Grace Howard", &["grace howard", "grace"]),
    ("Hoshimi Miyabi", &["hoshimi miyabi", "miyabi"]),
    ("Hugo Vlad", &["hugo vlad", "hugo"]),
    ("Jane Doe", &["jane doe", "jane"]),
    ("Ju Fufu", &["ju fufu", "jufufu"]),
    ("Koleda Belobog", &["koleda belobog", "koleda"]),
    ("Komano Manato", &["komano manato", "komano", "manato"]),
    ("Lighter", &["lighter"]),
    ("Lucia Elowen", &["lucia elowen", "lucia"]),
    (
        "Luciana de Montefio",
        &["luciana de montefio", "luciana", "lucy"],
    ),
    ("Nangong Yu", &["nangong yu", "nangong"]),
    ("Nekomiya Mana", &["nekomiya mana", "nekomiya", "nekomata"]),
    ("Nicole Demara", &["nicole demara", "nicole"]),
    ("Norma Hollowell", &["norma hollowell", "norma"]),
    (
        "Orphie Magnusson",
        &["orphie magnusson", "orphie magus", "orphie"],
    ),
    ("Pan Yinhu", &["pan yinhu", "panyinhu"]),
    ("Phoenix Reffaella", &["phoenix reffaella", "phoenix"]),
    ("Piper Wheel", &["piper wheel", "piper"]),
    ("Promeia", &["promeia"]),
    ("Pulchra Fellini", &["pulchra fellini", "pulchra"]),
    ("Pyrois", &["pyrois"]),
    ("Qingyi", &["qingyi", "qing yi"]),
    ("Remielle Dan", &["remielle dan", "remielle"]),
    ("Roxy Ifrita Pryce", &["roxy ifrita pryce", "roxy", "roxi"]),
    ("Seed", &["seed"]),
    ("Seth Lowell", &["seth lowell", "seth"]),
    ("Severian Lowell", &["severian lowell", "severian"]),
    ("Sigrid de L'Azur", &["sigrid de l'azur", "sigrid"]),
    (
        "Soldier 0 Anby",
        &[
            "soldier 0 anby",
            "soldier 0",
            "s0 anby",
            "anby s0",
            "anbys0",
            "soldier0anby",
        ],
    ),
    ("Soldier 11", &["soldier 11", "s11"]),
    ("Soukaku", &["soukaku"]),
    ("Starlight Billy", &["starlight billy", "starlightbilly"]),
    ("Sunna", &["sunna"]),
    ("Trigger", &["trigger"]),
    ("Velina Airgid", &["velina airgid", "velina"]),
    ("Vivian Banshee", &["vivian banshee", "vivian"]),
    ("Von Lycaon", &["von lycaon", "lycaon"]),
    ("Wise", &["wise"]),
    (
        "Yanagi Tsukishiro",
        &["yanagi tsukishiro", "tsukishiro yanagi", "yanagi"],
    ),
    ("Ye Shunguang", &["ye shunguang", "yeshunguang"]),
    ("Yidhari Murphy", &["yidhari murphy", "yidhari"]),
    ("Yixuan", &["yixuan", "yi xuan"]),
    ("Yuzuha Ukinami", &["yuzuha ukinami", "yuzuha"]),
    ("Zhao", &["zhao"]),
    ("Zhu Yuan", &["zhu yuan", "zhuyuan"]),
];

const GENERIC_TAGS: &[&str] = &[
    "zzz",
    "zenless",
    "zenless zone zero",
    "mod",
    "mods",
    "skin",
    "skins",
    "outfit",
    "3dmigoto",
    "xxmi",
    "zzmi",
    "wip",
    "new",
    "custom",
    "character",
    "characters",
    "texture",
    "preview",
    "uncategorized",
    "unknown",
    "other",
];

/// Words creators glue onto a character name (`EllenMod`, `Roxymod`) or append
/// as separate camel-case tokens (`AliceModMerged`). Used only to accept a token
/// that starts with a roster alias, never to match arbitrary substrings.
const TOKEN_SUFFIXES: &[&str] = &[
    "mods", "mod", "merged", "merge", "skins", "skin", "outfits", "outfit", "custom", "zzz",
    "xxmi", "3dmigoto",
];

/// GameBanana's own root-category names for the two non-character targets.
/// Reusing them keeps Installed grouping and the Browse category filter using
/// one vocabulary.
pub const UI_CATEGORY: &str = "UI";
pub const BANGBOO_CATEGORY: &str = "Bangboo Skins";

/// The single category an unrecognised mod falls back to.
const UNCATEGORIZED: &str = "Uncategorized";

#[cfg_attr(not(test), allow(dead_code))]
pub fn guess(metadata: Option<&ModMetadata>, base_name: &str) -> String {
    guess_with_context(metadata, base_name, base_name, &[])
}

/// Like [`guess`], but also considers the displayed mod name and INI/folder
/// hints collected while scanning. Folders are often generic (`Outfit 01`)
/// while the INI inside still says `Dialyn.ini`.
pub fn guess_with_context(
    metadata: Option<&ModMetadata>,
    base_name: &str,
    display_name: &str,
    hints: &[String],
) -> String {
    guess_with_content(metadata, base_name, display_name, hints, None)
}

/// As [`guess_with_context`], but `content_character` is the roster name the
/// mod's own INI hashes point at (see [`fixer_module_character`]). The folder
/// and INI names are only hints: a folder called `1Mod` or `mod_0042` is not a
/// character, so hash content wins whenever it can name one.
pub fn guess_with_content(
    metadata: Option<&ModMetadata>,
    base_name: &str,
    display_name: &str,
    hints: &[String],
    content_character: Option<&'static str>,
) -> String {
    // A sidecar label is a shortcut to a real character, not a category of its
    // own: it is passed through the same roster so `Velina` and `Velina Airgid`
    // collapse into one entry, and a stray tag like `Anim.` cannot survive.
    if let Some(label) = metadata.and_then(|meta| meta.character.as_deref()) {
        if let Some(label) = canonical_label(label) {
            return label.to_string();
        }

        // A GameBanana category the roster does not name yet keeps the
        // GameBanana name so a brand-new character stays visible as its own
        // category instead of collapsing into `Uncategorized`.
        if let Some(label) = unmapped_category(label) {
            return label;
        }
    }

    // Roster matching runs before any tag prefix so `[NSFW] Ellen Joe` or
    // `[4K] Zhu Yuan` resolve to the character, not the bracketed tag.
    let roster = best_roster_match(base_name, display_name, hints);

    // UI and Bangboo mods are not character skins. Only the folder and display
    // name are safe hints: character skins routinely ship a `ui.ini`, so INI
    // names would misclassify them. A UI pack may also contain a character's
    // hashes, so this stays ahead of the content match.
    if let Some(category) = category_target(base_name, display_name, roster.is_some()) {
        return category.to_string();
    }

    // The hashes inside the INIs are the mod's actual target. They resolve a
    // generic folder name (`1Mod`, `mod_0042`) that no name hint could.
    if let Some(character) = content_character {
        return character.to_string();
    }

    if let Some((character, _)) = roster {
        return character.to_string();
    }

    // Nothing authoritative matched. Never invent a category from a free-text
    // folder name — an unrecognised mod is `Uncategorized`.
    UNCATEGORIZED.to_string()
}

/// Map a fixer-database character module (`VelinaShadeOfLeisure`,
/// `Soldier11`) onto the roster display name (`Velina Airgid`, `Soldier 11`).
/// The database names are camel-case module names, so tokenizing them is what
/// lets [`roster_match`] find the character inside.
pub fn fixer_module_character(module: &str) -> Option<&'static str> {
    category_character(module)
}

/// Resolve one GameBanana subcategory name onto the canonical roster display
/// name, with exactly the matching rules the scanner uses: case-insensitive,
/// alias-aware, and the longest alias wins (`Soldier 0 Anby` beats `Anby
/// Demara`). `None` when the category names no roster character yet.
pub fn category_character(name: &str) -> Option<&'static str> {
    roster_match(name).map(|(character, _)| character)
}

/// The set of GameBanana subcategories that matched no roster entry on the last
/// sync. They are kept as their own category (never `Uncategorized`) and become
/// ordinary roster names the moment a later sync or roster update maps them.
static UNMAPPED_CATEGORIES: LazyLock<RwLock<HashSet<String>>> =
    LazyLock::new(|| RwLock::new(HashSet::new()));

fn unmapped_categories() -> &'static RwLock<HashSet<String>> {
    &UNMAPPED_CATEGORIES
}

/// Replace the known-but-unmapped GameBanana category names, called by
/// [`crate::mods::character_map`] after every sync.
pub fn set_unmapped_categories(names: impl IntoIterator<Item = String>) {
    let mut categories = unmapped_categories()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    categories.clear();
    categories.extend(
        names
            .into_iter()
            .map(|name| name.trim().to_lowercase())
            .filter(|name| !name.is_empty()),
    );
}

/// The GameBanana name to keep for a known-but-unmapped category, `None` when
/// `value` is not one. Only a name the last sync saw is kept, so a free-text
/// user label still cannot invent a category.
fn unmapped_category(value: &str) -> Option<String> {
    let key = value.trim().to_lowercase();
    if key.is_empty() {
        return None;
    }

    let categories = unmapped_categories()
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    categories.contains(&key).then(|| value.trim().to_string())
}

/// True when `value` is a GameBanana category with no roster match (yet).
pub fn is_unmapped_category(value: &str) -> bool {
    unmapped_category(value).is_some()
}

/// Serializes tests that replace the process-wide unmapped-category set, so a
/// parallel test cannot clear it mid-assertion.
#[cfg(test)]
pub(crate) fn registry_test_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Map one free-text label (a sidecar character, an INI name) onto the
/// authoritative vocabulary, or `None` when it is not one of them.
fn canonical_label(value: &str) -> Option<&'static str> {
    let value = value.trim();
    if value.is_empty() || is_generic(value) {
        return None;
    }

    if let Some(category) = single_target(value) {
        return Some(category);
    }

    roster_match(value).map(|(character, _)| character)
}

/// Recognize the two non-character targets GameBanana exposes as root
/// categories. A UI token wins even beside a character name (`UI Reskin
/// Phoenix` is a UI mod, not a Phoenix skin). A Bangboo token beside a confident
/// roster name is ambiguous — a skin can simply feature a Bangboo — so the
/// character is kept there.
fn category_target(
    base_name: &str,
    display_name: &str,
    has_character: bool,
) -> Option<&'static str> {
    let mut bangboo = false;

    for name in [base_name, display_name] {
        if let Some(target) = single_target(name) {
            if target == UI_CATEGORY {
                return Some(UI_CATEGORY);
            }
            bangboo = true;
        }
    }

    if bangboo && !has_character {
        return Some(BANGBOO_CATEGORY);
    }

    None
}

/// The non-character target a single label names, if any. UI always beats
/// Bangboo, and animation/interface tags count as UI so an `Anim.` folder is a
/// UI mod rather than its own category.
fn single_target(value: &str) -> Option<&'static str> {
    let mut bangboo = false;

    for token in tokenize(value) {
        if is_ui_token(&token) {
            return Some(UI_CATEGORY);
        }
        if token == "bangboos" || token_matches_alias(&token, "bangboo") {
            bangboo = true;
        }
    }

    if bangboo {
        Some(BANGBOO_CATEGORY)
    } else {
        None
    }
}

/// A token that marks a mod as interface work rather than a character skin.
/// `anim` covers the `[Anim.]` / `animations` folder tags creators use for
/// animation and UI-drawer mods.
fn is_ui_token(token: &str) -> bool {
    token_matches_alias(token, "ui")
        || token_matches_alias(token, "hud")
        || token == "interface"
        || token_matches_alias(token, "anim")
        || token_matches_alias(token, "animation")
        || token_matches_alias(token, "animations")
}

/// The character the app is *sure* about, for deciding whether a freshly
/// installed mod collides with one that is already there. Unlike
/// [`guess_with_context`], the result is only ever a known ZZZ roster name
/// found in the sidecar metadata, the folder name, the display name, or an INI
/// hint.
///
/// Free-form tags (`[4K]`, `[NSFW]`) and custom user labels are deliberately
/// not "sure": treating them as characters would disable new mods for no
/// reason, so an unidentified or ambiguous mod reports `None`.
pub fn confident_character(
    metadata: Option<&ModMetadata>,
    base_name: &str,
    display_name: &str,
    hints: &[String],
) -> Option<&'static str> {
    if let Some(name) = metadata.and_then(|meta| meta.character.as_deref()) {
        let name = name.trim();
        if is_non_character_category(name) {
            return None;
        }
        if !name.is_empty() && !is_generic(name) {
            if let Some((character, _)) = roster_match(name) {
                return Some(character);
            }
        }
    }

    let roster = best_roster_match(base_name, display_name, hints);

    // A UI or Bangboo mod is not a character skin even when its title names one
    // (`UI Reskin Phoenix`). Collision detection must not disable it.
    if category_target(base_name, display_name, roster.is_some()).is_some() {
        return None;
    }

    roster.map(|(character, _)| character)
}

/// The two automatic category labels are targets, not roster characters, so
/// they must never participate in per-character collision decisions.
fn is_non_character_category(name: &str) -> bool {
    name.eq_ignore_ascii_case(UI_CATEGORY) || name.eq_ignore_ascii_case(BANGBOO_CATEGORY)
}

/// Longest roster alias found across the folder name, the display name and the
/// INI hints. `AnbyS0` must resolve to Soldier 0 Anby, not Anby Demara.
fn best_roster_match(
    base_name: &str,
    display_name: &str,
    hints: &[String],
) -> Option<(&'static str, usize)> {
    let mut best: Option<(&'static str, usize)> = None;

    for hint in std::iter::once(base_name)
        .chain(std::iter::once(display_name))
        .chain(hints.iter().map(String::as_str))
    {
        if let Some((character, length)) = roster_match(hint) {
            if best.map_or(true, |(_, best_length)| length > best_length) {
                best = Some((character, length));
            }
        }
    }

    best
}

fn is_generic(value: &str) -> bool {
    let normalized = normalize(value);
    GENERIC_TAGS.contains(&normalized.as_str())
}

/// Returns the roster display name and the length of the matched alias so the
/// longest match wins (`AnbyS0` is Soldier 0 Anby, not Anby Demara).
fn roster_match(name: &str) -> Option<(&'static str, usize)> {
    let tokens = tokenize(name);
    if tokens.is_empty() {
        return None;
    }

    let mut best: Option<(&'static str, usize)> = None;

    for (display, aliases) in ROSTER {
        for alias in *aliases {
            let alias_tokens = tokenize(alias);
            if alias_tokens.is_empty() {
                continue;
            }

            let matched = if alias_tokens.len() == 1 {
                tokens
                    .iter()
                    .any(|token| token_matches_alias(token, &alias_tokens[0]))
            } else {
                // `EllenJoe`, `NicoleDemara` and `AstraYao` keep the full name
                // in one token, so also test the alias with its spaces removed.
                let glued = alias_tokens.concat();
                tokens
                    .iter()
                    .any(|token| token_matches_alias(token, &glued))
                    || tokens.windows(alias_tokens.len()).any(|window| {
                        window
                            .iter()
                            .zip(&alias_tokens)
                            .all(|(token, alias_token)| token == alias_token)
                    })
            };

            if matched {
                let length = alias_tokens.iter().map(String::len).sum::<usize>();
                if best.map_or(true, |(_, best_length)| length > best_length) {
                    best = Some((display, length));
                }
            }
        }
    }

    best
}

fn token_matches_alias(token: &str, alias: &str) -> bool {
    if token == alias {
        return true;
    }

    let Some(mut rest) = token.strip_prefix(alias) else {
        return false;
    };

    // Peel generic suffixes so `nicolemod`, `roxymod` and `zhuyuanmod` match.
    loop {
        if rest.is_empty() {
            return true;
        }

        let mut stripped = false;
        for suffix in TOKEN_SUFFIXES {
            if let Some(next) = rest.strip_prefix(suffix) {
                rest = next;
                stripped = true;
                break;
            }
        }

        if !stripped {
            break;
        }
    }

    // Version tails glued straight onto the name (`NicoleDemarav2`, `Ellen01`).
    if let Some(version) = rest.strip_prefix('v').or_else(|| rest.strip_prefix('V')) {
        if !version.is_empty() && version.chars().all(|character| character.is_ascii_digit()) {
            return true;
        }
    }

    !rest.is_empty() && rest.chars().all(|character| character.is_ascii_digit())
}

/// Splits camel-case and separator-delimited names into lowercase tokens, so
/// `AliceMod_merged` -> `["alice", "mod", "merged"]` and `AnbyS0` ->
/// `["anby", "s0"]`.
fn tokenize(value: &str) -> Vec<String> {
    let chars: Vec<char> = value.chars().collect();
    let mut tokens = Vec::new();
    let mut current = String::new();

    for (index, &character) in chars.iter().enumerate() {
        if !character.is_alphanumeric() {
            push_token(&mut tokens, &mut current);
            continue;
        }

        let previous = index.checked_sub(1).and_then(|i| chars.get(i)).copied();
        let next = chars.get(index + 1).copied();
        let camel_boundary = character.is_uppercase()
            && previous.map_or(false, |value| {
                value.is_lowercase() || value.is_ascii_digit()
            });
        // Keep acronyms together but split them from a following name:
        // `ZZZEllen` -> `ZZZ` + `Ellen`.
        let acronym_boundary = character.is_uppercase()
            && previous.map_or(false, char::is_uppercase)
            && next.map_or(false, char::is_lowercase);

        if (camel_boundary || acronym_boundary) && !current.is_empty() {
            push_token(&mut tokens, &mut current);
        }

        current.push(character);
    }

    push_token(&mut tokens, &mut current);
    tokens
}

fn push_token(tokens: &mut Vec<String>, current: &mut String) {
    if !current.is_empty() {
        tokens.push(current.to_lowercase());
        current.clear();
    }
}

/// Lowercase, strip punctuation, and collapse separators. Used for the
/// generic-tag check.
fn normalize(value: &str) -> String {
    value
        .chars()
        .map(|character| {
            if character.is_alphanumeric() {
                character.to_ascii_lowercase()
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metadata_character(character: &str) -> ModMetadata {
        ModMetadata {
            character: Some(character.into()),
            ..ModMetadata::default()
        }
    }

    #[test]
    fn maps_short_names_to_the_full_roster_name() {
        assert_eq!(guess(None, "VelinaMod"), "Velina Airgid");
        assert_eq!(guess(None, "LuciaBoomDeYada"), "Lucia Elowen");
        assert_eq!(guess(None, "Roxymod"), "Roxy Ifrita Pryce");
        assert_eq!(guess(None, "SigridNakhimov"), "Sigrid de L'Azur");
        assert_eq!(guess(None, "Nekomata"), "Nekomiya Mana");
        assert_eq!(guess(None, "Rina Outfit"), "Alexandrina Sebastiane");
        assert_eq!(guess(None, "Lucy Skirt"), "Luciana de Montefio");
    }

    #[test]
    fn maps_sidecar_labels_onto_the_same_roster() {
        // The GameBanana subcategory carries the full name; a hand-named folder
        // carries the short one. Both must collapse into one category.
        assert_eq!(
            guess(Some(&metadata_character("Velina Airgid")), "VelinaMod"),
            "Velina Airgid"
        );
        assert_eq!(
            guess(Some(&metadata_character("Velina")), "Some Folder"),
            "Velina Airgid"
        );
        assert_eq!(
            guess(Some(&metadata_character("Rina")), "Some Folder"),
            "Alexandrina Sebastiane"
        );
    }

    #[test]
    fn ignores_sidecar_labels_that_are_not_roster_names() {
        // A stray label is not a category; fall through to the folder name.
        assert_eq!(
            guess(Some(&metadata_character("Custom Name")), "[Ellen Joe] Skin"),
            "Ellen Joe"
        );
        assert_eq!(
            guess(Some(&metadata_character("My Custom Label")), "Some Random Outfit"),
            UNCATEGORIZED
        );
    }

    #[test]
    fn matches_characters_inside_tag_prefixes() {
        assert_eq!(guess(None, "[Yixuan] Red Dress"), "Yixuan");
        assert_eq!(guess(None, "[ZZZ] Ellen Joe Streetwear"), "Ellen Joe");
        assert_eq!(guess(None, "【Yixuan】Red Dress"), "Yixuan");
    }

    #[test]
    fn matches_camel_case_and_glued_mod_suffixes() {
        assert_eq!(guess(None, "EllenMod_merge"), "Ellen Joe");
        assert_eq!(guess(None, "Nicolemod"), "Nicole Demara");
        assert_eq!(guess(None, "Zhuyuanmod"), "Zhu Yuan");
        assert_eq!(guess(None, "JuFufu-Bache v1.0"), "Ju Fufu");
        assert_eq!(guess(None, "AstraYaoMod"), "Astra Yao");
        assert_eq!(guess(None, "YiXuanMod"), "Yixuan");
    }

    #[test]
    fn prefers_the_longest_character_match() {
        assert_eq!(
            guess(None, "AnbyS0 - Leotard Soldier! v12b (QD)"),
            "Soldier 0 Anby"
        );
        assert_eq!(guess(None, "S11Mod"), "Soldier 11");
    }

    #[test]
    fn colliding_families_resolve_to_one_longer_name() {
        // "Starlight Billy" must beat the "Billy Kid" prefix and "Severian
        // Lowell" the "Seth Lowell"-style short form.
        assert_eq!(guess(None, "StarlightBillyMod"), "Starlight Billy");
        assert_eq!(guess(None, "BillyKidMod"), "Billy Kid");
        assert_eq!(guess(None, "SeverianLowellMod"), "Severian Lowell");
        assert_eq!(guess(None, "SethLowellMod"), "Seth Lowell");
        assert_eq!(guess(None, "AnbyDemaraMod"), "Anby Demara");
        assert_eq!(guess(None, "Soldier0AnbyMod"), "Soldier 0 Anby");
    }

    #[test]
    fn maps_fixer_module_names_onto_the_roster() {
        assert_eq!(
            fixer_module_character("VelinaShadeOfLeisure"),
            Some("Velina Airgid")
        );
        assert_eq!(fixer_module_character("Soldier11"), Some("Soldier 11"));
        assert_eq!(fixer_module_character("JaneDoe"), Some("Jane Doe"));
        assert_eq!(fixer_module_character("UnknownModule"), None);
    }

    #[test]
    fn hash_content_names_a_generic_folder() {
        assert_eq!(
            guess_with_content(
                None,
                "1Mod",
                "1Mod",
                &["mod.ini".to_string()],
                Some("Velina Airgid")
            ),
            "Velina Airgid"
        );
        // No content match and no name hint stays Uncategorized.
        assert_eq!(
            guess_with_content(None, "1Mod", "1Mod", &["mod.ini".to_string()], None),
            UNCATEGORIZED
        );
        // A UI pack keeps its category even if it ships character hashes.
        assert_eq!(
            guess_with_content(None, "UI Reskin", "UI Reskin", &[], Some("Velina Airgid")),
            UI_CATEGORY
        );
    }

    #[test]
    fn uses_display_name_and_ini_hints() {
        assert_eq!(
            guess_with_context(None, "Outfit 01", "Dialyn Summer", &[]),
            "Dialyn"
        );
        assert_eq!(
            guess_with_context(None, "Mod A", "Mod A", &["Dialyn.ini".to_string()]),
            "Dialyn"
        );
    }

    #[test]
    fn ignores_tag_prefixes_when_a_character_matches() {
        assert_eq!(guess(None, "[NSFW] Ellen Joe Streetwear"), "Ellen Joe");
        assert_eq!(guess(None, "[4K] Zhu Yuan"), "Zhu Yuan");
    }

    #[test]
    fn matches_full_names_written_without_spaces() {
        assert_eq!(guess(None, "ellenjoe_bunny"), "Ellen Joe");
        assert_eq!(guess(None, "nicoledemarav2"), "Nicole Demara");
        assert_eq!(guess(None, "astrayaomod"), "Astra Yao");
    }

    #[test]
    fn falls_back_to_uncategorized() {
        assert_eq!(guess(None, "Some Random Outfit"), "Uncategorized");
        assert_eq!(guess(None, "JiggleForgeShaderFix"), "Uncategorized");
    }

    #[test]
    fn unrecognised_bracket_tags_do_not_become_categories() {
        // `[Anim.]`-style folder tags used to be read as a character.
        assert_eq!(guess(None, "[Anim.] Pose Pack"), UI_CATEGORY);
        assert_eq!(guess(None, "[Random] Something"), UNCATEGORIZED);
    }

    #[test]
    fn animation_and_interface_mods_land_in_ui() {
        assert_eq!(guess(None, "[Anim.] Pose Pack"), UI_CATEGORY);
        assert_eq!(guess(None, "Animation Toggles"), UI_CATEGORY);
        assert_eq!(guess(None, "UI Anim Edit"), UI_CATEGORY);
        assert_eq!(guess(None, "animationsmod"), UI_CATEGORY);
        assert_eq!(
            guess(Some(&metadata_character("Anim.")), "Some Folder"),
            UI_CATEGORY
        );
    }

    #[test]
    fn keeps_a_known_unmapped_gamebanana_category_visible() {
        let _guard = registry_test_lock();
        set_unmapped_categories(vec!["Nova Quill".to_string()]);

        // The sidecar keeps the GameBanana name as its own category instead of
        // collapsing into Uncategorized, and is flagged unmapped.
        assert_eq!(
            guess(Some(&metadata_character("Nova Quill")), "Some Folder"),
            "Nova Quill"
        );
        assert!(is_unmapped_category("nova quill"));
        assert!(!is_unmapped_category("Ellen Joe"));

        // A free-text label the last sync never saw still cannot invent one.
        assert_eq!(
            guess(Some(&metadata_character("My Custom Label")), "Some Random Outfit"),
            UNCATEGORIZED
        );

        set_unmapped_categories(Vec::<String>::new());
        assert_eq!(
            guess(Some(&metadata_character("Nova Quill")), "Some Folder"),
            UNCATEGORIZED
        );
    }

    #[test]
    fn recognizes_ui_and_bangboo_targets() {
        // UI wins beside a character name: the mod edits the interface, not
        // the character it depicts.
        assert_eq!(guess(None, "UI Reskin Phoenix"), "UI");
        assert_eq!(guess(None, "Animated NSFW Nicole Ui"), "UI");
        assert_eq!(guess(None, "HUD Overhaul"), "UI");
        assert_eq!(guess(None, "[UI] Clean Menus"), "UI");
        assert_eq!(guess(None, "Bangboo Reskin"), "Bangboo Skins");
        assert_eq!(guess(None, "ZZZ-Bangboo-tomori"), "Bangboo Skins");
        assert_eq!(
            guess_with_context(None, "Outfit 01", "Bangboo Edition", &[]),
            "Bangboo Skins"
        );
    }

    #[test]
    fn explicit_categories_and_ambiguous_names_are_not_overridden() {
        assert_eq!(
            guess(Some(&metadata_character("Bangboo Skins")), "UI Pack"),
            "Bangboo Skins"
        );

        // A character plus a Bangboo reference is ambiguous; keep the character.
        assert_eq!(guess(None, "Ellen Bangboo Hoodie"), "Ellen Joe");
    }

    #[test]
    fn ui_ini_names_do_not_override_a_character() {
        // Many character skins ship a `ui.ini` for their menu icon.
        assert_eq!(
            guess_with_context(None, "EllenMod", "EllenMod", &["ui.ini".to_string()]),
            "Ellen Joe"
        );
    }

    #[test]
    fn confident_character_requires_a_known_roster_name() {
        assert_eq!(
            confident_character(None, "EllenMod_merge", "EllenMod_merge", &[]),
            Some("Ellen Joe")
        );
        assert_eq!(
            confident_character(None, "Outfit 01", "Outfit 01", &["Dialyn.ini".to_string()]),
            Some("Dialyn")
        );
        // A UI mod titles a character but is not that character's skin.
        assert_eq!(
            confident_character(None, "UI Reskin Phoenix", "UI Reskin Phoenix", &[]),
            None
        );
        assert_eq!(
            confident_character(None, "Bangboo Reskin", "Bangboo Reskin", &[]),
            None
        );
        assert_eq!(
            confident_character(Some(&metadata_character("UI")), "Phoenix", "Phoenix", &[]),
            None
        );
        assert_eq!(
            confident_character(
                Some(&metadata_character("Anim.")),
                "Some Folder",
                "Some Folder",
                &[]
            ),
            None
        );
        // A `[Tag]` prefix that is not a known character is ambiguous, so it must
        // not look like a collision.
        assert_eq!(
            confident_character(None, "[4K] Something", "[4K] Something", &[]),
            None
        );
        assert_eq!(
            confident_character(None, "Some Random Outfit", "Some Random Outfit", &[]),
            None
        );
    }

    #[test]
    fn confident_character_maps_short_metadata_names() {
        assert_eq!(
            confident_character(Some(&metadata_character("Ellen")), "Outfit 01", "Outfit 01", &[]),
            Some("Ellen Joe")
        );
        assert_eq!(
            confident_character(
                Some(&metadata_character("Velina Airgid")),
                "Some Folder",
                "Some Folder",
                &[]
            ),
            Some("Velina Airgid")
        );

        // A custom user label is not a ZZZ character, so two mods carrying it
        // must not disable each other.
        assert_eq!(
            confident_character(
                Some(&metadata_character("My Custom Label")),
                "Outfit 01",
                "Outfit 01",
                &[]
            ),
            None
        );
    }
}
