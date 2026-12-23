use super::*;

/// Apply the viewer's toggle overrides.
///
/// Two filters keep a stale or malformed control from perturbing the preview:
/// the name must be a variable the mod actually gates a binding on, and the
/// value must be a numeric literal (the viewer only offers numeric options).
pub(super) fn apply_overrides(
    state: &mut ToggleState,
    overrides: &[PreviewToggleValue],
    allowed: &BTreeSet<String>,
) {
    for entry in overrides {
        let name = entry
            .name
            .trim()
            .trim_start_matches('$')
            .to_ascii_lowercase();
        if name.is_empty() || !allowed.contains(&name) {
            continue;
        }
        // Normalize (`1.0` → `1`) so an override compares equal to the values
        // the INI declares.
        let Some(value) = variants::numeric_literal(&entry.value) else {
            continue;
        };
        state.set(&name, &value);
    }
}

/// Candidate toggle variables and the numeric values the INI gives them,
/// merged across every INI of the mod.
///
/// A variable is a candidate when the mod's own controls can change it: a
/// `[Key*]` section binds it (the key editor's notion of a user toggle), or the
/// mod assigns it from itself (`$jacket = 1 - $jacket`, `$page = $page + 1`),
/// which is how the in-game slot menu drives its item flags — Sunna's and
/// Yuzuha's mods have no `[Key*]` binding for those at all. Internal flags (a
/// `[Constants]` default nobody assigns, a `[Present]`-derived guard, a
/// condition-only knob) can change the mesh too, but the user has no in-game
/// control for them, so they must never appear as a preview control. Values
/// still come from every assignment and comparison in the mod, so a control's
/// option list can live apart from the `[Constants]` default it overrides.
pub(super) fn toggle_candidates(
    parsed: &[ParsedIni],
    state: &ToggleState,
) -> BTreeMap<String, BTreeSet<String>> {
    let slices: Vec<&[parser::IniLine]> = parsed.iter().map(|(_, _, l)| l.as_slice()).collect();
    let mut declared: BTreeSet<String> = variants::key_run_variables_many(&slices);
    let persisted_toggled = variants::persist_toggled_variables_many(&slices);
    declared.extend(persisted_toggled.iter().cloned());
    for (_, _, lines) in parsed {
        declared.extend(variants::key_toggle_variables(lines));
        declared.extend(variants::self_toggled_variables(lines));
    }

    // Any declared toggle that either directly gates a condition OR is a
    // persisted constant (whose value `[Present]`/command-list transition
    // helpers mirror into draw-time variables) is a candidate; `supported_toggles`
    // probes each one through `probe_state` (`apply_present_assignments_many`) and
    // keeps only those that visibly alter the rendered 3D model.
    let mut candidate_names: BTreeSet<String> = parsed
        .iter()
        .flat_map(|(_, _, lines)| variants::condition_variables(lines))
        .filter(|name| declared.contains(name))
        .collect();
    for name in persisted_toggled {
        if declared.contains(&name) {
            candidate_names.insert(name);
        }
    }

    let mut candidates: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for name in candidate_names {
        let values = candidates.entry(name.clone()).or_default();
        for (_, _, lines) in parsed {
            values.extend(variants::candidate_values(lines, &name));
        }
    }
    for (name, values) in &mut candidates {
        if let Some(current) = state.value(name).and_then(variants::numeric_literal) {
            values.insert(current);
        }
        // 3DMigoto's boolean idiom writes only one branch (`if $x == 0 ... else
        // ...`), so a lone `0` or `1` is completed to the pair. A selector that
        // already lists several values keeps exactly its declared domain.
        if values.len() == 1 {
            if values.contains("0") {
                values.insert("1".to_string());
            } else if values.contains("1") {
                values.insert("0".to_string());
            }
        }
    }
    candidates
}

