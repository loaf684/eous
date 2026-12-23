use super::*;

/// Look for `d3dx_user.ini` next to `d3dx.ini` (the loader/importer directory).
/// `dirs` is ordered: mod folder, Mods folder, its parent (the loader root).
pub fn read_toggle_state(
    dirs: &[PathBuf],
    folder_name: &str,
    namespaces: &[String],
) -> ToggleState {
    let mut state = ToggleState::default();
    let folder = folder_name.trim().to_ascii_lowercase();
    let folder_underscored = folder.replace(' ', "_");
    let folder_hyphened = folder.replace(' ', "-");
    let namespaces: Vec<String> = namespaces
        .iter()
        .map(|namespace| namespace.trim().replace('/', "\\").trim_matches('\\').to_ascii_lowercase())
        .filter(|namespace| !namespace.is_empty())
        .collect();

    let paths: Vec<PathBuf> = dirs
        .iter()
        .flat_map(|dir| ["d3dx_user.ini", "3DUser.ini"].map(|name| dir.join(name)))
        .collect();

    for path in paths {
        if !path.is_file() {
            continue;
        }

        let Ok((content, _)) = text::read(&path) else {
            continue;
        };

        for line in content.lines() {
            let Some((lhs, value)) = split_assignment(line) else {
                continue;
            };
            if !lhs.starts_with('$') {
                continue;
            }

            let normalized = lhs.replace('/', "\\").to_ascii_lowercase();
            let Some(name) = normalized.rsplit('\\').next() else {
                continue;
            };
            let name = name.trim().to_string();
            if name.is_empty() {
                continue;
            }

            let value = value.trim().trim_matches('"').to_string();

            // Only values whose namespace names this mod's folder are ours.
            // Matching by variable name alone would pick up another mod's
            // state, so a renamed folder simply means "no saved state". The
            // deployed path segment must equal the folder: a substring match
            // would let `EllenMod` read `EllenMod_merge`'s saved values.
            let deployed = normalized
                .strip_prefix("$\\mods\\")
                .and_then(|rest| rest.split('\\').next());
            let folder_matches = !folder.is_empty()
                && deployed.is_some_and(|segment| {
                    segment == folder
                        || segment == folder_underscored
                        || segment == folder_hyphened
                });
            if namespaces
                .iter()
                .any(|namespace| normalized.starts_with(&format!("$\\{namespace}\\")))
                || folder_matches
            {
                state.insert(name, value);
                state.from_user_config = true;
            }
        }
    }

    state
}

