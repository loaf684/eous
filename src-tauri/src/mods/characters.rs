use std::collections::HashMap;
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
    ("Asaba Harumasa", &["asaba harumasa", "harumasa asaba", "harumasa"]),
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
    (
        "Dracaene Sunbringer",
        &["dracaene sunbringer", "dracaene"],
    ),
    (
        "Eldreda Sunbringer",
        &["eldreda sunbringer", "eldreda"],
    ),
    ("Ellen Joe", &["ellen joe", "ellen"]),
    ("Evelyn Chevalier", &["evelyn chevalier", "evelyn"]),
    ("Grace Howard", &["grace howard", "grace"]),
    ("Hoshimi Miyabi", &["hoshimi miyabi", "miyabi hoshimi", "miyabi"]),
    ("Hugo Vlad", &["hugo vlad", "hugo"]),
    ("Jane Doe", &["jane doe", "jane"]),
    ("Ju Fufu", &["ju fufu", "jufufu", "fufu"]),
    ("Koleda Belobog", &["koleda belobog", "koleda"]),
    ("Komano Manato", &["komano manato", "manato komano", "komano", "manato"]),
    ("Lighter", &["lighter"]),
    (
        "Lindverne Sunbringer",
        &["lindverne sunbringer", "lindverne", "lindbern"],
    ),
    ("Lucia Elowen", &["lucia elowen", "lucia"]),
    (
        "Luciana de Montefio",
        &["luciana de montefio", "luciana", "lucy"],
    ),
    ("Nangong Yu", &["nangong yu", "nangong"]),
    (
        "Nekomiya Mana",
        &["nekomiya mana", "mana nekomiya", "nekomiya", "nekomata"],
    ),
    ("Nicole Demara", &["nicole demara", "nicole"]),
    ("Norma Hollowell", &["norma hollowell", "norma"]),
    (
        "Orphie Magnusson",
        &[
            "orphie magnusson",
            "orphie magus",
            "orphie and magus",
            "orphie",
            "orpheus",
            "magus",
        ],
    ),
    ("Pan Yinhu", &["pan yinhu", "panyinhu", "yinhu"]),
    ("Phoenix Reffaella", &["phoenix reffaella", "phoenix", "pheonix"]),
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
            "silver soldier anby",
            "silver anby",
            "soldier 0",
            "s0 anby",
            "s anby",
            "sanby",
            "anby s0",
            "anbys0",
            "anby 0",
            "anby0",
            "soldier0anby",
        ],
    ),
    ("Soldier 11", &["soldier 11", "soldier11", "s11"]),
    ("Soukaku", &["soukaku"]),
    (
        "Starlight Billy",
        &["starlight billy", "starlightbilly", "s billy", "sbilly"],
    ),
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
    ("Ye Shunguang", &["ye shunguang", "yeshunguang", "shunguang"]),
    ("Yidhari Murphy", &["yidhari murphy", "yidhari"]),
    ("Yixuan", &["yixuan", "yi xuan"]),
    ("Yuzuha Ukinami", &["yuzuha ukinami", "ukinami yuzuha", "yuzuha"]),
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
    // Body-part and material words that appear in almost every mod. They are
    // never roster aliases, and listing them keeps the generic-label check
    // honest for content scanning (a resource called `body.dds` names nobody).
    "body",
    "hair",
    "face",
    "head",
    "eye",
    "eyes",
    "suit",
    "clothes",
    "cloth",
    "tex",
    "textures",
    "normal",
    "material",
    "materials",
    "map",
    "diffuse",
    "shadow",
    "base",
];

/// Words creators glue onto a character name (`EllenMod`, `Roxymod`) or append
/// as separate camel-case tokens (`AliceModMerged`). Used only to accept a token
/// that starts with a roster alias, never to match arbitrary substrings.
///
/// The body-part and material words matter for resource file names, which are
/// routinely glued (`GracebodyADiffuse.dds`, `EllenhairTexture`). Stripping them
/// is still anchored at the alias prefix; a token that merely *contains* a
/// generic word (`database`) names nobody.
const TOKEN_SUFFIXES: &[&str] = &[
    "mods", "mod", "merged", "merge", "skins", "skin", "outfits", "outfit", "custom", "recolor",
    "recolour", "fixed", "fix", "edit", "zzz", "xxmi", "zzmi", "gimi", "srmi", "wwmi", "efmi",
    "himi", "3dmigoto", "bodies", "body", "hairs", "hair", "faces", "face", "heads", "head",
    "eyes", "eye", "suits", "suit", "clothes", "cloth", "dress", "skirt", "legs", "leg", "arms",
    "arm", "hands", "hand", "feet", "foot", "tail", "horns", "horn", "ears", "ear", "wings",
    "wing", "coat", "knife", "stockings", "stocking", "bikini", "bunny", "maid", "swimsuit",
    "summer", "casual", "nsfw", "sfw", "textures", "texture", "tex", "normalmap", "normals",
    "normal", "materialmap", "materials", "material", "metalmap", "lightmap", "light", "maps",
    "map", "diffuse", "shadow", "mask", "glow", "base", "position", "texcoord", "blend", "mesh",
    "ib", "vb",
];

/// GameBanana's own root-category names for the two non-character targets.
/// Reusing them keeps Installed grouping and the Browse category filter using
/// one vocabulary.
pub const UI_CATEGORY: &str = "UI";
pub const BANGBOO_CATEGORY: &str = "Bangboo Skins";

/// The single category an unrecognised mod falls back to.
pub const UNCATEGORIZED: &str = "Uncategorized";

/// True when the bundled roster describes the active game. It is the Zenless
/// vocabulary and nothing else, so in another game's profile there is no
/// bundled roster: the GameBanana categories the last sync saw are the whole
/// vocabulary, and a ZZZ agent must never be offered, matched or grouped while
/// another profile is active.
pub fn roster_applies() -> bool {
    crate::api::game_id() == crate::api::DEFAULT_GAME_ID
}

