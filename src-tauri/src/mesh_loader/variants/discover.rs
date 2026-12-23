use super::*;

/// True when a `[Key*]` section binds a mouse button (`LBUTTON`, `RBUTTON`,
/// `MBUTTON`, `VK_LBUTTON`, …) used for dragging/clicking 2D overlay panels,
/// rather than a keyboard mod toggle.
pub(super) fn is_mouse_button_key_section(lines: &[IniLine], section: &parser::SectionSpan) -> bool {
    for index in section.header + 1..section.end {
        let Some((lhs, rhs)) = split_assignment(strip_comment(&lines[index].text)) else {
            continue;
        };
        if !lhs.trim().eq_ignore_ascii_case("key") {
            continue;
        }
        let upper = rhs.trim().to_ascii_uppercase();
        if upper.split_whitespace().any(|tok| {
            matches!(
                tok,
                "LBUTTON"
                    | "RBUTTON"
                    | "MBUTTON"
                    | "VK_LBUTTON"
                    | "VK_RBUTTON"
                    | "VK_MBUTTON"
                    | "XBUTTON1"
                    | "XBUTTON2"
                    | "VK_XBUTTON1"
                    | "VK_XBUTTON2"
            )
        }) {
            return true;
        }
    }
    false
}

/// Variables a `[Key*]` section binds to a key: the `$name = ...` option list
/// written inside the section (or any assignment 3DMigoto key types use).
/// Mouse-capture keys (`LBUTTON` etc. for 2D UI panels) are excluded.
pub fn key_toggle_variables(lines: &[IniLine]) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for section in parser::sections(lines) {
        if !section.name.to_ascii_lowercase().starts_with("key") {
            continue;
        }
        if is_mouse_button_key_section(lines, &section) {
            continue;
        }
        for index in section.header + 1..section.end {
            let Some((lhs, _)) = split_assignment(&lines[index].text) else {
                continue;
            };
            if !lhs.trim().starts_with('$') {
                continue;
            }
            let variable = normalize_var_name(lhs);
            if !variable.is_empty() {
                names.insert(variable);
            }
        }
    }
    names
}

/// Variables a mod's own slot menu drives, which no `[Key*]` section mentions:
/// an assignment whose right-hand side reads the variable it assigns
/// (`$jacket = 1 - $jacket`, `$page = $page + 1`).
///
/// `[Present]` is deliberately skipped here: per-frame animation timers and
/// fade counters (`$fade = $fade + 1`, `$minimizeAnim = $minimizeAnim + 1`,
/// `$clickAge = $clickAge + 1`) live in `[Present]`, whereas actual menu click
/// handlers live in `[CommandList*]` sections (`CommandListClick`,
/// `CommandListClickedSlot`).
pub fn self_toggled_variables(lines: &[IniLine]) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let mut timers = BTreeSet::new();
    for section in parser::sections(lines) {
        if section.name.eq_ignore_ascii_case("present") {
            continue;
        }
        for index in section.header + 1..section.end {
            let text = strip_comment(&lines[index].text);
            let Some((lhs, rhs)) = split_assignment(text) else {
                continue;
            };
            // `[Constants]` writes `global persist $var = ...` under any number
            // of leading keywords; the tail after the last `$` / `\` is the name.
            if !lhs.contains('$') {
                continue;
            }
            let variable = normalize_var_name(lhs);
            if variable.is_empty() {
                continue;
            }
            if reads_variable(rhs, &variable) {
                // Continuous animation/dissolve timers integrate frame time
                // (`$t = $t + $dt * 2.15`, `$t = $t + $dt / 0.34`), even if
                // another branch flips them with `$t = 1 - $t` on reversal.
                if rhs.contains('*') || rhs.contains('/') {
                    timers.insert(variable);
                } else {
                    names.insert(variable);
                }
            }
        }
    }
    names.retain(|var| !timers.contains(var));
    names
}

/// Variables the user's own keys flip: every non-mouse `[Key*]` section, plus
/// every command list those keys `run` (transitively), across one or more INIs.
/// Pure UI-menu state (`$q588` open/close, `$q590` animation timer) that only
/// sits in menu/present logic and never gates a mesh/texture binding is
/// excluded by the caller's condition-variable filter; here we also skip
/// menu-open/cursor keys (`Key602` `/` menu toggle when `Key601`/`Key603`
/// mouse buttons drive the actual outfit toggles in `[CommandList603]`).
#[cfg(test)]
pub fn key_run_variables(lines: &[IniLine]) -> BTreeSet<String> {
    key_run_variables_many(std::slice::from_ref(&lines))
}

