use std::path::{Path, PathBuf};

use crate::ini_parser::parser::{self, IniLine};

/// One `[Resource*]` section that points at a file we can read.
#[derive(Debug, Clone, Default)]
pub struct IniResource {
    pub section: String,
    pub filename: Option<String>,
    pub stride: Option<usize>,
    pub format: Option<String>,
    /// The INI file that declared this resource (or the folder a scanned file
    /// was found in), exactly as the caller passed it. Kept for provenance and
    /// duplicate checks; folder semantics come from [`IniResource::scope_dir`].
    pub base_dir: Option<PathBuf>,
    /// The folder a `filename` is resolved against: the parent of the declaring
    /// INI, or the folder a scanned file was found in. 3DMigoto resolves a
    /// relative `filename` against the folder of the declaring INI, which is
    /// why resolution and every folder-scoped decision (variant ranking, the
    /// "declared by the mod-root INI" tiebreak, and texture scopes) use this
    /// field and not `base_dir`.
    pub resolve_dir: Option<PathBuf>,
}

impl IniResource {
    /// Folder this resource belongs to for ranking and scope decisions: the
    /// declaring INI's folder (or the scanned file's folder), falling back to
    /// the raw `base_dir` for resources built without one.
    pub fn scope_dir(&self) -> Option<&Path> {
        self.resolve_dir.as_deref().or(self.base_dir.as_deref())
    }

    pub fn file_stem(&self) -> String {
        let name = self.filename.as_deref().unwrap_or_default();
        let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
        base.rsplit_once('.')
            .map(|(stem, _)| stem.to_string())
            .unwrap_or_else(|| base.to_string())
    }

    pub fn lower_stem(&self) -> String {
        self.file_stem().to_ascii_lowercase()
    }

    pub fn is_index(&self) -> bool {
        let format = self
            .format
            .as_deref()
            .unwrap_or_default()
            .to_ascii_uppercase();
        let stem = self.lower_stem();

        format.contains("UINT")
            || stem.ends_with("ib")
            || stem.ends_with("index")
            || stem.ends_with("indices")
    }

    /// True when the file name reads as a position buffer. Dumps and hand-edited
    /// mods spell it `…Position` / `…Vertex`, or abbreviate to `LindBunnyPos_Lind`,
    /// `BodyPos2`. A word that merely contains the letters (`purpose`) is not one.
    pub fn is_position(&self) -> bool {
        let stem = self.lower_stem();
        if stem.contains("position") || stem.contains("vertex") {
            return true;
        }

        let bytes = stem.as_bytes();
        let mut from = 0;
        while let Some(at) = stem[from..].find("pos") {
            let index = from + at;
            let next = bytes.get(index + 3).copied();
            if next.is_none()
                || matches!(next, Some(b'_') | Some(b'-') | Some(b'.'))
                || next.is_some_and(|byte| byte.is_ascii_digit())
            {
                return true;
            }
            from = index + 3;
        }

        false
    }

    pub fn is_texcoord(&self) -> bool {
        let stem = self.lower_stem();
        stem.contains("texcoord") || stem.contains("uv") || stem.contains("tex")
    }

    /// Component key shared by sibling buffers: `Component1Position` →
    /// `component1`, `BodyTexcoord` → `body`, and shader-dump tags fall away:
    /// `4faabaac-Component1` → `4faabaac`.
    pub fn part_key(&self) -> String {
        let mut key = self.lower_stem();

        for marker in [
            "position",
            // `LindBunnyPos_Lind` / `LindBunnyPos_Seed` are two variants of one
            // body: sharing a key keeps them from being drawn on top of each
            // other, and lets their texcoord/index siblings match.
            "pos",
            "texcoord",
            "texcoords",
            "blend",
            "vertex",
            "indices",
            "index",
            "ib",
            "buf",
            "dds",
        ] {
            if let Some(position) = key.find(marker) {
                key.truncate(position);
                break;
            }
        }

        // Shader-dump mods tag index buffers `…-Component1`; a mod with
        // `Component1`-prefixed names keeps its key (the tag fills the key).
        if let Some(tag) = key.rfind("component") {
            let tail = key[tag + "component".len()..].trim_matches(|c| c == '_' || c == '-');
            if tag > 0 && !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit()) {
                key.truncate(tag);
            }
        }