/// Every roster display name, in the roster's own order. Empty while another
/// game's profile is active, so callers that offer a choice offer that game's
/// own characters instead.
pub fn roster_names() -> impl Iterator<Item = &'static str> {
    let applies = roster_applies();
    ROSTER.iter().filter(move |_| applies).map(|(display, _)| *display)
}

/// The GameBanana category names the last sync saw, with their GameBanana
/// spelling. Used by the category catalog the UI lists.
pub fn auto_category_names() -> Vec<String> {
    let categories = auto_categories()
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    let mut names: Vec<String> = categories.values().cloned().collect();
    names.sort_by_key(|name| name.to_lowercase());
    names
}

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

/// Where a mod's character came from, strongest evidence first. The order is
/// the resolution order [`guess_with_signals`] implements.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CharacterSource {
    /// A character the user picked in the mod detail panel. It is written to
    /// the sidecar with `characterManual`, so a rescan never re-derives it.
    Manual,
    /// An explicit `.zzmm.json` label the installer wrote.
    Sidecar,
    /// GameBanana's own `UI` / `Bangboo Skins` root category.
    Category,
    /// The fixer database resolved one of the mod's `hash =` lines.
    Hash,
    /// The mod folder, display name or an INI file name.
    NameHint,
    /// The name of a resource shipped inside the mod (`.ib`, `.buf`, `.dds`,
    /// `.png`).
    ResourceName,
    /// Free text in an INI body/comment or a readme/txt/md/json file.
    ContentText,
    /// Nothing matched; the mod is `Uncategorized`.
    None,
}

/// A decided character and the evidence it rests on.
#[derive(Debug, Clone)]
pub struct CharacterGuess {
    pub name: String,
    pub source: CharacterSource,
}

impl CharacterGuess {
    fn new(name: impl Into<String>, source: CharacterSource) -> Self {
        Self {
            name: name.into(),
            source,
        }
    }

    /// True when the name rests only on the weakest evidence — a resource file
    /// name or free text — so the UI can mark it instead of presenting it as
    /// certain.
    pub fn inferred(&self) -> bool {
        matches!(
            self.source,
            CharacterSource::ResourceName | CharacterSource::ContentText
        )
    }
}

/// Everything the scanner knows about one mod, grouped by how much each group
/// is trusted. Every list may be empty.
#[derive(Debug, Clone, Copy, Default)]
pub struct ModSignals<'a> {
    pub base_name: &'a str,
    pub display_name: &'a str,
    /// INI file names and the nested folders that hold them.
    pub name_hints: &'a [String],
    /// Resource file names (stems) shipped inside the mod.
    pub resource_hints: &'a [String],
    /// Bounded free text from INI bodies and readme files.
    pub text_hints: &'a [String],
    /// The character the mod's own INI hashes point at.
    pub content_character: Option<&'a str>,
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
    content_character: Option<&str>,
) -> String {
    guess_with_signals(
        metadata,
        &ModSignals {
            base_name,
            display_name,
            name_hints: hints,
            resource_hints: &[],
            text_hints: &[],
            content_character,
        },
    )
    .name
}