pub fn key_run_variables_many(files: &[&[IniLine]]) -> BTreeSet<String> {
    let mut sections: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut key_roots: Vec<String> = Vec::new();
    for lines in files {
        for section in parser::sections(lines) {
            let lower = section.name.to_ascii_lowercase();
            let is_key = lower.starts_with("key");
            if is_key && is_mouse_button_key_section(lines, &section) {
                continue;
            }
            let settings: Vec<String> = (section.header + 1..section.end)
                .map(|index| strip_comment(&lines[index].text).to_string())
                .filter(|text| !text.is_empty())
                .collect();
            sections.entry(lower.clone()).or_default().extend(settings);
            if is_key {
                key_roots.push(lower);
            }
        }
    }

    let mut pending: Vec<String> = key_roots;
    let mut visited: HashSet<String> = HashSet::new();
    let mut names: BTreeSet<String> = BTreeSet::new();

    while let Some(section) = pending.pop() {
        if !visited.insert(section.clone()) {
            continue;
        }
        let Some(settings) = sections.get(&section) else {
            continue;
        };

        for text in settings {
            let (word, rest) = split_word(text);
            if word.eq_ignore_ascii_case("run") {
                let rest = rest.trim_start_matches(|c: char| c == '=' || c.is_whitespace());
                if let Some(target) = command_list_name(rest) {
                    pending.push(target.to_ascii_lowercase());
                }
                continue;
            }

            let Some((lhs, rhs)) = split_assignment(text) else {
                continue;
            };
            // Only a write with a value flips anything; `$x` alone just reads.
            if rhs.trim().is_empty() || !lhs.contains('$') {
                continue;
            }

            let variable = normalize_var_name(lhs);
            if !variable.is_empty() {
                names.insert(variable);
            }
        }
    }

    names
}

/// Cross-INI persisted variables whose value is toggled via arithmetic/step
/// expression in a non-`[Present]` command list (`$q546 = $q546 + $q564` in a
/// mouse-click handler), where `q.ini` can declare `global persist $q546` and
/// `n.ini` can toggle it inside `[CommandList603]`.
pub fn persist_toggled_variables_many(files: &[&[IniLine]]) -> BTreeSet<String> {
    let mut persisted = BTreeSet::new();
    for lines in files {
        for section in parser::sections(lines) {
            if !section.name.eq_ignore_ascii_case("constants") {
                continue;
            }
            for index in section.header + 1..section.end {
                let text = strip_comment(&lines[index].text);
                let Some((variable, _)) = parse_constant_declaration(text) else {
                    continue;
                };
                if text
                    .to_ascii_lowercase()
                    .split_whitespace()
                    .any(|tok| tok == "persist")
                {
                    persisted.insert(variable);
                }
            }
        }
    }
    if persisted.is_empty() {
        return BTreeSet::new();
    }

    let mut assigned = BTreeSet::new();
    for lines in files {
        for section in parser::sections(lines) {
            let lower = section.name.to_ascii_lowercase();
            if lower == "constants" || lower == "present" {
                continue;
            }
            for index in section.header + 1..section.end {
                let text = strip_comment(&lines[index].text);
                let Some((lhs, rhs)) = split_assignment(text) else {
                    continue;
                };
                if rhs.trim().is_empty() || !lhs.contains('$') {
                    continue;
                }
                let variable = normalize_var_name(lhs);
                if persisted.contains(&variable) && reads_variable(rhs, &variable) {
                    assigned.insert(variable);
                }
            }
        }
    }
    assigned
}

/// True when `expression` reads `$name` (with or without a `\namespace\` prefix)
/// as a whole variable rather than as the prefix of a longer one (`$page` must
/// not match `$pagecount`).
pub(super) fn reads_variable(expression: &str, name: &str) -> bool {
    tokenize(expression)
        .into_iter()
        .any(|token| matches!(token, Token::Var(var) if var == name))
}

/// Variable names used as operands inside `if` / `elif` / `else if`
/// conditions. Only these can gate a binding, so only these can change what
/// the preview draws.
pub fn condition_variables(lines: &[IniLine]) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for section in parser::sections(lines) {
        for index in section.header + 1..section.end {
            let text = strip_comment(&lines[index].text);
            if text.is_empty() {
                continue;
            }
            let (word, rest) = split_word(text);
            match word.to_ascii_lowercase().as_str() {
                "if" | "elif" => collect_condition_vars(rest, &mut names),
                "else" => {
                    let condition = rest.trim_start_matches(|c: char| c == '=' || c.is_whitespace());
                    if let Some(condition) = condition.strip_prefix("if") {
                        collect_condition_vars(condition, &mut names);
                    }
                }
                _ => {}
            }
        }
    }
    names
}