        key.trim_matches(|character: char| character == '_' || character == '-' || character == '.')
            .to_string()
    }
}

#[derive(Debug, Clone, Default)]
pub struct ResourceScan {
    pub buffers: Vec<IniResource>,
    pub textures: Vec<IniResource>,
}

/// Collapse type decorations from a resource or component name so related
/// references compare equal: `ResourceAriaKFCTopAIB` → `ariakfctopa` lines up
/// with the `ariakfctop` key of its `AriaKFCTopPosition.buf` sibling.
pub fn component_core(name: &str) -> String {
    let mut core = name.to_ascii_lowercase();

    for prefix in ["textureoverride", "resource"] {
        if let Some(rest) = core.strip_prefix(prefix) {
            if !rest.is_empty() {
                core = rest.to_string();
            }
        }
    }
    core = core
        .trim_start_matches(|c: char| c == '_' || c == '-' || c == '.')
        .to_string();

    for marker in [
        "diffuse",
        "position",
        "texcoords",
        "texcoord",
        "blend",
        "vertex",
        "indices",
        "index",
        "ib",
        "buf",
        "dds",
        "component",
    ] {
        // The marker is a resource suffix (`BodyAIB`, `…-Position`,
        // `…-Component1`). Use the last occurrence: `QingyiBodyAIB` contains
        // `ib` inside `Qingyi` as well, and matching that would reduce both
        // body and hair to `qingy`.
        if let Some(position) = core.rfind(marker) {
            core.truncate(position);
            break;
        }
    }

    // Trailing `componentN` tags: `…-component1`.
    if let Some(tag) = core.rfind("component") {
        if tag > 0 {
            core.truncate(tag);
        }
    }

    let mut core = core
        .trim_matches(|character: char| character == '_' || character == '-' || character == '.');

    // Alias vertex buffers (`ResourceOutfitVB`, `ResourceBellelegsVB`) name
    // the same component as the real position buffer.
    if let Some(stripped) = core.strip_suffix("vb") {
        if !stripped.is_empty() {
            core = stripped.trim_end_matches(|c: char| c == '_' || c == '-' || c == '.');
        }
    }

    core.to_string()
}

/// Loose component identity: `ariakfctop` and `ariakfctopa` (an index
/// buffer's short qualifier) match when one core is a prefix of the other and
/// the remainder is either a short qualifier (`_a`, `0`, `bun`) or a
/// delimiter-separated numeric/slice suffix (`c0975bbf-64986-0` vs `c0975bbf`,
/// `d7f5ad00_15927_0` vs `d7f5ad00`).
pub fn cores_match(a: &str, b: &str) -> bool {
    if a == b || a.is_empty() || b.is_empty() {
        return a == b;
    }

    let (long, short) = if a.len() >= b.len() { (a, b) } else { (b, a) };
    if !long.starts_with(short) {
        return false;
    }
    let tail = &long[short.len()..];
    if tail.len() <= 3 {
        return true;
    }

    // Hash-prefixed dumps and MergedSkeleton exports append index counts and
    // first-index offsets (`c0975bbf-64986-0`, `d7f5ad00_15927_0`). Match those
    // as slices of the same component while still keeping distinct named parts
    // (`hair` vs `hairbunlong`, `body` vs `body_cape`) separate.
    let Some(rest) = tail
        .strip_prefix('-')
        .or_else(|| tail.strip_prefix('_'))
        .or_else(|| tail.strip_prefix('.'))
    else {
        return false;
    };

    !rest.is_empty()
        && rest
            .split(['-', '_', '.'])
            .all(|seg| {
                !seg.is_empty()
                    && (seg.bytes().all(|b| b.is_ascii_digit())
                        || (seg.len() == 1 && seg.bytes().all(|b| b.is_ascii_alphabetic())))
            })
}