/// The character of a mod identified from all of its evidence, in an explicit
/// precedence order — strongest first:
///
/// 1. a `characterManual` sidecar label: the user's choice, never re-derived;
/// 2. the `.zzmm.json` sidecar an installer wrote (an explicit label is never
///    replaced);
/// 3. GameBanana's `UI` / `Bangboo Skins` target when the folder or display
///    name is one;
/// 4. the fixer database, via the mod's `hash =` lines;
/// 5. the folder, display and INI file names;
/// 6. the names of the resources inside the mod (`.ib`, `.buf`, `.dds`, `.png`);
/// 7. free text: INI bodies/comments and readme/txt/md/json files.
///
/// A weaker source may only suggest a name; it never overrides a stronger one.
/// Candidates come from both the roster and the auto-registered GameBanana
/// categories. Every source is matched on whole tokens, so a bare substring can
/// never select a character. A roster name always wins: the auto-registered
/// GameBanana categories are only consulted when no roster name matches the
/// source at all. When two different candidates tie on the longest match inside
/// the same source, the result is `Uncategorized` rather than a coin flip.
///
/// The two content sources at the bottom are treated as corroboration, not
/// evidence: one stray texture or one mention in a changelog names nobody. A
/// character is accepted from them only when at least two independent labels
/// (resource files, text lines) name it and it is the only one that often. A
/// folder name that *resembles* a character without naming one blocks those
/// sources entirely, so a typo falls back to `Uncategorized` instead of the
/// character whose textures happen to be shared.
pub fn guess_with_signals(
    metadata: Option<&ModMetadata>,
    signals: &ModSignals,
) -> CharacterGuess {
    // 1. A manual choice is the user's answer. It is stored verbatim and never
    // re-derived, which is what keeps a rescan from undoing it.
    if let Some(meta) = metadata {
        if meta.character_manual {
            if let Some(label) = meta.character.as_deref() {
                let label = label.trim();
                if !label.is_empty() {
                    // A choice that spells a known name is shown with the
                    // catalog's own spelling so `ellen` and `Ellen Joe` cannot
                    // become two groups; anything else (a custom label, a name
                    // only GameBanana knows) is kept exactly as typed.
                    let name = canonical_label(label)
                        .map(str::to_string)
                        .or_else(|| auto_category(label))
                        .unwrap_or_else(|| label.to_string());

                    return CharacterGuess::new(name, CharacterSource::Manual);
                }
            }
        }
    }

    // 2. A sidecar label is a shortcut to a real character, not a category of
    // its own: it is passed through the same roster so `Velina` and
    // `Velina Airgid` collapse into one entry, and a stray tag like `Anim.`
    // cannot survive.
    if let Some(label) = metadata.and_then(|meta| meta.character.as_deref()) {
        if let Some(label) = canonical_label(label) {
            return CharacterGuess::new(label, CharacterSource::Sidecar);
        }

        // An auto-registered GameBanana category keeps the GameBanana name so a
        // brand-new character stays its own category instead of collapsing into
        // `Uncategorized`.
        if let Some(label) = auto_category(label) {
            return CharacterGuess::new(label, CharacterSource::Sidecar);
        }
    }

    // Roster matching runs before any tag prefix so `[NSFW] Ellen Joe` or
    // `[4K] Zhu Yuan` resolve to the character, not the bracketed tag. Also
    // check auto-registered categories for games without a bundled roster so
    // `Furina Custom Animation` stays with `Furina` rather than jumping to UI.
    let roster = best_roster_match(signals.base_name, signals.display_name, signals.name_hints);
    let has_named_character = roster.is_some()
        || (!roster_applies()
            && matches!(
                best_candidate(
                    std::iter::once(signals.base_name)
                        .chain(std::iter::once(signals.display_name))
                        .chain(signals.name_hints.iter().map(String::as_str)),
                ),
                Candidate::Name(_)
            ));

    // 3. UI and Bangboo mods are not character skins. Only the folder and
    // display name are safe hints: character skins routinely ship a `ui.ini`,
    // so INI names would misclassify them. A UI pack may also contain a
    // character's hashes, so this stays ahead of the content match.
    if let Some(category) =
        category_target(signals.base_name, signals.display_name, has_named_character)
    {
        return CharacterGuess::new(category, CharacterSource::Category);
    }

    // 4. The hashes inside the INIs are the mod's actual target. They resolve a
    // generic folder name (`1Mod`, `mod_0042`) that no name hint could.
    if let Some(character) = signals.content_character {
        return CharacterGuess::new(character, CharacterSource::Hash);
    }

    let name_labels: Vec<&str> = std::iter::once(signals.base_name)
        .chain(std::iter::once(signals.display_name))
        .chain(signals.name_hints.iter().map(String::as_str))
        .collect();

    match best_candidate(name_labels.iter().copied()) {
        // 5. Folder, display and INI file names.
        Candidate::Name(name) => return CharacterGuess::new(name, CharacterSource::NameHint),
        Candidate::Ambiguous => return CharacterGuess::new(UNCATEGORIZED, CharacterSource::None),
        Candidate::None => {}
    }

    // A name that resembles a character without naming one (`Orphee
    // Magnuson`, `Ellen Jo`) is a near miss. Reading the contents of such a mod
    // is how a new or mistyped character used to land on a character whose
    // shared textures it ships, so stop and let the user answer.
    if has_near_miss(&name_labels) {
        return CharacterGuess::new(UNCATEGORIZED, CharacterSource::None);
    }

    match corroborated(signals.resource_hints.iter().map(String::as_str)) {
        // 6. Resource file names inside the mod, when several agree.
        Some(name) => return CharacterGuess::new(name, CharacterSource::ResourceName),
        None => {}
    }

    match corroborated(signals.text_hints.iter().map(String::as_str)) {
        // 7. Free text in INI bodies/comments and readme files, when it names
        // one character repeatedly and nobody else.
        Some(name) => return CharacterGuess::new(name, CharacterSource::ContentText),
        None => {}
    }

    // Nothing authoritative matched. Never invent a category from a free-text
    // folder name — an unrecognised mod is `Uncategorized`.
    CharacterGuess::new(UNCATEGORIZED, CharacterSource::None)
}

/// Map a fixer-database character module (`VelinaShadeOfLeisure`,
/// `Soldier11`) onto the roster display name (`Velina Airgid`, `Soldier 11`).
/// The database names are camel-case module names, so tokenizing them is what
/// lets [`roster_match`] find the character inside. A module the roster does not
/// name still matches an auto-registered GameBanana category on whole tokens, so
/// a hash can resolve a brand-new character too.
pub fn fixer_module_character(module: &str) -> Option<String> {
    if let Some(character) = category_character(module) {
        return Some(character.to_string());
    }

    auto_candidate(module)
}

/// Resolve one GameBanana subcategory name onto the canonical roster display
/// name, with exactly the matching rules the scanner uses: case-insensitive,
/// alias-aware, and the longest alias wins (`Soldier 0 Anby` beats `Anby
/// Demara`). `None` when the category names no roster character yet.
pub fn category_character(name: &str) -> Option<&'static str> {
    category_character_for_roster(name, roster_applies())
}

/// Like [`category_character`], with an explicit flag for whether the bundled
/// Zenless roster applies (used by background sync tasks that bind their game
/// profile once instead of re-reading the global active game).
pub fn category_character_for_roster(name: &str, use_roster: bool) -> Option<&'static str> {
    if !use_roster {
        return None;
    }
    roster_match_unchecked(name).map(|(character, _)| character)
}

/// The GameBanana subcategories that matched no roster entry on the last sync.
/// They are ordinary categories — named exactly as GameBanana names them — so a
/// mod resolves to one from its sidecar label, its folder/INI names or its
/// content instead of collapsing into `Uncategorized` or keeping a raw folder
/// name. Registry lookups are whole-token only (see [`for_each_auto_candidate`])
/// and never beat a roster name, so a loose substring cannot invent a category.
static AUTO_CATEGORIES: LazyLock<RwLock<HashMap<String, String>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

fn auto_categories() -> &'static RwLock<HashMap<String, String>> {
    &AUTO_CATEGORIES
}

/// Replace the auto-registered GameBanana category names, called by
/// [`crate::mods::character_map`] after every sync. Keyed by the lowercase name
/// so a lookup is one hash; the value keeps the GameBanana spelling so a mod
/// identified from content is filed under the same label Browse shows.
pub fn set_auto_categories(names: impl IntoIterator<Item = String>) {
    let mut categories = auto_categories()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    categories.clear();
    for name in names {
        let name = name.trim();
        if !name.is_empty() {
            categories.insert(name.to_lowercase(), name.to_string());
        }
    }
}