pub(super) fn collect_condition_vars(expr: &str, out: &mut BTreeSet<String>) {
    for token in tokenize(expr) {
        if let Token::Var(name) = token {
            if !name.is_empty() {
                out.insert(name);
            }
        }
    }
}

/// Numeric literal values observed for one variable: `$name = <n>` assignments
/// (in `[Constants]`, `[Key*]` option lists, `[Present]`, ...) and
/// `$name == <n>` / `$name != <n>` comparisons in `if` conditions. Values are
/// normalized (`1.0` → `1`) and sorted, so the same constant written two ways
/// collapses to one option.
pub fn candidate_values(lines: &[IniLine], name: &str) -> BTreeSet<String> {
    let mut values = BTreeSet::new();
    let mut self_stepped = false;
    let mut strict_max: Option<i64> = None;

    for section in parser::sections(lines) {
        let in_present = section.name.eq_ignore_ascii_case("present");
        for index in section.header + 1..section.end {
            let text = strip_comment(&lines[index].text);
            if text.is_empty() {
                continue;
            }
            let (word, rest) = split_word(text);
            match word.to_ascii_lowercase().as_str() {
                "if" | "elif" => {
                    collect_compared_values(rest, name, &mut values);
                    if let Some(max) = strict_upper_bound(rest, name) {
                        strict_max = Some(strict_max.map_or(max, |prev| prev.max(max)));
                    }
                }
                "else" => {
                    let condition = rest.trim_start_matches(|c: char| c == '=' || c.is_whitespace());
                    if let Some(condition) = condition.strip_prefix("if") {
                        collect_compared_values(condition, name, &mut values);
                        if let Some(max) = strict_upper_bound(condition, name) {
                            strict_max = Some(strict_max.map_or(max, |prev| prev.max(max)));
                        }
                    }
                }
                _ => {
                    let Some((lhs, value)) = split_assignment(text) else {
                        continue;
                    };
                    let lhs = lhs.trim();
                    // `[Constants]` writes `global persist $var = n`; every
                    // other section writes the bare `$var = n`.
                    if !lhs.contains('$') {
                        continue;
                    }
                    let variable = normalize_var_name(lhs);
                    if variable == name {
                        if !in_present
                            && reads_variable(value, name)
                            && (value.contains('+') || value.contains('-'))
                            && !value.contains('*')
                            && !value.to_ascii_lowercase().contains("time")
                        {
                            self_stepped = true;
                        }
                        // `[Key*]` option lists write `$var = 0, 1, 2`; a
                        // single assignment writes just the one value.
                        for part in value.split(',') {
                            if let Some(number) = normalize_number(part) {
                                values.insert(number);
                            }
                        }
                    }
                }
            }
        }
    }

    // Cyclic integer menus (`$q546 = $q546 + $step; if $q546 > 2: $q546 = 0`)
    // may only compare the middle option (`1`) on a `[Present]` mirror target,
    // leaving `values` with only `{0, 2}`. Fill the discrete `0..=max` cycle.
    if self_stepped {
        if let Some(max) = strict_max.filter(|&m| (2..=16).contains(&m)) {
            let max_s = max.to_string();
            if values.contains("0") && values.contains(&max_s) {
                for step in 1..max {
                    values.insert(step.to_string());
                }
            }
        }
    }
    values
}

fn strict_upper_bound(expr: &str, name: &str) -> Option<i64> {
    let tokens = tokenize(expr);
    for window in tokens.windows(3) {
        if let [Token::Var(variable), Token::Op(op), Token::Number(number)] = window {
            if variable == name
                && op == ">"
                && number.fract() == 0.0
                && *number >= 2.0
                && *number <= 16.0
            {
                return Some(*number as i64);
            }
        }
    }
    None
}

pub(super) fn collect_compared_values(expr: &str, name: &str, out: &mut BTreeSet<String>) {
    let tokens = tokenize(expr);
    for window in tokens.windows(3) {
        if let [Token::Var(variable), Token::Op(op), Token::Number(number)] = window {
            if variable == name && matches!(op.as_str(), "==" | "!=" | ">=" | "<=" | ">" | "<") {
                out.insert(format_number(*number));
            }
        }
    }
}