/// Collect the resource files of an already-decoded INI, so callers that also
/// need the command lines (toggle evaluation) only read the file once.
///
/// `base_dir` is the INI file as the caller knows it. Resolution and
/// folder-scoped decisions use its parent (`resolve_dir`); `base_dir` itself
/// keeps that caller spelling for provenance and duplicate checks.
pub fn scan_lines(lines: &[IniLine], base_dir: Option<&Path>) -> ResourceScan {
    let mut scan = ResourceScan::default();
    let base_dir = base_dir.map(Path::to_path_buf);
    let resolve_dir = base_dir
        .as_deref()
        .and_then(Path::parent)
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(Path::to_path_buf);

    for section in parser::sections(lines) {
        if !section.name.to_ascii_lowercase().starts_with("resource") {
            continue;
        }

        let mut resource = IniResource {
            section: section.name.clone(),
            base_dir: base_dir.clone(),
            resolve_dir: resolve_dir.clone(),
            ..IniResource::default()
        };

        for (key, value) in parser::section_settings(lines, &section) {
            match key.to_ascii_lowercase().as_str() {
                "filename" => resource.filename = Some(value),
                "stride" => resource.stride = value.trim().parse::<usize>().ok(),
                "format" => resource.format = Some(value),
                _ => {}
            }
        }

        let Some(filename) = resource.filename.as_deref() else {
            continue;
        };
        let lower = filename.to_ascii_lowercase();

        if lower.ends_with(".dds") || lower.ends_with(".png") {
            scan.textures.push(resource);
        } else if lower.ends_with(".ib") {
            // Index buffers can ship bare (`.ib`) instead of inside a `.buf`.
            scan.buffers.push(resource);
        } else if lower.ends_with(".buf") {
            scan.buffers.push(resource);
        }
    }

    scan
}