/// The GameBanana name to keep for an auto-registered category, `None` when
/// `value` is not one. Only a name the last sync saw is kept, so a free-text
/// user label still cannot invent a category.
fn auto_category(value: &str) -> Option<String> {
    let key = value.trim().to_lowercase();
    if key.is_empty() {
        return None;
    }

    let categories = auto_categories()
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    categories.get(&key).cloned()
}

/// Serializes tests that replace the process-wide auto-category set, so a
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
/// categories. Strict UI tokens (`ui`, `hud`, `interface`) win even beside a
/// character name (`UI Reskin Phoenix` is a UI mod, not a Phoenix skin).
/// Animation-only tags (`anim`, `animation`) and Bangboo tokens beside a
/// confident character name are ambiguous — a skin can ship custom animations
/// or feature a Bangboo — so the character is kept there.
fn category_target(
    base_name: &str,
    display_name: &str,
    has_character: bool,
) -> Option<&'static str> {
    let mut anim = false;
    let mut bangboo = false;

    for name in [base_name, display_name] {
        for token in tokenize(name) {
            if is_strict_ui_token(&token) {
                return Some(UI_CATEGORY);
            }
            if is_anim_token(&token) {
                anim = true;
            }
            if roster_applies()
                && (token == "bangboos" || token_matches_alias(&token, "bangboo"))
            {
                bangboo = true;
            }
        }
    }

    if anim && !has_character {
        return Some(UI_CATEGORY);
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
        if is_strict_ui_token(&token) || is_anim_token(&token) {
            return Some(UI_CATEGORY);
        }
        if roster_applies() && (token == "bangboos" || token_matches_alias(&token, "bangboo")) {
            bangboo = true;
        }
    }

    if bangboo {
        Some(BANGBOO_CATEGORY)
    } else {
        None
    }
}

/// A token that unconditionally marks a mod as interface work rather than a
/// character skin.
fn is_strict_ui_token(token: &str) -> bool {
    token_matches_alias(token, "ui")
        || token_matches_alias(token, "hud")
        || token == "interface"
}