/// Harvest every file without preparing them first. Test-only: the preview path
/// prepares the files once and reuses them across its probes.
#[cfg(test)]
pub(super) fn harvest_all(parsed: &[ParsedIni], state: &ToggleState) -> Harvest {
    let slices: Vec<&[parser::IniLine]> = parsed.iter().map(|(_, _, l)| l.as_slice()).collect();
    let source = variants::prepare_many(&slices);
    let mut harvest = variants::harvest_with(&source, state);
    harvest.share_hash_colours();
    harvest
}

pub(super) fn harvest_source_merged(source: &variants::HarvestSource, state: &ToggleState) -> Harvest {
    let mut harvest = variants::harvest_with(source, state);
    harvest.share_hash_colours();
    harvest
}

/// Build the steady-state `ToggleState` for probing one candidate toggle value.
///
/// Cloning `base_state` (the state *before* `[Present]` ran) rather than the
/// post-`[Present]` state ensures transition/animation helpers guarded by an
/// init flag (`if !$q579`) snap cleanly to steady state instead of entering a
/// mid-dissolve animation frame.
pub(super) fn probe_state(
    base_state: &ToggleState,
    parsed: &[ParsedIni],
    overrides: &[PreviewToggleValue],
    gate_variables: &BTreeSet<String>,
    name: &str,
    value: &str,
) -> ToggleState {
    let mut probe = base_state.clone();
    apply_overrides(&mut probe, overrides, gate_variables);
    probe.set(name, value);
    let slices: Vec<&[parser::IniLine]> = parsed.iter().map(|(_, _, l)| l.as_slice()).collect();
    variants::apply_present_assignments_many(&slices, &mut probe);
    apply_overrides(&mut probe, overrides, gate_variables);
    probe.set(name, value);
    probe
}

#[cfg(test)]
pub(super) fn supported_toggles(
    parsed: &[ParsedIni],
    state: &ToggleState,
    harvest: &Harvest,
) -> Vec<PreviewToggle> {
    let slices: Vec<&[parser::IniLine]> = parsed.iter().map(|(_, _, l)| l.as_slice()).collect();
    let source = variants::prepare_many(&slices);
    supported_toggles_with_source(parsed, &source, state, state, &[], harvest, None, None)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn supported_toggles_with_source(
    parsed: &[ParsedIni],
    source: &variants::HarvestSource,
    base_state: &ToggleState,
    state: &ToggleState,
    overrides: &[PreviewToggleValue],
    harvest: &Harvest,
    known_resources: Option<&HashSet<String>>,
    excluded_hashes: Option<&HashSet<String>>,
) -> Vec<PreviewToggle> {
    let baseline =
        variants::harvest_signature_filtered(harvest, known_resources, excluded_hashes);
    let mut gate_variables: BTreeSet<String> = parsed
        .iter()
        .flat_map(|(_, _, lines)| variants::condition_variables(lines))
        .collect();
    for (_, _, lines) in parsed {
        gate_variables.extend(variants::declared_constants(lines));
    }
    let gate_variables_ref = &gate_variables;

    // Only a variable currently in a numeric state can be shown as a discrete
    // control, and a variable with fewer than two values has nothing to choose.
    let candidates: Vec<(String, String, Vec<String>)> = toggle_candidates(parsed, state)
        .into_iter()
        .filter(|(_, options)| options.len() >= 2)
        .filter_map(|(name, options)| {
            let current = state
                .value(&name)
                .and_then(variants::numeric_literal)
                .or_else(|| options.contains("0").then(|| "0".to_string()))?;
            Some((name, current, sorted_options(options)))
        })
        .collect();

    log::info!(
        "toggles: {} candidates over {} INIs / {} lines",
        candidates.len(),
        parsed.len(),
        parsed.iter().map(|(_, _, lines)| lines.len()).sum::<usize>()
    );

    // Parallelize across candidates, stopping as soon as ANY alternative option
    // proves a candidate alters the rendered 3D model (early exit).
    let cores = std::thread::available_parallelism().map_or(1, |cores| cores.get());
    let chunk = candidates.len().div_ceil(cores).max(1);
    let mut hits = vec![false; candidates.len()];

    let candidates_ref = &candidates;
    let baseline_ref = &baseline;

    std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for (chunk_idx, slice) in candidates_ref.chunks(chunk).enumerate() {
            handles.push(scope.spawn(move || {
                slice
                    .iter()
                    .enumerate()
                    .map(|(offset, (name, current, options))| {
                        let changed = options.iter().any(|opt| {
                            if opt == current {
                                return false;
                            }
                            let probe = probe_state(
                                base_state,
                                parsed,
                                overrides,
                                gate_variables_ref,
                                name,
                                opt,
                            );
                            let sig = variants::harvest_signature_filtered(
                                &harvest_source_merged(source, &probe),
                                known_resources,
                                excluded_hashes,
                            );
                            sig != *baseline_ref
                        });
                        (chunk_idx * chunk + offset, changed)
                    })
                    .collect::<Vec<(usize, bool)>>()
            }));
        }

        for handle in handles {
            let Ok(out) = handle.join() else {
                continue;
            };
            for (slot, hit) in out {
                if let Some(entry) = hits.get_mut(slot) {
                    *entry = hit;
                }
            }
        }
    });

    let ms_labels = ms_toggle_labels(parsed);
    let mut comment_labels: HashMap<String, String> = HashMap::new();
    for (_, _, lines) in parsed {
        for (k, v) in variants::comment_toggle_labels(lines) {
            comment_labels.entry(k).or_insert(v);
        }
    }

    candidates
        .into_iter()
        .zip(hits)
        .filter_map(|((name, current, options), hit)| {
            if !hit {
                return None;
            }
            let label = ms_labels
                .get(&name)
                .or_else(|| comment_labels.get(&name))
                .cloned()
                .unwrap_or_else(|| toggle_label(&name));
            Some(PreviewToggle {
                label,
                name,
                value: current,
                options,
            })
        })
        .collect()
}