/// Fallback when no INI describes the buffers: classify `.buf`/`.dds` files by
/// name straight from the mod folder.
pub fn scan_folder(root: &Path) -> ResourceScan {
    let mut scan = ResourceScan::default();
    let mut visited = 0usize;

    fn walk(dir: &Path, depth: usize, visited: &mut usize, scan: &mut ResourceScan) {
        if depth > 4 || *visited > 2000 {
            return;
        }

        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };

        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|entry| entry.file_name());

        for entry in entries {
            *visited += 1;
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }

            let Ok(file_type) = entry.file_type() else {
                continue;
            };

            if file_type.is_dir() {
                walk(&entry.path(), depth + 1, visited, scan);
                continue;
            }
            if !file_type.is_file() {
                continue;
            }

            let lower = name.to_ascii_lowercase();
            if !lower.ends_with(".buf") && !lower.ends_with(".ib") && !lower.ends_with(".dds") {
                continue;
            }

            let resource = IniResource {
                section: "filesystem".to_string(),
                filename: Some(name),
                stride: None,
                format: None,
                base_dir: Some(dir.to_path_buf()),
                resolve_dir: Some(dir.to_path_buf()),
            };

            if lower.ends_with(".buf") || lower.ends_with(".ib") {
                scan.buffers.push(resource);
            } else {
                scan.textures.push(resource);
            }
        }
    }

    walk(root, 0, &mut visited, &mut scan);
    scan
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resource(filename: &str, format: Option<&str>) -> IniResource {
        IniResource {
            filename: Some(filename.to_string()),
            format: format.map(str::to_string),
            ..IniResource::default()
        }
    }

    #[test]
    fn classifies_buffers() {
        assert!(resource("Component1Position.buf", None).is_position());
        assert!(resource("Component1Texcoord.buf", None).is_texcoord());
        assert!(resource("Component1IB.buf", None).is_index());
        assert!(resource("ib.buf", Some("DXGI_FORMAT_R16_UINT")).is_index());
        assert!(!resource("Component1Position.buf", None).is_index());
    }

    /// Exporters abbreviate: `LindBunnyPos_Lind.buf` and
    /// `SunbringerHornsPos.buf` are position buffers even though the word
    /// "position" never appears (`Lindverne Bunny`, `Sunbringer Race Queen`,
    /// which the preview used to report no part for).
    #[test]
    fn recognises_abbreviated_position_buffer_names() {
        assert!(resource("BodyPosition.buf", None).is_position());
        assert!(resource("MeshVertex.buf", None).is_position());
        assert!(resource("LindBunnyPos_Lind.buf", None).is_position());
        assert!(resource("SunbringerHornsPos.buf", None).is_position());
        assert!(resource("BodyPos2.buf", None).is_position());
        // A word that merely carries the letters is not one.
        assert!(!resource("purpose.buf", None).is_position());
        assert!(!resource("compose.buf", None).is_position());
        assert!(!resource("BodyBlend.buf", None).is_position());
        assert!(!resource("Component1Texcoord.buf", None).is_position());
    }

    #[test]
    fn derives_shared_part_keys() {
        assert_eq!(
            resource("Component1Position.buf", None).part_key(),
            "component1"
        );
        assert_eq!(resource("Body_Texcoord.buf", None).part_key(), "body");
        assert_eq!(resource("Hair_Texcoord.buf", None).part_key(), "hair");
    }

    #[test]
    fn folder_scan_never_treats_index_buffers_as_textures() {
        let dir = std::env::temp_dir().join(format!("zzmm-scan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        for name in ["body.ib", "body.buf", "body.dds"] {
            std::fs::write(dir.join(name), b"x").expect("write");
        }

        let scan = scan_folder(&dir);
        assert_eq!(scan.buffers.len(), 2);
        assert_eq!(scan.textures.len(), 1);
        assert_eq!(scan.textures[0].filename.as_deref(), Some("body.dds"));
        // A scanned file resolves against the folder it was found in, which is
        // also the value the historical `base_dir` consumers expect.
        assert_eq!(scan.textures[0].base_dir.as_deref(), Some(dir.as_path()));
        assert_eq!(scan.textures[0].resolve_dir.as_deref(), Some(dir.as_path()));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn scan_lines_keeps_the_ini_path_and_exposes_its_folder() {
        // `base_dir` must keep the caller's INI file path: ranking and texture
        // scope comparisons read that exact value. Resolution uses the parent
        // directory in `resolve_dir` instead, so a `filename` lands in the
        // folder that declared it.
        let lines = parser::split_lines(
            "[ResourceBodyPosition]\r\nfilename = Body.buf\r\nstride = 40\r\n",
        );
        let scan = scan_lines(
            &lines,
            Some(Path::new("/mods/Mod/body/body.ini")),
        );

        assert_eq!(scan.buffers.len(), 1);
        let resource = &scan.buffers[0];
        assert_eq!(
            resource.base_dir.as_deref(),
            Some(Path::new("/mods/Mod/body/body.ini"))
        );
        assert_eq!(
            resource.resolve_dir.as_deref(),
            Some(Path::new("/mods/Mod/body"))
        );
    }

    #[test]
    fn scope_dir_prefers_the_resolving_folder_and_falls_back() {
        // Folder-scoped decisions read `scope_dir`: the folder a `filename`
        // resolves against when the resource has one, otherwise the raw
        // `base_dir` a hand-built resource carries.
        let declaring_ini = Path::new("/mods/Mod/body/body.ini");
        let folder = Path::new("/mods/Mod/body");
        let resource = IniResource {
            base_dir: Some(declaring_ini.to_path_buf()),
            resolve_dir: Some(folder.to_path_buf()),
            ..IniResource::default()
        };
        assert_eq!(resource.scope_dir(), Some(folder));

        let legacy = IniResource {
            base_dir: Some(folder.to_path_buf()),
            ..IniResource::default()
        };
        assert_eq!(legacy.scope_dir(), Some(folder));
    }

    #[test]
    fn matches_component_cores() {
        assert_eq!(component_core("ResourceAriaKFCTopAIB"), "ariakfctopa");
        assert_eq!(component_core("ariakfctop"), "ariakfctop");
        assert!(cores_match("ariakfctop", "ariakfctopa"));
        assert!(cores_match("body", "body"));
        // `Qingyi` contains `ib`; the suffix marker must be taken from the end.
        assert_eq!(component_core("ResourceQingyiBodyAIB"), "qingyibodya");
        assert_eq!(component_core("ResourceQingyiHairAIB"), "qingyihaira");
        assert!(!cores_match(
            &component_core("ResourceQingyiBodyAIB"),
            &component_core("ResourceQingyiHairAIB")
        ));
        // Longer remainders are separate components.
        assert!(!cores_match("ari", "ariakfctop"));
        assert!(!cores_match("hair", "hairbunlong"));
    }
}