/// Animation tags (`[Anim.]` / `animations`). They land in `UI` when no
/// character is named, without hijacking a character mod that mentions custom
/// animations.
fn is_anim_token(token: &str) -> bool {
    token_matches_alias(token, "anim")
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
) -> Option<String> {
    if let Some(name) = metadata.and_then(|meta| meta.character.as_deref()) {
        let name = name.trim();
        if is_non_character_category(name) {
            return None;
        }
        if !name.is_empty() && !is_generic(name) {
            if let Some((character, _)) = roster_match(name) {
                return Some(character.to_string());
            }
            if let Some(character) = auto_category(name) {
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

    if let Some((character, _)) = roster {
        return Some(character.to_string());
    }

    // For games without a bundled roster (Genshin, HSR, WuWa, ...) or
    // auto-registered GameBanana categories, match whole-token category names
    // so duplicate-character collision prevention works there too.
    let prepared: Vec<PreparedLabel> = std::iter::once(base_name)
        .chain(std::iter::once(display_name))
        .chain(hints.iter().map(String::as_str))
        .filter_map(prepare)
        .collect();
    if let Some(Candidate::Name(name)) = best_from(&prepared, &auto_token_index()) {
        return Some(name);
    }

    None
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

/// One pre-tokenized roster alias. The alias list is built once so matching a
/// label does not re-tokenize the whole roster on every call — the scan runs it
/// over every hint and every bounded free-text line.
struct Alias {
    display: &'static str,
    tokens: Vec<String>,
    length: usize,
    /// First byte of the alias's first token. A candidate can only appear in a
    /// label token that starts with it, which makes a per-line prefilter sound.
    first: u8,
}

static ALIASES: LazyLock<Vec<Alias>> = LazyLock::new(|| {
    let mut aliases = Vec::new();

    for (display, names) in ROSTER {
        for name in *names {
            let tokens = tokenize(name);
            let Some(first) = tokens.first().and_then(|token| token.bytes().next()) else {
                continue;
            };

            aliases.push(Alias {
                display,
                length: tokens.iter().map(String::len).sum(),
                tokens,
                first,
            });
        }
    }

    aliases
});

/// True when `alias_tokens` occurs in `tokens` on whole-token boundaries. A
/// single-token alias may carry a glued generic suffix (`Roxymod`); a
/// multi-token alias may be glued into one token (`EllenJoe`) or appear as
/// consecutive tokens (`Ellen Joe`). Never a bare substring.
fn alias_matches(tokens: &[String], alias_tokens: &[String]) -> bool {
    let Some(first) = alias_tokens.first() else {
        return false;
    };

    if alias_tokens.len() == 1 {
        return tokens.iter().any(|token| token_matches_alias(token, first));
    }

    // `EllenJoe`, `NicoleDemara` and `AstraYao` keep the full name in one
    // token, so also test the alias with its spaces removed.
    let glued = alias_tokens.concat();
    tokens.iter().any(|token| token_matches_alias(token, &glued))
        || tokens.windows(alias_tokens.len()).any(|window| {
            window
                .iter()
                .zip(alias_tokens)
                .all(|(token, alias_token)| token == alias_token)
        })
}

/// Returns the roster display name and the length of the matched alias so the
/// longest match wins (`AnbyS0` is Soldier 0 Anby, not Anby Demara). `None`
/// while another game's profile is active: the roster describes Zenless, and a
/// Genshin mod called `Trigger` must not become a ZZZ agent.
fn roster_match(name: &str) -> Option<(&'static str, usize)> {
    if !roster_applies() {
        return None;
    }
    roster_match_unchecked(name)
}

fn roster_match_unchecked(name: &str) -> Option<(&'static str, usize)> {
    let tokens = tokenize(name);
    if tokens.is_empty() {
        return None;
    }

    let mut best: Option<(&'static str, usize)> = None;

    for alias in ALIASES.iter() {
        if alias_matches(&tokens, &alias.tokens)
            && best.map_or(true, |(_, best_length)| alias.length > best_length)
        {
            best = Some((alias.display, alias.length));
        }
    }

    best
}

/// The outcome of resolving one source's labels.
enum Candidate {
    /// The single character named the longest way in this source.
    Name(String),
    /// Two different characters tied on the longest match: no coin flip.
    Ambiguous,
    /// This source names nobody.
    None,
}

/// What one visited candidate does to the running best.
enum CandidateStep {
    Take,
    Tie,
    Ignore,
}

/// One label, pre-tokenized with the first-byte bitmap matching uses, so the
/// roster pass and the auto-category pass share one tokenization.
struct PreparedLabel {
    tokens: Vec<String>,
    first: [bool; 256],
}

fn prepare(label: &str) -> Option<PreparedLabel> {
    let tokens = tokenize(label);
    if tokens.is_empty() {
        return None;
    }

    // Every match needs a label token that *starts with* the candidate's first
    // byte, so one bitmap of the present first bytes skips almost every alias on
    // a free-text line.
    let mut first = [false; 256];
    for token in &tokens {
        if let Some(byte) = token.bytes().next() {
            first[byte as usize] = true;
        }
    }

    Some(PreparedLabel { tokens, first })
}

/// The auto-registered GameBanana categories, pre-tokenized so matching stays
/// cheap. Returns `(canonical name, tokens, length)`.
fn auto_token_index() -> Vec<(String, Vec<String>, usize)> {
    let categories = auto_categories()
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    categories
        .values()
        .map(|display| {
            let tokens = tokenize(display);
            let length = tokens.iter().map(String::len).sum();
            (display.clone(), tokens, length)
        })
        .collect()
}

/// The single strongest candidate across the prepared labels, drawn from the
/// roster aliases plus `auto` (empty for the roster-only pass). The longest
/// match wins; two different names of the same length are ambiguous, never a
/// coin flip. `None` when this candidate set names nobody.
fn best_from(
    labels: &[PreparedLabel],
    auto: &[(String, Vec<String>, usize)],
) -> Option<Candidate> {
    best_from_for(labels, auto, roster_applies())
}

fn best_from_for(
    labels: &[PreparedLabel],
    auto: &[(String, Vec<String>, usize)],
    use_roster: bool,
) -> Option<Candidate> {
    let mut best: Option<(String, usize)> = None;
    let mut tied = false;

    let mut record = |name: &str, length: usize| {
        let step = match best.as_ref() {
            None => CandidateStep::Take,
            Some((best_name, best_length)) => {
                if length > *best_length {
                    CandidateStep::Take
                } else if length == *best_length && best_name.as_str() != name {
                    CandidateStep::Tie
                } else {
                    CandidateStep::Ignore
                }
            }
        };

        match step {
            CandidateStep::Take => {
                best = Some((name.to_string(), length));
                tied = false;
            }
            CandidateStep::Tie => tied = true,
            CandidateStep::Ignore => {}
        }
    };

    for label in labels {
        if use_roster {
            for alias in ALIASES.iter() {
                if label.first[alias.first as usize] && alias_matches(&label.tokens, &alias.tokens)
                {
                    record(alias.display, alias.length);
                }
            }
        }

        for (display, alias_tokens, length) in auto {
            if alias_tokens
                .first()
                .and_then(|token| token.bytes().next())
                .map_or(false, |first| label.first[first as usize])
                && alias_matches(&label.tokens, alias_tokens)
            {
                record(display, *length);
            }
        }
    }

    match best {
        None => None,
        Some(_) if tied => Some(Candidate::Ambiguous),
        Some((name, _)) => Some(Candidate::Name(name)),
    }
}

/// The single strongest candidate across one source's labels. A roster name
/// always wins: the auto-registered GameBanana categories are only consulted
/// when no roster name matches the source at all, so an auto entry can never
/// steal a match from the roster.
fn best_candidate<'a>(labels: impl IntoIterator<Item = &'a str>) -> Candidate {
    let prepared: Vec<PreparedLabel> = labels.into_iter().filter_map(prepare).collect();
    if prepared.is_empty() {
        return Candidate::None;
    }

    if let Some(candidate) = best_from(&prepared, &[]) {
        return candidate;
    }

    best_from(&prepared, &auto_token_index()).unwrap_or(Candidate::None)
}

/// A character named independently by at least two labels of one weak source
/// (resource files, free-text lines), and by no other character that often.
///
/// One stray asset from another character's pack, or one name in a credits
/// list, is not evidence: a single mention never decides. Two mentions of the
/// same character are accepted only when no second character is named as often,
/// so a genuinely mixed pack stays `Uncategorized` instead of picking a side.
fn corroborated<'a>(labels: impl IntoIterator<Item = &'a str>) -> Option<String> {
    let prepared: Vec<PreparedLabel> = labels.into_iter().filter_map(prepare).collect();
    if prepared.is_empty() {
        return None;
    }

    let auto = auto_token_index();
    let mut votes: HashMap<String, usize> = HashMap::new();

    for label in &prepared {
        let single = std::slice::from_ref(label);
        // Roster first, exactly like `best_candidate`.
        let candidate = best_from(single, &[])
            .or_else(|| best_from(single, &auto))
            .unwrap_or(Candidate::None);

        if let Candidate::Name(name) = candidate {
            *votes.entry(name).or_default() += 1;
        }
    }

    let mut ranked: Vec<(String, usize)> = votes
        .into_iter()
        .filter(|(_, count)| *count >= 2)
        .collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1));

    let (first, top_count) = ranked.first()?.clone();
    if let Some((_, runner_up)) = ranked.get(1) {
        // Accept an overwhelming majority (e.g. 24 resources naming the mod's
        // target vs. 2 shared eyelashes from another character), while still
        // treating genuinely mixed packs as ambiguous.
        if top_count < runner_up.saturating_mul(3) {
            return None;
        }
    }

    Some(first)
}

/// Tokens shorter than this are too close to ordinary words to judge by
/// resemblance (`Ben`, `Aga`, `Seed`).
const NEAR_MISS_MIN_CHARS: usize = 5;

/// Ordinary English words that happen to be one edit away from a roster alias
/// (`belly` ↔ `belle`, `paper` ↔ `piper`, `astral` ↔ `astra`, `price` ↔
/// `pryce`, `wheels` ↔ `wheel`, etc.). They are real words in mod titles, not
/// misspelled character names, so they must not block content fallback.
const COMMON_NON_TYPOS: &[&str] = &[
    "alive", "alike", "slice", "astral", "belly", "bells", "bills", "silly", "grade", "grave",
    "grape", "graces", "trace", "brace", "lights", "fighter", "tighter", "brighter", "lucid",
    "lunar", "norms", "paper", "pipes", "price", "pride", "prime", "prize", "sunny", "sauna",
    "triggers", "wheels", "white", "while", "write", "whole", "wicked", "lower",
];

/// True when a strong label carries a token that differs from a roster alias by
/// a single typo. Such a mod is probably for that character, but filling it in
/// would be a guess: the safe answer is to ask (`Uncategorized`).
fn has_near_miss(labels: &[&str]) -> bool {
    if !roster_applies() {
        return false;
    }

    for label in labels {
        for token in tokenize(label) {
            if token.chars().count() < NEAR_MISS_MIN_CHARS
                || is_generic(&token)
                || COMMON_NON_TYPOS.contains(&token.as_str())
            {
                continue;
            }

            let Some(first) = token.as_bytes().first().copied() else {
                continue;
            };

            for alias in ALIASES.iter() {
                for alias_token in &alias.tokens {
                    if alias_token.chars().count() < NEAR_MISS_MIN_CHARS
                        || alias_token.as_bytes().first().copied() != Some(first)
                    {
                        continue;
                    }

                    // Identical tokens are an exact match, which the name pass
                    // above would already have found; only typos stay.
                    if token != *alias_token && differs_by_one(&token, alias_token) {
                        return true;
                    }
                }
            }
        }
    }

    false
}

/// True when `a` and `b` differ by exactly one insertion, deletion or
/// substitution. Cheap scan with a bound of one; both inputs are lowercase
/// tokens.
fn differs_by_one(a: &str, b: &str) -> bool {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();

    match a.len().abs_diff(b.len()) {
        0 => {
            let mut differences = 0;
            for (left, right) in a.iter().zip(b.iter()) {
                if left != right {
                    differences += 1;
                    if differences > 1 {
                        return false;
                    }
                }
            }
            differences == 1
        }
        1 => {
            let (shorter, longer) = if a.len() < b.len() { (&a, &b) } else { (&b, &a) };
            let mut short = 0;
            let mut long = 0;
            let mut skipped = false;

            while short < shorter.len() && long < longer.len() {
                if shorter[short] == longer[long] {
                    short += 1;
                    long += 1;
                } else if skipped {
                    return false;
                } else {
                    skipped = true;
                    long += 1;
                }
            }

            true
        }
        _ => false,
    }
}

/// The longest auto-registered GameBanana category a single label names on whole
/// tokens, `None` when it names none — or two equally long ones.
fn auto_candidate(label: &str) -> Option<String> {
    let prepared = prepare(label)?;

    match best_from(&[prepared], &auto_token_index()) {
        Some(Candidate::Name(name)) => Some(name),
        _ => None,
    }
}

fn token_matches_alias(token: &str, alias: &str) -> bool {
    if token == alias {
        return true;
    }

    let Some(mut rest) = token.strip_prefix(alias) else {
        return false;
    };

    // Peel generic suffixes so `nicolemod`, `roxymod`, `zhuyuanmod` and
    // `gracebodyadiffuse` match. A single part letter (`a`..`d`) is only peeled
    // after at least one suffix was already stripped so names like `ellena`
    // never match `ellen`.
    let mut peeled_any = false;
    loop {
        if rest.is_empty() {
            return true;
        }

        let mut stripped = false;
        for suffix in TOKEN_SUFFIXES {
            if let Some(next) = rest.strip_prefix(suffix) {
                rest = next;
                peeled_any = true;
                stripped = true;
                break;
            }
        }

        if !stripped && peeled_any {
            if let Some(first_byte) = rest.as_bytes().first().copied() {
                if matches!(first_byte, b'a'..=b'd') {
                    rest = &rest[1..];
                    stripped = true;
                }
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
            fixer_module_character("VelinaShadeOfLeisure").as_deref(),
            Some("Velina Airgid")
        );
        assert_eq!(fixer_module_character("Soldier11").as_deref(), Some("Soldier 11"));
        assert_eq!(fixer_module_character("JaneDoe").as_deref(), Some("Jane Doe"));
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
    fn keeps_an_auto_registered_gamebanana_category_visible() {
        let _guard = registry_test_lock();
        set_auto_categories(vec!["Nova Quill".to_string()]);

        // The sidecar keeps the GameBanana name as its own category instead of
        // collapsing into Uncategorized.
        assert_eq!(
            guess(Some(&metadata_character("Nova Quill")), "Some Folder"),
            "Nova Quill"
        );

        // A free-text label the last sync never saw still cannot invent one.
        assert_eq!(
            guess(Some(&metadata_character("My Custom Label")), "Some Random Outfit"),
            UNCATEGORIZED
        );

        set_auto_categories(Vec::<String>::new());
        assert_eq!(
            guess(Some(&metadata_character("Nova Quill")), "Some Folder"),
            UNCATEGORIZED
        );
    }

    /// An auto entry matches whole tokens only: a GameBanana name is never
    /// glued to a generic suffix, and it never beats a roster name.
    #[test]
    fn auto_categories_match_whole_tokens_and_never_beat_the_roster() {
        let _guard = registry_test_lock();
        set_auto_categories(vec!["Nova Quill".to_string(), "Sunbringer".to_string()]);

        // Whole tokens, however they are separated in the label.
        assert_eq!(guess(None, "Nova Quill Recolour"), "Nova Quill");
        assert_eq!(guess(None, "NovaQuillMod"), "Nova Quill");
        assert_eq!(guess(None, "SunbringerMod"), "Sunbringer");

        // A free-text word that merely starts with the name is not the name.
        assert_eq!(guess(None, "Sunbringers Rejoice"), UNCATEGORIZED);

        // "Robin" is not registered, so a label naming only the roster's
        // characters stays with the roster.
        assert_eq!(guess(None, "Ellen Joe Outfit"), "Ellen Joe");

        set_auto_categories(Vec::<String>::new());
    }

    /// The auto categories are only consulted when no roster name matches the
    /// source at all, so a longer auto name cannot steal a shorter roster match.
    #[test]
    fn a_roster_match_wins_over_a_longer_auto_category() {
        let _guard = registry_test_lock();
        set_auto_categories(vec!["Aria Vale".to_string()]);

        assert_eq!(guess(None, "Aria Vale Mod"), "Aria");

        set_auto_categories(Vec::<String>::new());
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
            Some("Ellen Joe".to_string())
        );
        assert_eq!(
            confident_character(None, "Outfit 01", "Outfit 01", &["Dialyn.ini".to_string()]),
            Some("Dialyn".to_string())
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
            Some("Ellen Joe".to_string())
        );
        assert_eq!(
            confident_character(
                Some(&metadata_character("Velina Airgid")),
                "Some Folder",
                "Some Folder",
                &[]
            ),
            Some("Velina Airgid".to_string())
        );
        assert_eq!(
            guess(None, "SunbringerMod(Eldreda)_Unfinished"),
            "Eldreda Sunbringer"
        );
        assert_eq!(guess(None, "Casual Lindverne"), "Lindverne Sunbringer");
        assert_eq!(guess(None, "Dracaene Racing Girl"), "Dracaene Sunbringer");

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

    /// Signals with only the content sources filled, for the tests below.
    fn content_signals<'a>(
        base: &'a str,
        resource: &'a [String],
        text: &'a [String],
    ) -> ModSignals<'a> {
        ModSignals {
            base_name: base,
            display_name: base,
            name_hints: &[],
            resource_hints: resource,
            text_hints: text,
            content_character: None,
        }
    }

    #[test]
    fn free_text_corroborates_a_character_it_names_twice() {
        let text = vec![
            "; Made for Ellen Joe by a fan".to_string(),
            "; Ellen Joe summer edit".to_string(),
        ];
        let guess = guess_with_signals(None, &content_signals("Outfit 01", &[], &text));

        assert_eq!(guess.name, "Ellen Joe");
        assert_eq!(guess.source, CharacterSource::ContentText);
        assert!(guess.inferred());
    }

    /// A character named once is a hint, not an answer: a stray texture from a
    /// shared pack, or a single credit line, must not move the mod.
    #[test]
    fn a_single_mention_or_resource_never_decides() {
        let text = vec!["; Made for Ellen Joe by a fan".to_string()];
        assert_eq!(
            guess_with_signals(None, &content_signals("Outfit 01", &[], &text)).name,
            UNCATEGORIZED
        );

        let resources = vec!["GracebodyADiffuse".to_string()];
        assert_eq!(
            guess_with_signals(None, &content_signals("Outfit 01", &resources, &[])).name,
            UNCATEGORIZED
        );
    }

    /// A folder name that merely resembles a character (`Orphee Magnuson` for
    /// `Orphie Magnusson`) is never filled in from the mod's contents.
    #[test]
    fn a_mistyped_name_is_not_guessed_from_content() {
        let resources = vec![
            "EllenbodyADiffuse".to_string(),
            "EllenhairBDiffuse".to_string(),
        ];
        let guess = guess_with_signals(None, &content_signals("Orphee Magnuson", &resources, &[]));

        assert_eq!(guess.name, UNCATEGORIZED);
        assert_eq!(guess.source, CharacterSource::None);
    }

    /// The user's own choice is stored with `characterManual` and returned
    /// verbatim, so a rescan never re-derives it.
    #[test]
    fn a_manual_choice_is_never_re_derived() {
        let mut metadata = metadata_character("Nova Quill");
        metadata.character_manual = true;

        let text = vec![
            "; Ellen Joe outfit".to_string(),
            "; Ellen Joe recolour".to_string(),
        ];
        let guess = guess_with_signals(
            Some(&metadata),
            &content_signals("EllenMod", &[], &text),
        );

        assert_eq!(guess.name, "Nova Quill");
        assert_eq!(guess.source, CharacterSource::Manual);
        assert!(!guess.inferred());

        // A manual label that spells a known name keeps the catalog's spelling,
        // so hand-typed casing cannot split a character into two groups.
        let mut short = metadata_character("ellen");
        short.character_manual = true;
        assert_eq!(
            guess_with_signals(Some(&short), &content_signals("Outfit 01", &[], &[])).name,
            "Ellen Joe"
        );
    }

    #[test]
    fn names_a_mod_from_a_resource_file_name() {
        // `GracebodyADiffuse` glues the character to a body word; two of them
        // agreeing is what makes it evidence.
        let resources = vec![
            "GracebodyADiffuse".to_string(),
            "GracehairBDiffuse".to_string(),
        ];
        let guess = guess_with_signals(None, &content_signals("Outfit 01", &resources, &[]));

        assert_eq!(guess.name, "Grace Howard");
        assert_eq!(guess.source, CharacterSource::ResourceName);
        assert!(guess.inferred());
    }

    #[test]
    fn resource_names_win_over_free_text() {
        let resources = vec![
            "GracebodyADiffuse".to_string(),
            "GracehairBDiffuse".to_string(),
        ];
        let text = vec!["; Ellen Joe reference shot".to_string()];
        let guess = guess_with_signals(None, &content_signals("Outfit 01", &resources, &text));

        assert_eq!(guess.name, "Grace Howard");
        assert_eq!(guess.source, CharacterSource::ResourceName);
    }

    #[test]
    fn names_an_auto_registered_gamebanana_category_from_content() {
        let _guard = registry_test_lock();
        set_auto_categories(vec!["Kafka".to_string()]);

        let text = vec![
            "; Kafka, Blade of the End".to_string(),
            "; Kafka recolour".to_string(),
        ];
        let guess = guess_with_signals(None, &content_signals("Outfit 01", &[], &text));

        assert_eq!(guess.name, "Kafka");
        assert_eq!(guess.source, CharacterSource::ContentText);

        // A hash that lands on the GameBanana name resolves it too.
        assert_eq!(fixer_module_character("KafkaBladeOfTheEnd").as_deref(), Some("Kafka"));

        set_auto_categories(Vec::<String>::new());
    }

    #[test]
    fn generic_words_in_content_never_name_a_character() {
        let resources = vec!["bodyA".to_string(), "Face".to_string(), "normal".to_string()];
        let text = vec!["; body, hair, face and suit textures".to_string()];
        let guess = guess_with_signals(None, &content_signals("Outfit 01", &resources, &text));

        assert_eq!(guess.name, UNCATEGORIZED);
        assert_eq!(guess.source, CharacterSource::None);
        assert!(!guess.inferred());
    }

    #[test]
    fn two_equally_long_candidates_in_one_source_are_ambiguous() {
        // `Grace` and `Piper` match at the same length; never a coin flip.
        let text = vec!["; Grace and Piper side by side".to_string()];
        let guess = guess_with_signals(None, &content_signals("Outfit 01", &[], &text));

        assert_eq!(guess.name, UNCATEGORIZED);
        assert_eq!(guess.source, CharacterSource::None);
    }

    #[test]
    fn stronger_evidence_still_wins_over_content() {
        let resources = vec![
            "GracebodyADiffuse".to_string(),
            "GracehairBDiffuse".to_string(),
        ];
        let text = vec!["; Ellen Joe".to_string(), "; Ellen Joe again".to_string()];
        let base = content_signals("Outfit 01", &resources, &text);

        // The sidecar is an explicit label and stays above the hashes.
        let hashed = ModSignals {
            content_character: Some("Ellen Joe"),
            ..base
        };
        assert_eq!(
            guess_with_signals(Some(&metadata_character("Zhu Yuan")), &hashed).name,
            "Zhu Yuan"
        );

        // The fixer-database hash beats both content sources.
        let by_hash = guess_with_signals(None, &hashed);
        assert_eq!(by_hash.name, "Ellen Joe");
        assert_eq!(by_hash.source, CharacterSource::Hash);

        // With no hash, a folder name beats a resource file name.
        let names = vec!["Ellen Joe".to_string()];
        let named = ModSignals {
            name_hints: &names,
            ..base
        };
        let by_name = guess_with_signals(None, &named);
        assert_eq!(by_name.name, "Ellen Joe");
        assert_eq!(by_name.source, CharacterSource::NameHint);

        // And the resource file name beats free text.
        assert_eq!(
            guess_with_signals(None, &base).source,
            CharacterSource::ResourceName
        );
    }

    #[test]
    fn a_resource_name_cannot_override_an_ambiguous_folder() {
        // Both folder names tie, so the weaker resource source must not decide.
        let resources = vec!["GracebodyADiffuse".to_string()];
        let names = vec!["Grace Piper".to_string()];
        let signals = ModSignals {
            name_hints: &names,
            resource_hints: &resources,
            ..content_signals("Outfit 01", &resources, &[])
        };

        assert_eq!(guess_with_signals(None, &signals).name, UNCATEGORIZED);
    }

    #[test]
    fn multi_game_isolation_and_new_aliases() {
        let _guard = registry_test_lock();

        // New ZZZ aliases resolve cleanly while on ZZMI.
        assert_eq!(guess(None, "Lindbern - VK Sweater"), "Lindverne Sunbringer");
        assert_eq!(guess(None, "PheonixMod"), "Phoenix Reffaella");
        assert_eq!(guess(None, "Sanby Casual Outfit"), "Soldier 0 Anby");
        assert_eq!(guess(None, "Silver Anby Swimsuit"), "Soldier 0 Anby");
        assert_eq!(guess(None, "Ellen Custom Animation"), "Ellen Joe");

        // Common English words 1 edit away from a roster name do not block
        // content fallback.
        let resources = vec![
            "GracebodyADiffuse".to_string(),
            "GracehairBDiffuse".to_string(),
        ];
        assert_eq!(
            guess_with_signals(None, &content_signals("Belly Dance Outfit", &resources, &[])).name,
            "Grace Howard"
        );

        // Non-ZZZ profile isolation (`use_roster = false`): ZZZ aliases never
        // match, while glued auto-registered GameBanana categories do.
        assert_eq!(category_character_for_roster("Ellen Joe", false), None);
        set_auto_categories(vec!["Furina".to_string(), "Raiden Shogun".to_string()]);
        let auto = auto_token_index();
        assert!(matches!(
            best_from_for(&[prepare("Trigger Effect").unwrap()], &auto, false),
            None
        ));
        assert!(matches!(
            best_from_for(&[prepare("furinamod").unwrap()], &auto, false),
            Some(Candidate::Name(ref name)) if name == "Furina"
        ));
        assert!(matches!(
            best_from_for(&[prepare("RaidenShogunBodyADiffuse").unwrap()], &auto, false),
            Some(Candidate::Name(ref name)) if name == "Raiden Shogun"
        ));

        set_auto_categories(Vec::<String>::new());
    }
}