/// Harvest human-readable toggle labels written in comment headers directly
/// above click-handler or `[Key*]` blocks — e.g. `k/1.ini`'s
/// `; Row 1: alt 5 - panties variant` right above `$\lindverne_lunabelle\swapkey0`.
pub fn comment_toggle_labels(lines: &[IniLine]) -> HashMap<String, String> {
    let mut labels = HashMap::new();
    let mut pending_label: Option<(usize, String)> = None;

    for (idx, line) in lines.iter().enumerate() {
        let trimmed = line.text.trim();
        if trimmed.is_empty() {
            pending_label = None;
            continue;
        }
        if let Some(body) = trimmed.strip_prefix(';').or_else(|| trimmed.strip_prefix('#')) {
            let body = body.trim();
            // Match `; Row 1: alt 5 - panties variant` or `; alt 5 - skirt`
            if let Some((_, desc)) = body.rsplit_once(" - ") {
                let desc = desc.trim();
                if !desc.is_empty() && desc.len() <= 40 && !desc.contains('=') && !desc.contains('$') {
                    pending_label = Some((idx, title_case_label(desc)));
                }
            }
            continue;
        }

        if let Some((comment_idx, ref label)) = pending_label {
            if idx.saturating_sub(comment_idx) > 8 {
                pending_label = None;
                continue;
            }
            let code = strip_comment(trimmed).trim();
            let lower = code.to_ascii_lowercase();
            if lower.starts_with("if ")
                || lower.starts_with("elif ")
                || lower.starts_with("else")
                || lower.starts_with("endif")
            {
                continue;
            }
            if let Some((lhs, rhs)) = split_assignment(code) {
                let lhs = lhs.trim();
                if lhs.starts_with('$') && !rhs.trim().is_empty() {
                    let var = normalize_var_name(lhs);
                    if !var.is_empty() && !var.starts_with("rowstate") && var != "cy" {
                        labels.entry(var).or_insert_with(|| label.clone());
                        pending_label = None;
                    }
                }
            }
        }
    }

    labels
}

