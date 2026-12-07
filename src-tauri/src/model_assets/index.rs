//! The synced `hash.json` indexes, read as one lookup table.
//!
//! A 3DMigoto mod's `hash =` is the hash of the buffer or texture it replaces,
//! and the community index records exactly those hashes per component: `ib`,
//! `position_vb`, `blend_vb`, `texcoord_vb` and the four texture slots. So a
//! preview part that binds no colour map can still be identified — by the index
//! buffer it draws with, or the vertex buffer beside it — and painted with the
//! sheet the game itself uses for that component.
//!
//! The naming of those sheets is derived (`<Entity><Component><Class><Slot>.dds`)
//! and then *checked against the synced file tree*, so a name the repository
//! does not actually contain is never requested.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

/// One component of one entity, as the upstream `hash.json` describes it.
#[derive(Debug, Clone)]
pub struct Component {
    /// Repository directory the index lives in (`PlayerCharacterData/Yidhari`).
    pub dir: String,
    /// Entity folder name (`Yidhari`).
    pub entity: String,
    /// Component name (`Body`, `Hair`, `Face`, …).
    pub name: String,
    /// Object classifications (`["A"]`, `["A", "B"]`, …), in the order the
    /// index lists them.
    pub classes: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct RawComponent {
    component_name: String,
    #[serde(default)]
    ib: String,
    #[serde(default)]
    position_vb: String,
    #[serde(default)]
    blend_vb: String,
    #[serde(default)]
    texcoord_vb: String,
    #[serde(default)]
    object_classifications: Vec<String>,
    #[serde(default)]
    texture_hashes: Vec<Vec<Vec<String>>>,
}

#[derive(Default)]
pub struct AssetIndex {
    components: Vec<Component>,
    /// Any buffer or texture hash the index knows → component.
    by_hash: HashMap<String, usize>,
    /// Repository-relative paths present in the synced file tree.
    tree: HashSet<String>,
    root: PathBuf,
}

impl AssetIndex {
    /// Read every `hash.json` under `root` (the synced asset folder).
    pub fn load(root: &Path) -> Self {
        let mut index = AssetIndex {
            root: root.to_path_buf(),
            tree: read_tree(root),
            ..AssetIndex::default()
        };

        for file in hash_files(root) {
            let Some(dir) = file.parent().and_then(|parent| parent.strip_prefix(root).ok()) else {
                continue;
            };
            let dir = dir.to_string_lossy().replace('\\', "/");
            let Some(entity) = dir.rsplit('/').next().map(str::to_string) else {
                continue;
            };
            let Ok(raw) = fs::read_to_string(&file) else {
                continue;
            };
            let Ok(entries) = serde_json::from_str::<Vec<RawComponent>>(&raw) else {
                continue;
            };

            for entry in entries {
                let mut hashes: Vec<String> = [&entry.ib, &entry.position_vb, &entry.blend_vb, &entry.texcoord_vb]
                    .into_iter()
                    .map(|hash| hash.trim().to_ascii_lowercase())
                    .filter(|hash| !hash.is_empty())
                    .collect();
                // Every texture hash belongs to this component: a mod's
                // `hash =` for one of those sheets identifies it just as the
                // buffer hashes do.
                for object in &entry.texture_hashes {
                    for slot in object {
                        if let Some(hash) = slot.get(2) {
                            let hash = hash.trim().to_ascii_lowercase();
                            if !hash.is_empty() {
                                hashes.push(hash);
                            }
                        }
                    }
                }

                let position = index.components.len();
                index.components.push(Component {
                    dir: dir.clone(),
                    entity: entity.clone(),
                    name: entry.component_name.trim().to_string(),
                    classes: entry.object_classifications,
                });
                for hash in hashes {
                    index.by_hash.entry(hash).or_insert(position);
                }
            }
        }

        index
    }

    pub fn is_empty(&self) -> bool {
        self.components.is_empty()
    }

    /// The component any of these hashes belongs to.
    pub fn resolve(&self, hashes: &[String]) -> Option<&Component> {
        hashes
            .iter()
            .filter_map(|hash| self.by_hash.get(&hash.to_ascii_lowercase()))
            .next()
            .map(|position| &self.components[*position])
    }