/// The `namespace = …` an INI declares, if any.
///
/// 3DMigoto keys a persisted variable under this name *instead of* the mod's
/// deployed path, so a mod that ships one (an author's absolute path such as
/// `C:\Drive\MIHOYO\Mods\_BBB Project_by_LHQ70\Robin_Tsukuyomi`) only reads
/// values the app wrote when the app uses the same name.
pub fn namespace_of(lines: &[IniLine]) -> Option<String> {
    for line in lines {
        let text = strip_comment(&line.text);
        let trimmed = text.trim();
        if trimmed.is_empty() {
            continue;
        }
        // The declaration is a file-level setting, before any section.
        if trimmed.starts_with('[') {
            return None;
        }
        let Some((key, value)) = split_assignment(trimmed) else {
            continue;
        };
        if key.trim().eq_ignore_ascii_case("namespace") {
            let value = value.trim().trim_matches('"').trim();
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

/// Extract a `$variable` declared in `[Constants]`, supporting both initialized
/// (`global persist $var = 0`) and bare (`global persist $var`) declarations.
pub(super) fn parse_constant_declaration(line: &str) -> Option<(String, Option<String>)> {
    let text = strip_comment(line);
    if text.is_empty() {
        return None;
    }
    if let Some((lhs, value)) = split_assignment(text) {
        if !lhs.contains('$') {
            return None;
        }
        // A cross-namespace write (`$\OtherMod\flag = 42` in a roster link INI)
        // targets another mod's namespace rather than declaring a constant of
        // this INI; ignore it unless it carries an explicit declaration keyword.
        let dollar_pos = lhs.find('$').unwrap_or(0);
        let after_dollar = &lhs[dollar_pos + 1..];
        let has_decl_kw = lhs[..dollar_pos]
            .split_whitespace()
            .any(|tok| {
                tok.eq_ignore_ascii_case("global")
                    || tok.eq_ignore_ascii_case("local")
                    || tok.eq_ignore_ascii_case("persist")
            });
        if !has_decl_kw && (after_dollar.contains('\\') || after_dollar.contains('/')) {
            return None;
        }
        let name = normalize_var_name(lhs);
        if name.is_empty() {
            return None;
        }
        let val = value.trim().trim_matches('"').to_string();
        return Some((name, (!val.is_empty()).then_some(val)));
    }
    if !text.contains('$') {
        return None;
    }
    let name = normalize_var_name(text);
    let clean: String = name
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    if clean.is_empty() {
        None
    } else {
        Some((clean, None))
    }
}

/// True when this INI declares `$name` in a `[Constants]` block, i.e. it is the
/// file whose namespace the loader persists the variable under.
pub fn declares_constant(lines: &[IniLine], name: &str) -> bool {
    let wanted = normalize_var_name(name);
    for section in parser::sections(lines) {
        if !section.name.eq_ignore_ascii_case("constants") {
            continue;
        }
        for index in section.header + 1..section.end {
            if let Some((variable, _)) = parse_constant_declaration(&lines[index].text) {
                if variable == wanted {
                    return true;
                }
            }
        }
    }
    false
}

/// Every `$variable` a `[Constants]` block declares, lower-cased and without
/// the `$`. This is the set the mod currently declares as persisted state, so a
/// stored value whose name is no longer in it may not be applied.
pub fn declared_constants(lines: &[IniLine]) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for section in parser::sections(lines) {
        if !section.name.eq_ignore_ascii_case("constants") {
            continue;
        }
        for index in section.header + 1..section.end {
            if let Some((name, _)) = parse_constant_declaration(&lines[index].text) {
                names.insert(name);
            }
        }
    }
    names
}

/// True when this INI declares `$name` as `global persist $name`: only then
/// does the loader restore the value from `d3dx_user.ini` on the next start.
/// A plain `global $name = 0` is re-initialized from `[Constants]` every
/// load, so a value written to `d3dx_user.ini` for it changes the preview
/// only and never the in-game model. Saving a toggle for such a mod adds
/// `persist` via `ensure_persist_constant` before writing the value.
pub fn is_persist_constant(lines: &[IniLine], name: &str) -> bool {
    let wanted = normalize_var_name(name);
    for section in parser::sections(lines) {
        if !section.name.eq_ignore_ascii_case("constants") {
            continue;
        }
        for index in section.header + 1..section.end {
            let text = strip_comment(&lines[index].text);
            let Some((variable, _)) = parse_constant_declaration(text) else {
                continue;
            };
            if variable == wanted {
                return text
                    .to_ascii_lowercase()
                    .split_whitespace()
                    .any(|token| token == "persist");
            }
        }
    }
    false
}

/// Add the `persist` keyword to the `[Constants]` declaration of `$name` so
/// the loader saves and restores it through `d3dx_user.ini`. A plain
/// `global $name = 0` is re-initialized on every start and ignores that file,
/// so saving a toggle for a mod that forgot `persist` changed the preview
/// only. Returns the updated file text when the declaration changed, or `None`
/// when the variable already persists or no `[Constants]` line declares it.
pub fn ensure_persist_constant(content: &str, name: &str) -> Option<String> {
    let wanted = normalize_var_name(name);
    let newline = if content.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = content.lines().map(str::to_string).collect();
    let mut in_constants = false;
    let mut changed = false;

    for line in &mut lines {
        let trimmed_start = line.trim_start();
        if trimmed_start.starts_with(';')
            || trimmed_start.starts_with('#')
            || trimmed_start.starts_with('；')
        {
            continue;
        }
        let cut = line.find([';', '；']).unwrap_or(line.len());
        let stripped = line[..cut].trim();
        if stripped.starts_with('[') {
            in_constants = stripped
                .trim_start_matches('[')
                .trim_end_matches(']')
                .trim()
                .eq_ignore_ascii_case("constants");
            continue;
        }
        if !in_constants {
            continue;
        }
        let Some((variable, _)) = parse_constant_declaration(stripped) else {
            continue;
        };
        if variable != wanted {
            continue;
        }
        if stripped
            .to_ascii_lowercase()
            .split_whitespace()
            .any(|token| token == "persist")
        {
            break;
        }
        let dollar = line[..cut].find('$')?;
        let has_global = line[..dollar]
            .split_whitespace()
            .any(|token| token.eq_ignore_ascii_case("global"));
        let insertion = if !has_global {
            "global persist "
        } else if dollar > 0 && line.as_bytes()[dollar - 1].is_ascii_whitespace() {
            "persist "
        } else {
            " persist "
        };
        let mut rebuilt = String::with_capacity(line.len() + insertion.len());
        rebuilt.push_str(&line[..dollar]);
        rebuilt.push_str(insertion);
        rebuilt.push_str(&line[dollar..]);
        *line = rebuilt;
        changed = true;
        break;
    }

    if !changed {
        return None;
    }
    let mut out = lines.join(newline);
    if content.ends_with('\n') {
        out.push_str(newline);
    }
    Some(out)
}

/// The key 3DMigoto writes a persisted variable under: the loader's `\mods`
/// prefix, the mod folder, the INI that declares it, then the variable.
/// `$\mods\sunna\resources\sunna.ini\jacket = 1`
pub fn user_config_key(
    folder: &str,
    ini_relative: &str,
    namespace: Option<&str>,
    variable: &str,
) -> String {
    let variable = variable.trim().trim_start_matches('$').to_ascii_lowercase();
    // An explicit namespace replaces the deployed path entirely: the loader
    // writes `$\<namespace>\<variable>` and nothing else.
    if let Some(namespace) = namespace.map(str::trim).filter(|name| !name.is_empty()) {
        let namespace = namespace
            .replace('/', "\\")
            .trim_matches('\\')
            .to_ascii_lowercase();
        return format!("$\\{namespace}\\{variable}");
    }
    let folder = folder.trim().to_ascii_lowercase().replace('/', "\\");
    let ini = ini_relative.trim().to_ascii_lowercase().replace('/', "\\");
    format!("$\\mods\\{folder}\\{ini}\\{variable}")
}

/// Set one persisted value in the loader's user-ini text, adding the line under
/// `[Constants]` when it is not there yet. Returns `None` when nothing changed,
/// so a save with no effective change does not rewrite the file.
pub fn write_user_value(content: &str, key: &str, value: &str) -> Option<String> {
    let wanted = key.to_ascii_lowercase();
    // 3DMigoto writes CRLF. Rebuild with whatever the file already uses so a
    // save never rewrites 872 line endings just to change one value.
    let newline = if content.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = content.lines().map(str::to_string).collect();
    let mut replaced = false;

    for line in &mut lines {
        let Some((lhs, _)) = split_assignment(line) else {
            continue;
        };
        if lhs.trim().to_ascii_lowercase() == wanted {
            let next = format!("{key} = {value}");
            if line.trim() == next {
                return None;
            }
            *line = next;
            replaced = true;
            break;
        }
    }

    if !replaced {
        let entry = format!("{key} = {value}");
        match lines
            .iter()
            .position(|line| line.trim().eq_ignore_ascii_case("[constants]"))
        {
            Some(header) => lines.insert(header + 1, entry),
            None => {
                if !lines.is_empty() && !lines.last().is_some_and(|line| line.trim().is_empty()) {
                    lines.push(String::new());
                }
                lines.push("[Constants]".to_string());
                lines.push(entry);
            }
        }
    }

    let mut out = lines.join(newline);
    if content.ends_with('\n') {
        out.push_str(newline);
    }
    Some(out)
}

/// `[Constants]` declarations: variables and their in-game default values.
/// Bare `global persist $var` declarations default to `"0"` just as 3DMigoto
/// initializes them.
pub fn collect_defaults(lines: &[IniLine], state: &mut ToggleState) {
    for section in parser::sections(lines) {
        if !section.name.eq_ignore_ascii_case("constants") {
            continue;
        }

        for index in section.header + 1..section.end {
            let Some((name, value)) = parse_constant_declaration(&lines[index].text) else {
                continue;
            };

            if state.value(&name).is_none() {
                state.insert(name, value.unwrap_or_else(|| "0".to_string()));
            }
        }
    }
}

/// Discover `$active*` presence flags that `[TextureOverride*]` sections set to
/// `1` while the character is on screen (`$active0 = 1`, `$active1 = 1`,
/// `$is_active = 1`) and `[Present]` clears with `post $active0 = 0`. Seeding
/// them to `"1"` lets `[Present]` and `[TextureOverride*]` branches guarded by
/// `$active0 == 1` evaluate accurately in the preview.
pub fn collect_active_flags(lines: &[IniLine]) -> BTreeSet<String> {
    let mut flags = BTreeSet::new();
    for section in parser::sections(lines) {
        let lower = section.name.to_ascii_lowercase();
        if !lower.starts_with("textureoverride") && !lower.starts_with("shaderoverride") {
            continue;
        }
        for index in section.header + 1..section.end {
            let text = strip_comment(&lines[index].text);
            let Some((lhs, rhs)) = split_assignment(text) else {
                continue;
            };
            let lhs = lhs.trim();
            if !lhs.starts_with('$') {
                continue;
            }
            let name = normalize_var_name(lhs);
            let val = rhs.trim();
            if (val == "1" || val == "1.0")
                && (name == "active"
                    || name.starts_with("active")
                    || name.ends_with("active")
                    || name.contains("_active"))
            {
                flags.insert(name);
            }
        }
    }
    flags
}

/// Replay the plain assignments in `[Present]` (plus unconditional `run =`
/// helpers from `[Present]`, such as fade/transition command lists that mirror
/// persisted toggles into draw-time variables like `$q546` → `$q550`).
///
/// 3DMigoto runs `[Present]` once per frame, and menu-driven mods use it to
/// derive the toggles that guard their `drawindexed` lines (`$yifu0`, `$hair1`,
/// `$shenti0`, …) from persistent selector variables (`$yifu`, `$hair`). Those
/// derived values are never written to `d3dx_user.ini`, so without this replay
/// they stay at their `[Constants]` default of `0` and the preview draws only
/// the always-on props instead of the outfit the game shows.
///
/// Only assignments that can be evaluated exactly are applied: a literal, or a
/// copy of another variable, inside the branch that is active under the current
/// state. Time-, cursor- and input-dependent expressions (and arithmetic) are
/// skipped so the preview stays a deterministic snapshot.
#[cfg(test)]
pub fn apply_present_assignments(lines: &[IniLine], state: &mut ToggleState) {
    apply_present_assignments_many(std::slice::from_ref(&lines), state);
}

/// Replay `[Present]` across all INIs of one mod merged into a single section
/// table so cross-INI `run = CommandList…` helpers resolve cleanly.
pub fn apply_present_assignments_many(files: &[&[IniLine]], state: &mut ToggleState) {
    let mut sections: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for lines in files {
        for section in parser::sections(lines) {
            let lower = section.name.to_ascii_lowercase();
            let settings: Vec<String> = (section.header + 1..section.end)
                .map(|index| strip_comment(&lines[index].text).to_string())
                .filter(|text| !text.is_empty())
                .collect();
            sections.entry(lower).or_default().extend(settings);
        }
    }
    let Some(present_lines) = sections.get("present").cloned() else {
        return;
    };
    let mut visited = HashSet::new();
    let mut locals: HashMap<String, String> = HashMap::new();
    let mut time_flags: HashSet<String> = HashSet::new();
    replay_present_block(
        &present_lines,
        &sections,
        state,
        &mut locals,
        &mut time_flags,
        &mut visited,
        0,
    );
}

fn replay_present_block(
    settings: &[String],
    sections: &BTreeMap<String, Vec<String>>,
    state: &mut ToggleState,
    locals: &mut HashMap<String, String>,
    time_flags: &mut HashSet<String>,
    visited: &mut HashSet<String>,
    depth: usize,
) {
    let mut frames: Vec<Frame> = Vec::new();
    let active = |frames: &[Frame]| frames.iter().all(|frame| frame.active);

    for text in settings {
        let (word, rest) = split_word(text);
        match word.to_ascii_lowercase().as_str() {
            "if" => {
                let taken = evaluate_with(rest, state, Some(locals)).unwrap_or(false)
                    || time_flags.contains(&rest.trim().trim_start_matches('$').to_ascii_lowercase());
                frames.push(Frame {
                    any_taken: taken,
                    active: taken,
                    unknown: false,
                });
                continue;
            }
            "elif" => {
                if let Some(frame) = frames.last_mut() {
                    let taken = !frame.any_taken
                        && evaluate_with(rest, state, Some(locals)).unwrap_or(false);
                    frame.active = taken;
                    frame.any_taken |= taken;
                    frame.unknown = false;
                }
                continue;
            }
            "else" => {
                // `else if $swapvar == 2` is an `elif` in disguise.
                let condition = {
                    let trimmed =
                        rest.trim_start_matches(|c: char| c == '=' || c.is_whitespace());
                    trimmed
                        .strip_prefix("if")
                        .map(|condition| condition.trim_start())
                };
                if let Some(frame) = frames.last_mut() {
                    let taken = !frame.any_taken
                        && match condition {
                            Some(condition) => {
                                evaluate_with(condition, state, Some(locals)).unwrap_or(false)
                            }
                            None => true,
                        };
                    frame.active = taken;
                    frame.any_taken |= taken;
                }
                continue;
            }
            "endif" => {
                frames.pop();
                continue;
            }
            "run" => {
                if depth >= 6 || !active(&frames) {
                    continue;
                }
                let rest = rest.trim_start_matches(|c: char| c == '=' || c.is_whitespace());
                let target = rest
                    .split(',')
                    .next()
                    .unwrap_or(rest)
                    .trim()
                    .trim_matches('"')
                    .to_ascii_lowercase();
                if target.is_empty() || target == "null" || !visited.insert(target.clone()) {
                    continue;
                }
                if let Some(callee) = sections.get(&target) {
                    replay_present_block(
                        callee,
                        sections,
                        state,
                        locals,
                        time_flags,
                        visited,
                        depth + 1,
                    );
                }
                visited.remove(&target);
                continue;
            }
            _ => {}
        }

        if !active(&frames) {
            continue;
        }

        let Some((lhs, value)) = split_assignment(text) else {
            continue;
        };
        let lhs = lhs.trim();
        let is_local = lhs
            .strip_prefix("local")
            .is_some_and(|rest| rest.trim_start().starts_with('$'));
        if !lhs.starts_with('$') && !is_local {
            // `post $active = 0` and other deferred writes are not part of
            // the state while the frame is being drawn.
            continue;
        }

        let name = normalize_var_name(lhs);
        if name.is_empty() {
            continue;
        }
        let Some(value) = simple_assignment_value_with(value, state, Some(locals)) else {
            // Track `$flag = time - ... < ...` (e.g. Lindverne's `$q557 = time - $q712 < 0.35`,
            // which gates the character-active state mirror `if $q557: run = CommandList602`).
            if depth == 0 && value.to_ascii_lowercase().contains("time") && value.contains('<') {
                time_flags.insert(name);
            }
            continue;
        };
        if is_local {
            locals.insert(name, value);
        } else {
            state.insert(name, value);
        }
    }
}

/// Evaluate the right-hand side of a `[Present]` assignment when it is a
/// literal or a copy of another variable. Returns `None` for values that need a
/// numeric expression parser (`$initFrame + 1`, `time - $ts`, …): guessing them
/// would make the preview less accurate, not more.
pub(super) fn lookup_var<'a>(
    name: &str,
    state: &'a ToggleState,
    locals: Option<&'a HashMap<String, String>>,
) -> Option<&'a str> {
    locals
        .and_then(|map| map.get(name).map(String::as_str))
        .or_else(|| state.value(name))
}