/// Human-readable names embedded by Modding Studio (`; Modding Studio toggle data: <base64>`),
/// keyed by `ms_toggle_<id>`. Unparseable or oversized comments are ignored so
/// an edited INI still shows the fallback `toggle_label`.
pub(super) fn ms_toggle_labels(parsed: &[ParsedIni]) -> HashMap<String, String> {
    use base64::{engine::general_purpose::STANDARD, Engine as _};

    const PREFIX: &str = "; Modding Studio toggle data:";
    const MAX_ENCODED_BYTES: usize = 256 * 1024;

    let mut labels = HashMap::new();
    for (_, _, lines) in parsed {
        for line in lines {
            let trimmed = line.text.trim();
            let Some(rest) = trimmed.strip_prefix(PREFIX) else {
                continue;
            };
            let encoded = rest.trim();
            if encoded.is_empty() || encoded.len() > MAX_ENCODED_BYTES {
                continue;
            }
            let Ok(bytes) = STANDARD.decode(encoded) else {
                continue;
            };
            let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
                continue;
            };
            let Some(toggles) = value.get("toggles").and_then(|entry| entry.as_object()) else {
                continue;
            };
            for (id, meta) in toggles {
                let Some(name) = meta
                    .get("name")
                    .and_then(|entry| entry.as_str())
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                else {
                    continue;
                };
                labels.insert(
                    format!("ms_toggle_{}", id.trim().to_ascii_lowercase()),
                    name.to_string(),
                );
            }
        }
    }
    labels
}

/// Numeric values in value order (`2` before `10`), falling back to text order
/// for any non-numeric option.
pub(super) fn sorted_options(options: BTreeSet<String>) -> Vec<String> {
    let mut values: Vec<String> = options.into_iter().collect();
    values.sort_by(|a, b| match (a.parse::<f64>(), b.parse::<f64>()) {
        (Ok(a), Ok(b)) => a.partial_cmp(&b).unwrap_or(std::cmp::Ordering::Equal),
        _ => a.cmp(b),
    });
    values
}

/// `show_hat` → `Show hat`, `swapkey` → `Swapkey`.
pub(super) fn toggle_label(name: &str) -> String {
    let cleaned = name.trim_start_matches('$').replace('_', " ");
    let mut chars = cleaned.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