    /// Repository-relative path of this component's diffuse sheet, when the
    /// synced tree contains it. Tries every classification the index lists, so
    /// a two-object component (`HairA`/`HairB`) resolves to the one that exists.
    pub fn diffuse_sheet(&self, component: &Component) -> Option<String> {
        let mut candidates: Vec<String> = Vec::new();
        for class in &component.classes {
            if !class.trim().is_empty() {
                candidates.push(format!("{}{}{}Diffuse.dds", component.entity, component.name, class));
            }
        }
        candidates.push(format!("{}{}Diffuse.dds", component.entity, component.name));

        for candidate in candidates {
            let path = format!("{}/{candidate}", component.dir);
            // The name is built, not read: only hand back a path the repository
            // actually ships.
            if self.tree.contains(&path) {
                return Some(path);
            }
        }
        None
    }

    /// Local path of a synced file.
    pub fn local_path(&self, relative: &str) -> PathBuf {
        self.root.join(relative)
    }
}

fn read_tree(root: &Path) -> HashSet<String> {
    fs::read_to_string(root.join("tree.json"))
        .ok()
        .and_then(|raw| serde_json::from_str::<Vec<String>>(&raw).ok())
        .map(|paths| paths.into_iter().collect())
        .unwrap_or_default()
}

/// Every `hash.json` in the synced copy.
fn hash_files(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
            } else if path.file_name().is_some_and(|name| name == "hash.json") {
                found.push(path);
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::AssetIndex;

    #[test]
    fn hashes_resolve_a_component_and_its_sheet() {
        let component = r#"[
            {
                "component_name": "Body",
                "ib": "12251f42",
                "position_vb": "74f07fc5",
                "blend_vb": "eff05950",
                "texcoord_vb": "2abc67fb",
                "object_classifications": ["A"],
                "texture_hashes": [[["Diffuse", ".dds", "ca51f269"], ["NormalMap", ".dds", "ebac056e"]]]
            },
            {
                "component_name": "Hair",
                "ib": "2022936e",
                "object_classifications": ["A", "B"],
                "texture_hashes": [[["Diffuse", ".dds", "d0587bc2"]], [["Diffuse", ".dds", "d0587bc2"]]]
            }
        ]"#;

        let root = std::env::temp_dir().join(format!("zzmm-assets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("PlayerCharacterData/Yidhari");
        std::fs::create_dir_all(&dir).expect("asset dir");
        std::fs::write(dir.join("hash.json"), component).expect("index");
        std::fs::write(
            root.join("tree.json"),
            r#"["PlayerCharacterData/Yidhari/YidhariBodyADiffuse.dds","PlayerCharacterData/Yidhari/YidhariHairADiffuse.dds"]"#,
        )
        .expect("tree");

        let index = AssetIndex::load(&root);
        assert!(!index.is_empty());

        // The hashes a mod's `hash =` lines carry are what identifies it: the
        // index buffer (Body), the blend buffer, and a texture hash.
        let body = index
            .resolve(&["12251f42".to_string()])
            .expect("index buffer resolves");
        assert_eq!(body.name, "Body");
        assert_eq!(
            index.diffuse_sheet(body).as_deref(),
            Some("PlayerCharacterData/Yidhari/YidhariBodyADiffuse.dds")
        );
        assert_eq!(index.resolve(&["eff05950".to_string()]).map(|c| c.name.as_str()), Some("Body"));
        assert_eq!(index.resolve(&["ca51f269".to_string()]).map(|c| c.name.as_str()), Some("Body"));

        // A two-object component takes the classification the tree has.
        let hair = index.resolve(&["2022936e".to_string()]).expect("hair");
        assert_eq!(hair.name, "Hair");
        assert_eq!(
            index.diffuse_sheet(hair).as_deref(),
            Some("PlayerCharacterData/Yidhari/YidhariHairADiffuse.dds")
        );

        // An unknown hash stays unresolved, and a sheet the tree lacks is not
        // handed out even though its name can be built.
        assert!(index.resolve(&["deadbeef".to_string()]).is_none());
        let _ = std::fs::remove_dir_all(&root);
    }
}