pub(super) fn normalize_var_name(raw: &str) -> String {
    raw.rsplit('$')
        .next()
        .unwrap_or(raw)
        .rsplit('\\')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
}


pub fn simple_assignment_value_with(
    value: &str,
    state: &ToggleState,
    locals: Option<&HashMap<String, String>>,
) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }

    if let Some(rest) = value.strip_prefix('$') {
        // Only treat as a direct copy when no operator follows the variable.
        if !rest.chars().any(|c| c.is_whitespace() || "+-*/()!<>=&|".contains(c)) {
            let name = normalize_var_name(rest);
            return lookup_var(&name, state, locals).map(str::to_string);
        }
    }

    if value.parse::<f64>().is_ok() {
        return Some(value.to_string());
    }

    let quoted = (value.starts_with('"') && value.ends_with('"') && value.len() >= 2)
        || (value.starts_with('\'') && value.ends_with('\'') && value.len() >= 2);
    if quoted {
        return Some(value[1..value.len() - 1].to_string());
    }

    // Deterministic numeric/boolean expressions (`($q550 < 2)`, `1 - $q511`,
    // `$a + ($b - $a) * $t`). Refuses any expression containing runtime/unknown
    // identifiers (`time`, `cursor_*`, `window_*`, undeclared words).
    eval_numeric_expr(value, state, locals).map(format_number)
}

