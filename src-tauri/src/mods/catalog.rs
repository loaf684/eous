//! The one category vocabulary the app offers where a character is chosen.
//!
//! A mod's character is always a name out of this catalog: the bundled roster
//! of the active game (Zenless only — another profile's vocabulary is the
//! GameBanana categories the daily sync saw), plus the two non-character targets
//! and the catch-all bucket. The UI lists exactly these entries, which is what
//! keeps a manual choice and automatic detection using one spelling.

use serde::Serialize;

use crate::mods::characters;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CategoryKind {
    /// A roster character, or a GameBanana category the roster does not name.
    Character,
    /// `UI` / `Bangboo Skins`: targets that are not characters.
    Category,
    /// The catch-all bucket an unresolved mod falls into.
    System,
}

/// One selectable category, in display order.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryEntry {
    pub name: String,
    pub kind: CategoryKind,
    /// True when the name comes from the GameBanana sync rather than the
    /// bundled roster. Diagnostic: both are characters.
    pub auto: bool,
}

/// Where a category sorts: characters first, then `UI`, then `Bangboo Skins`,
/// then `Uncategorized` absolute last. Mirrors the sidebar's own order.
pub fn display_rank(name: &str) -> u8 {
    if name.eq_ignore_ascii_case(characters::UI_CATEGORY) {
        1
    } else if name.eq_ignore_ascii_case(characters::BANGBOO_CATEGORY)
        || name.eq_ignore_ascii_case("Bangboo")
    {
        2
    } else if name.eq_ignore_ascii_case(characters::UNCATEGORIZED) {
        3
    } else {
        0
    }
}

/// Every category the UI can offer, in display order, without duplicates.
pub fn entries() -> Vec<CategoryEntry> {
    let auto_names = characters::auto_category_names();
    let auto_keys: std::collections::HashSet<String> = auto_names
        .iter()
        .map(|name| name.trim().to_lowercase())
        .collect();

    let mut entries: Vec<CategoryEntry> = characters::roster_names()
        .map(|name| CategoryEntry {
            name: name.to_string(),
            kind: CategoryKind::Character,
            auto: auto_keys.contains(&name.to_lowercase()),
        })
        .collect();

    let roster_keys: std::collections::HashSet<String> = entries
        .iter()
        .map(|entry| entry.name.to_lowercase())
        .collect();

    for name in auto_names {
        let name = name.trim();
        if name.is_empty() || roster_keys.contains(&name.to_lowercase()) {
            continue;
        }

        entries.push(CategoryEntry {
            name: name.to_string(),
            kind: CategoryKind::Character,
            auto: true,
        });
    }

    entries.push(CategoryEntry {
        name: characters::UI_CATEGORY.to_string(),
        kind: CategoryKind::Category,
        auto: false,
    });
    // `Bangboo Skins` is Zenless's own root row; another game's non-character
    // rows (Genshin's `Objects`, `Gadget`, ...) arrive as ordinary categories
    // under GameBanana's names rather than as a target of their own.
    if characters::roster_applies() {
        entries.push(CategoryEntry {
            name: characters::BANGBOO_CATEGORY.to_string(),
            kind: CategoryKind::Category,
            auto: false,
        });
    }
    entries.push(CategoryEntry {
        name: characters::UNCATEGORIZED.to_string(),
        kind: CategoryKind::System,
        auto: false,
    });

    entries.sort_by(|a, b| {
        display_rank(&a.name)
            .cmp(&display_rank(&b.name))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_roster_and_trailing_categories_in_order() {
        let names: Vec<String> = entries().into_iter().map(|entry| entry.name).collect();

        assert!(names.contains(&"Ellen Joe".to_string()));
        assert_eq!(
            &names[names.len() - 3..],
            &["UI".to_string(), "Bangboo Skins".to_string(), "Uncategorized".to_string()]
        );

        let ellen = names.iter().position(|name| name == "Ellen Joe").unwrap();
        let ui = names.iter().position(|name| name == "UI").unwrap();
        assert!(ellen < ui);
    }

    #[test]
    fn has_no_duplicate_entries() {
        let mut names: Vec<String> = entries()
            .into_iter()
            .map(|entry| entry.name.to_lowercase())
            .collect();
        let before = names.len();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), before);
    }
}