pub(super) fn title_case_label(raw: &str) -> String {
    raw.split_whitespace()
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// `1.0` / `"1"` → `Some("1")`; anything non-numeric → `None`.
pub(super) fn normalize_number(value: &str) -> Option<String> {
    let trimmed = value.trim().trim_matches('"').trim_matches('\'');
    trimmed.parse::<f64>().ok().map(format_number)
}

/// Normalize a numeric literal (`1.0` → `1`); `None` when it is not a number.
/// Exposed so the preview can test whether a toggle's live value is discrete.
pub fn numeric_literal(value: &str) -> Option<String> {
    normalize_number(value)
}

pub(super) fn format_number(number: f64) -> String {
    if number.fract() == 0.0 && number.abs() < 1e15 {
        format!("{}", number as i64)
    } else {
        number.to_string()
    }
}

/// Canonical fingerprint of everything a toggle can change about the rendered
/// 3D model: active position/index buffers, resolved colour maps, and active
/// `drawindexed` ranges (with their colour map and recolour pass).
///
/// Data maps (normal / light / material / fx / sheen / mask / glow / …), 1×1
/// null placeholders, 2D UI panel art, and non-visual `vb1`/`vb2`/`vb3`
/// blend/skinning-only swaps are excluded so ONLY toggles that visibly change
/// the 3D model earn a preview control.
#[cfg(test)]
pub fn harvest_signature(harvest: &Harvest) -> Vec<String> {
    harvest_signature_for_resources(harvest, None)
}

/// Like [`harvest_signature`], optionally restricting position/index/texture
/// names to resources that actually exist as file-backed (or compute-sourced)
/// mesh/texture resources in the mod.
#[cfg(test)]
pub fn harvest_signature_for_resources(
    harvest: &Harvest,
    known_resources: Option<&HashSet<String>>,
) -> Vec<String> {
    harvest_signature_filtered(harvest, known_resources, None)
}

/// Like [`harvest_signature_for_resources`], additionally ignoring draws whose
/// `source_hash` belongs to a dropped foreign game-VB hash group so controls
/// that only affect unrenderable foreign-VB geometry are not offered.
pub fn harvest_signature_filtered(
    harvest: &Harvest,
    known_resources: Option<&HashSet<String>>,
    excluded_hashes: Option<&HashSet<String>>,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(
        harvest.active_positions.len()
            + harvest.active_indices.len()
            + harvest.textures.len()
            + harvest.index_texture.len()
            + harvest.named_textures.len()
            + harvest.draws.len(),
    );

    let hidden = |resource: &str| {
        is_data_texture_name(resource)
            || looks_like_null_texture(resource)
            || looks_like_ui_texture(resource)
    };
    let is_known = |resource: &str| match known_resources {
        Some(set) => {
            set.contains(resource)
                || harvest
                    .compute_sources
                    .get(resource)
                    .is_some_and(|sources| sources.iter().any(|s| set.contains(s)))
        }
        None => true,
    };

    for pos in &harvest.active_positions {
        if !hidden(pos) && is_known(pos) {
            out.push(format!("p:{pos}"));
        }
    }
    for ib in &harvest.active_indices {
        if !hidden(ib) && is_known(ib) {
            out.push(format!("ib:{ib}"));
        }
    }
    for (position, texture) in &harvest.textures {
        if !hidden(texture) && is_known(texture) {
            out.push(format!("t:{position}:{texture}"));
        }
    }
    for (index, texture) in &harvest.index_texture {
        if !hidden(texture) && is_known(texture) {
            out.push(format!("i:{index}:{texture}"));
        }
    }
    for (section, texture) in &harvest.named_textures {
        if hidden(texture) || !is_known(texture) {
            continue;
        }
        // Only record a section-level `named_textures` colour when it can
        // actually colour a rendered part: either the section binds an index
        // buffer itself, or it is a `this =`/`Diffuse` override matching an
        // active mesh component that lacks an explicit `index_texture`/
        // `textures` binding. Unrelated game-draw texture overrides (such as
        // `TextureOverride601` with no IB/VB) never affect the preview.
        let reaches_part = match known_resources {
            None => true,
            Some(_) => {
                harvest.section_indices.contains_key(section) || {
                    let core = resources::component_core(section);
                    !core.is_empty()
                        && (harvest.active_indices.iter().any(|ib| {
                            is_known(ib)
                                && !harvest.index_texture.contains_key(ib)
                                && resources::cores_match(&core, &resources::component_core(ib))
                        }) || harvest.active_positions.iter().any(|pos| {
                            is_known(pos)
                                && !harvest.textures.contains_key(pos)
                                && resources::cores_match(&core, &resources::component_core(pos))
                        }))
                }
            }
        };
        if reaches_part {
            out.push(format!("n:{section}:{texture}"));
        }
    }
    for (index, ranges) in &harvest.draws {
        if !is_known(index) {
            continue;
        }
        for range in ranges {
            if excluded_hashes.is_some_and(|excluded| {
                range
                    .source_hash
                    .as_deref()
                    .is_some_and(|hash| excluded.contains(hash))
            }) {
                continue;
            }
            let texture = range
                .texture
                .as_deref()
                .filter(|texture| !hidden(texture) && is_known(texture))
                .unwrap_or("");
            let opacity = range
                .opacity
                .map(|value| format!("{value:.3}"))
                .unwrap_or_default();
            out.push(format!(
                "d:{index}:{}:{}:{}:{texture}:{}:{opacity}",
                range.count,
                range.start,
                range.base_vertex,
                range.recolor.as_deref().unwrap_or("")
            ));
        }
    }

    // A `handling = skip` over a draw whose index buffer the mod itself binds
    // changes what the preview renders exactly like a dropped `drawindexed`
    // range: a toggle that only flips the skip (`ib = …` bound outside the
    // `if`, skip inside it) earned no control while the fingerprint ignored
    // skipped groups. The entry is only kept when the skipped group binds a
    // known IB - a texture-only override over the game's own draw (Sunbringer
    // Eldreda's cape: textures and `match_*` only, its `.buf` files ship
    // empty) renders no part in the preview either way, so its toggle must
    // stay out of the panel. Groups that submit a replacement
    // `drawindexed = auto` keep their part, skip or not.
    for hash in &harvest.skipped_hashes {
        if harvest.auto_draw_hashes.contains(hash) {
            continue;
        }
        let binds_known_ib = harvest.section_hashes.iter().any(|(section, group)| {
            group == hash
                && harvest
                    .section_indices
                    .get(section)
                    .is_some_and(|indices| indices.iter().any(|index| is_known(index)))
        });
        if binds_known_ib {
            out.push(format!("skip:{hash}"));
        }
    }
    for section in &harvest.skipped_sections {
        if harvest
            .section_indices
            .get(section)
            .is_some_and(|indices| indices.iter().any(|index| is_known(index)))
        {
            out.push(format!("skipsec:{section}"));
        }
    }

    out.sort();
    out.dedup();
    out
}