#[derive(Debug, Clone, PartialEq)]
enum ArithTok {
    Num(f64),
    Op(String),
}

fn tokenize_arith(
    expr: &str,
    state: &ToggleState,
    locals: Option<&HashMap<String, String>>,
) -> Option<Vec<ArithTok>> {
    let chars: Vec<char> = expr.chars().collect();
    let mut out = Vec::new();
    let mut i = 0usize;

    while i < chars.len() {
        let ch = chars[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        if ch == '$' {
            i += 1;
            let start = i;
            while i < chars.len()
                && !chars[i].is_whitespace()
                && !"+-*/()!<>=&|,".contains(chars[i])
            {
                i += 1;
            }
            let raw: String = chars[start..i].iter().collect();
            let name = normalize_var_name(&raw);
            if name.is_empty() {
                return None;
            }
            let val = lookup_var(&name, state, locals)?.trim().parse::<f64>().ok()?;
            if !val.is_finite() {
                return None;
            }
            out.push(ArithTok::Num(val));
            continue;
        }
        if ch.is_ascii_digit() || (ch == '.' && i + 1 < chars.len() && chars[i + 1].is_ascii_digit()) {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            let raw: String = chars[start..i].iter().collect();
            let num = raw.parse::<f64>().ok()?;
            if !num.is_finite() {
                return None;
            }
            out.push(ArithTok::Num(num));
            continue;
        }
        if i + 1 < chars.len() {
            let pair: String = chars[i..i + 2].iter().collect();
            if matches!(pair.as_str(), "==" | "!=" | "<=" | ">=" | "&&" | "||") {
                out.push(ArithTok::Op(pair));
                i += 2;
                continue;
            }
        }
        if "+-*/()!<>".contains(ch) {
            out.push(ArithTok::Op(ch.to_string()));
            i += 1;
            continue;
        }
        // Any bare word (`time`, `cursor_x`, `o0->Width`, shader registers)
        // makes the expression runtime-dependent: refuse to guess.
        return None;
    }

    (!out.is_empty() && out.len() <= 128).then_some(out)
}

struct ArithParser {
    tokens: Vec<ArithTok>,
    pos: usize,
}

impl ArithParser {
    fn take_op(&mut self, op: &str) -> bool {
        match self.tokens.get(self.pos) {
            Some(ArithTok::Op(s)) if s == op => {
                self.pos += 1;
                true
            }
            _ => false,
        }
    }

    fn parse_or(&mut self, depth: usize) -> Option<f64> {
        let mut left = self.parse_and(depth)?;
        while self.take_op("||") {
            let right = self.parse_and(depth)?;
            left = if left != 0.0 || right != 0.0 { 1.0 } else { 0.0 };
        }
        Some(left)
    }

    fn parse_and(&mut self, depth: usize) -> Option<f64> {
        let mut left = self.parse_cmp(depth)?;
        while self.take_op("&&") {
            let right = self.parse_cmp(depth)?;
            left = if left != 0.0 && right != 0.0 { 1.0 } else { 0.0 };
        }
        Some(left)
    }

    fn parse_cmp(&mut self, depth: usize) -> Option<f64> {
        let left = self.parse_add(depth)?;
        let op = match self.tokens.get(self.pos) {
            Some(ArithTok::Op(s)) if matches!(s.as_str(), "==" | "!=" | "<" | "<=" | ">" | ">=") => {
                s.clone()
            }
            _ => return Some(left),
        };
        self.pos += 1;
        let right = self.parse_add(depth)?;
        let hit = match op.as_str() {
            "==" => (left - right).abs() < 1e-9,
            "!=" => (left - right).abs() >= 1e-9,
            "<" => left < right,
            "<=" => left <= right,
            ">" => left > right,
            ">=" => left >= right,
            _ => false,
        };
        Some(if hit { 1.0 } else { 0.0 })
    }

    fn parse_add(&mut self, depth: usize) -> Option<f64> {
        let mut left = self.parse_mul(depth)?;
        loop {
            if self.take_op("+") {
                left += self.parse_mul(depth)?;
            } else if self.take_op("-") {
                left -= self.parse_mul(depth)?;
            } else {
                break;
            }
        }
        left.is_finite().then_some(left)
    }

    fn parse_mul(&mut self, depth: usize) -> Option<f64> {
        let mut left = self.parse_unary(depth)?;
        loop {
            if self.take_op("*") {
                left *= self.parse_unary(depth)?;
            } else if self.take_op("/") {
                let right = self.parse_unary(depth)?;
                if right == 0.0 {
                    return None;
                }
                left /= right;
            } else {
                break;
            }
        }
        left.is_finite().then_some(left)
    }

    fn parse_unary(&mut self, depth: usize) -> Option<f64> {
        if depth >= 32 {
            return None;
        }
        if self.take_op("-") {
            return self.parse_unary(depth + 1).map(|v| -v);
        }
        if self.take_op("+") {
            return self.parse_unary(depth + 1);
        }
        if self.take_op("!") {
            return self
                .parse_unary(depth + 1)
                .map(|v| if v == 0.0 { 1.0 } else { 0.0 });
        }
        if self.take_op("(") {
            let val = self.parse_or(depth + 1)?;
            if !self.take_op(")") {
                return None;
            }
            return Some(val);
        }
        match self.tokens.get(self.pos) {
            Some(ArithTok::Num(n)) => {
                self.pos += 1;
                Some(*n)
            }
            _ => None,
        }
    }
}

pub(crate) fn eval_numeric_expr(
    expr: &str,
    state: &ToggleState,
    locals: Option<&HashMap<String, String>>,
) -> Option<f64> {
    let tokens = tokenize_arith(expr, state, locals)?;
    let mut parser = ArithParser { tokens, pos: 0 };
    let result = parser.parse_or(0)?;
    if parser.pos != parser.tokens.len() || !result.is_finite() {
        return None;
    }
    Some(result)
}

