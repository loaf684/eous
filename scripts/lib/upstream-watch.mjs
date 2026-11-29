/**
 * Pure, testable logic for the upstream fixer watcher.
 *
 * Background: `src-tauri/assets/zzz-mod-fixer/database.json` is a reviewed
 * flattening of Vonksdesu/ZZZ-Mod-Fixer's fix data, which upstream ships as
 * executable Python. ZZMM's engine is its own Rust port. The watcher's only job
 * is to notice, from GitHub *metadata*, that upstream moved, and to open one
 * reviewable ZZMM pull request that records the movement for a human.
 *
 * Hard rules encoded here:
 * - only branch/tree metadata is ever considered; no upstream file content and
 *   no upstream code is downloaded or executed (`watchEndpoints`).
 * - a hash-catalog change alone never changes what the fixer does; the report
 *   says so explicitly.
 * - the watcher never modifies `database.json`, the Rust engine, or anything a
 *   scan/apply reads. Only the report, the state file and the pull request.
 *
 * See `docs/fixer-upstream.md` for the reviewed port workflow this feeds.
 */

export const UPSTREAM_REPO = "Vonksdesu/ZZZ-Mod-Fixer";

/** Upstream moved active source updates here; `main` only carries key info. */
export const TRACKED_BRANCH = "gui-version";

/** Versioned hash catalogs are split by resolution; 2048p is the maintained one. */
export const CATALOG_RESOLUTION = "2048p";

export const CATALOG_ROOT = "Source Codes/ZZZHashIDCharactersDatabase";
export const FIX_DATA_ROOT = "Source Codes/Assets/PlayerCharacterPYData";
export const SOURCE_ROOT = "Source Codes";

/** Branch head payloads are a few hundred bytes; 64 KiB is already generous. */
export const MAX_BRANCH_BYTES = 64 * 1024;
/** A recursive tree for this repository is ~200 KiB; 8 MiB rejects nonsense. */
export const MAX_TREE_BYTES = 8 * 1024 * 1024;
/** A tree with more entries than this is not the repository we track. */
export const MAX_TREE_ENTRIES = 20000;
/** List at most this many changed paths in the report, then summarise. */
export const MAX_LISTED_FILES = 300;

export const SHA_RE = /^[0-9a-f]{40}$/;

/** Path buckets. `fixer-code` is the only one that demands a reviewed port. */
export const KIND = {
  catalog: "catalog",
  fixData: "fix-data",
  fixerCode: "fixer-code",
  other: "other",
};

export function shortSha(sha, len = 12) {
  return typeof sha === "string" ? sha.slice(0, len) : "";
}

/**
 * The only two GitHub API paths this watcher may call: the tracked branch head
 * and a recursive tree listing. Both are metadata; no file or blob endpoint
 * exists in this module, so a test can assert the watcher cannot download
 * upstream code even by accident.
 */
export function branchEndpoint(repo, branch) {
  return `/repos/${repo}/branches/${branch}`;
}

export function treeEndpoint(repo, revision) {
  return `/repos/${repo}/git/trees/${revision}?recursive=1`;
}

/**
 * Guard for every outbound URL: the watcher reads metadata, never upstream
 * file content, and never executes anything. Enforced at runtime so a future
 * edit cannot quietly start downloading remote code.
 */
export function assertMetadataUrl(url) {
  const value = String(url);
  if (value.includes("raw.githubusercontent.com") || value.includes("codeload.github.com")) {
    throw new Error(`refusing to fetch upstream file content from ${value}`);
  }
  if (value.includes("/archive/") || value.includes("/zipball/") || value.includes("/tarball/")) {
    throw new Error(`refusing to fetch an upstream archive from ${value}`);
  }
  return value;
}

/**
 * Classify one upstream path into a report bucket. Directory entries are
 * containers, so they are always `other`; only files carry a verdict.
 */
export function classifyPath(path, type = "blob") {
  const value = typeof path === "string" ? path : "";
  // A catalog directory appearing or changing is itself the catalog signal.
  if (value.startsWith(`${CATALOG_ROOT}/`)) return KIND.catalog;
  if (type === "tree") return KIND.other;
  if (value.startsWith(`${FIX_DATA_ROOT}/`)) return KIND.fixData;
  // Fixer tools and their packaging/config. Guide text, icons and a stray
  // .gitignore are not code and must not force a Rust port.
  if (value.startsWith(`${SOURCE_ROOT}/Config/`)) return KIND.fixerCode;
  if (value.startsWith(`${SOURCE_ROOT}/`)) {
    if (value.startsWith(`${SOURCE_ROOT}/Assets/`)) return KIND.other;
    if (/\.(py|spec|bat|ps1)$/i.test(value)) return KIND.fixerCode;
    return KIND.other;
  }
  return KIND.other;
}

/**
 * Diff two `git/trees` recursive listings by path and blob/tree sha. No content
 * is involved, so renames look like a removal plus an addition by design.
 */
export function diffTrees(baseEntries, headEntries, { maxListed = MAX_LISTED_FILES } = {}) {
  const base = indexTree(baseEntries);
  const head = indexTree(headEntries);
  const files = [];

  for (const [path, entry] of head) {
    const previous = base.get(path);
    const status = previous ? (previous.sha === entry.sha ? null : "modified") : "added";
    if (status) files.push({ path, status, kind: classifyPath(path, entry.type), sha: entry.sha });
  }
  for (const [path, entry] of base) {
    if (!head.has(path)) {
      files.push({ path, status: "removed", kind: classifyPath(path, entry.type), sha: entry.sha });
    }
  }

  files.sort((a, b) => (a.path < b.path ? -1 : a.path > b.path ? 1 : 0));

  const counts = { added: 0, modified: 0, removed: 0, total: files.length };
  const byKind = { [KIND.catalog]: 0, [KIND.fixData]: 0, [KIND.fixerCode]: 0, [KIND.other]: 0 };
  for (const file of files) {
    counts[file.status] += 1;
    byKind[file.kind] += 1;
  }

  return {
    files,
    listed: files.slice(0, maxListed),
    truncated: files.length > maxListed,
    counts,
    byKind,
  };
}

/** Reject anything that is not a bounded `{path,type,sha}` listing. */
export function normalizeTreePayload(payload) {
  if (!payload || typeof payload !== "object" || !Array.isArray(payload.tree)) {
    throw new Error("upstream tree response is not a git tree listing");
  }
  if (payload.tree.length > MAX_TREE_ENTRIES) {
    throw new Error(`upstream tree has ${payload.tree.length} entries; limit is ${MAX_TREE_ENTRIES}`);
  }
  const entries = [];
  for (const item of payload.tree) {
    if (!item || typeof item.path !== "string" || typeof item.sha !== "string") continue;
    if (item.type !== "blob" && item.type !== "tree") continue;
    entries.push({ path: item.path, type: item.type, sha: item.sha });
  }
  if (entries.length === 0) throw new Error("upstream tree response had no usable entries");
  return entries;
}

/** Validate a branch-head payload; extra fields are ignored. */
export function normalizeBranchPayload(payload, expectedBranch) {
  const name = payload?.name;
  const revision = payload?.commit?.sha;
  const date = payload?.commit?.commit?.committer?.date ?? payload?.commit?.commit?.author?.date;
  if (name !== expectedBranch) {
    throw new Error(`expected branch ${expectedBranch}, GitHub returned ${JSON.stringify(name)}`);
  }
  if (typeof revision !== "string" || !SHA_RE.test(revision)) {
    throw new Error("upstream branch head is not a 40-character hex revision");
  }
  if (typeof date !== "string" || Number.isNaN(Date.parse(date))) {
    throw new Error("upstream branch head has no parseable commit date");
  }
  return { revision, date };
}

/** `Database_X.Y` directory names seen under one catalog resolution. */
export function catalogVersions(entries, resolution = CATALOG_RESOLUTION) {
  const prefix = `${CATALOG_ROOT}/${resolution}/`;
  const versions = new Set();
  for (const entry of entries) {
    if (entry.type !== "tree") continue;
    if (!entry.path.startsWith(prefix)) continue;
    const rest = entry.path.slice(prefix.length);
    if (!rest || rest.includes("/")) continue;
    const match = /^Database_(.+)$/.exec(rest);
    if (match) versions.add(match[1]);
  }
  return sortVersions([...versions]);
}

/** Numeric `X.Y` ordering, so 3.10 sorts above 3.9. */
export function sortVersions(versions) {
  return [...versions].sort((a, b) => {
    const [a1, a2] = a.split(".").map(Number);
    const [b1, b2] = b.split(".").map(Number);
    return (a1 - b1) || ((a2 || 0) - (b2 || 0)) || (a < b ? -1 : a > b ? 1 : 0);
  });
}

/**
 * What the change means for ZZMM. `portRequired` is the headline: only a
 * human-reviewed Rust change can let ZZMM use different fixer behavior.
 */
export function summarize(files) {
  const byKind = { [KIND.catalog]: 0, [KIND.fixData]: 0, [KIND.fixerCode]: 0, [KIND.other]: 0 };
  for (const file of files) byKind[file.kind] += 1;

  const fixerCodeChanged = byKind[KIND.fixerCode] > 0;
  const fixDataChanged = byKind[KIND.fixData] > 0;
  const catalogChanged = byKind[KIND.catalog] > 0;

  return {
    byKind,
    fixerCodeChanged,
    fixDataChanged,
    catalogChanged,
    portRequired: fixerCodeChanged,
    regenerationRequired: fixDataChanged,
    dataOnly: !fixerCodeChanged,
    catalogOnly: catalogChanged && !fixerCodeChanged && !fixDataChanged && byKind[KIND.other] === 0,
  };
}

/** Bundled provenance from `src-tauri/assets/zzz-mod-fixer/NOTICE.md`. */
export function parseBundledNotice(text) {
  const source = typeof text === "string" ? text : "";
  const ref = /Commit the asset was generated from:\s*`([0-9a-f]{40})`/.exec(source);
  const date = /\((\d{4}-\d{2}-\d{2}),\s*game version\s*([^)]+)\)/.exec(source);
  return {
    revision: ref ? ref[1] : null,
    date: date ? date[1] : null,
    gameVersion: date ? date[2].trim() : null,
  };
}

/**
 * Decide whether this run should open a pull request. A revision is reported
 * once: the recorded state blocks a repeat, and a branch/PR that already exists
 * (open, closed or merged) blocks a duplicate for the same revision.
 */
export function decideAction({ headRevision, recordedRevision, existingPr, openWatchPr }) {
  if (!headRevision) return { action: "none", reason: "no upstream revision available" };
  if (recordedRevision === headRevision) {
    return { action: "none", reason: `revision ${shortSha(headRevision)} is already recorded` };
  }
  if (existingPr) {
    return {
      action: "none",
      reason: `revision ${shortSha(headRevision)} already has PR #${existingPr.number} (${existingPr.state})`,
    };
  }
  if (openWatchPr) {
    // One reviewable PR at a time: if upstream keeps moving, the next run
    // reports the newer revision once the pending one is merged or closed.
    return {
      action: "none",
      reason: `watch PR #${openWatchPr.number} is still open; not stacking another`,
    };
  }
  return { action: "create", reason: `new upstream revision ${shortSha(headRevision)}` };
}

export function watchBranchName(headRevision, prefix = "chore/fixer-upstream-watch") {
  return `${prefix}-${shortSha(headRevision, 12)}`;
}

export function reportPath(headRevision, isoDate) {
  const day = (isoDate || "").slice(0, 10) || "undated";
  return `docs/upstream-watch/${day}-${shortSha(headRevision, 12)}.md`;
}

export function commitUrl(repo, revision) {
  return `https://github.com/${repo}/commit/${revision}`;
}

export function treeUrl(repo, branch) {
  return `https://github.com/${repo}/tree/${branch}`;
}

export function commitsUrl(repo, branch) {
  return `https://github.com/${repo}/commits/${branch}`;
}

/**
 * Render the reviewable report. Pure: every input is passed in, so the tests
 * pin the exact verdict wording and the "nothing changes automatically" line.
 */
export function renderReport(model) {
  const {
    repo,
    branch,
    head,
    base,
    bundled,
    diff,
    catalogs,
    generatedAt,
    workflowUrl,
    runUrl,
  } = model;

  const summary = summarize(Array.isArray(diff.files) ? diff.files : []);
  const lines = [];

  lines.push(`# Upstream fixer change: \`${repo}@${shortSha(head.revision)}\``);
  lines.push("");
  lines.push(
    `Generated ${generatedAt} by \`.github/workflows/fixer-upstream-watch.yml\`. Metadata only: ` +
      "no upstream file content was downloaded and no upstream code was run.",
  );
  lines.push("");
  lines.push("## Nothing here changes fixer behavior");
  lines.push("");
  lines.push(
    "The fixer keeps using the compiled `src-tauri/assets/zzz-mod-fixer/database.json` " +
      "(`include_str!`, offline). This report, the state file and the pull request it belongs to " +
      "do not edit that database, the Rust engine, or anything a scan/apply reads. A hash-catalog " +
      "change on its own never changes what the fixer does. Only a reviewed port can.",
  );
  lines.push("");
  lines.push("## Verdict");
  lines.push("");
  lines.push(
    summary.fixerCodeChanged
      ? "- **Upstream fixer code changed: yes.** A reviewed Rust port is required before ZZMM can use this revision."
      : "- **Upstream fixer code changed: no.** No Rust port is implied by this revision.",
  );
  lines.push(
    summary.fixDataChanged
      ? "- **Fix data changed: yes.** Porting means regenerating `database.json` in a reviewed offline checkout (the generator executes those modules) and running `cargo test --manifest-path src-tauri/Cargo.toml fixer`."
      : "- **Fix data changed: no.**",
  );
  lines.push(
    summary.catalogChanged
      ? "- **Hash catalog changed: yes.** The catalog is a raw current-hash inventory; upstream's own tools never read it and it cannot drive fixes. It is not a drop-in for `database.json`."
      : "- **Hash catalog changed: no.**",
  );
  lines.push("");
  lines.push("## Revisions");
  lines.push("");
  lines.push("| | Revision | Date | Link |");
  lines.push("| --- | --- | --- | --- |");
  lines.push(
    `| New upstream \`${branch}\` head | \`${shortSha(head.revision, 40)}\` | ${head.date} | [commit](${commitUrl(repo, head.revision)}) |`,
  );
  if (base && base.available) {
    lines.push(
      `| Previously reported | \`${shortSha(base.revision, 40)}\` | ${base.date ?? "unknown"} | [commit](${commitUrl(repo, base.revision)}) |`,
    );
  } else {
    lines.push(
      `| Previously reported | \`${shortSha(base?.revision ?? "unavailable", 40)}\` | ${base?.date ?? "unknown"} | ${
        base?.error ? `unavailable (${base.error})` : "unavailable"
      } |`,
    );
  }
  if (bundled?.revision) {
    lines.push(
      `| Bundled database | \`${bundled.revision}\` | ${bundled.date ?? "unknown"} | [commit](${commitUrl(repo, bundled.revision)}) (game ${bundled.gameVersion ?? "unknown"}) |`,
    );
  }
  lines.push("");
  lines.push(
    `Upstream links: [repository](https://github.com/${repo}) · [\`${branch}\` branch](${treeUrl(repo, branch)}) · ` +
      `[commits](${commitsUrl(repo, branch)})`,
  );
  if (runUrl) lines.push(`Watcher run: ${runUrl}`);
  lines.push("");

  lines.push("## Changed paths");
  lines.push("");
  if (!diff.available) {
    lines.push(
      `Diff against \`${shortSha(base?.revision ?? "", 12)}\` is unavailable: ${diff.error}. ` +
        "The revision above is still the change signal; re-baseline with a fresh reviewed port.",
    );
  } else if (diff.files.length === 0) {
    lines.push("No path-level differences were seen between the two trees.");
  } else {
    lines.push(
      `${diff.counts.total} path(s): ${diff.counts.added} added, ${diff.counts.modified} modified, ` +
        `${diff.counts.removed} removed — ${summary.byKind[KIND.fixData]} fix-data, ` +
        `${summary.byKind[KIND.catalog]} catalog, ${summary.byKind[KIND.fixerCode]} fixer-code, ` +
        `${summary.byKind[KIND.other]} other.`,
    );
    lines.push("");
    lines.push("| Path | Status | Bucket |");
    lines.push("| --- | --- | --- |");
    for (const file of diff.listed) {
      lines.push(`| \`${mdCell(file.path)}\` | ${file.status} | ${file.kind} |`);
    }
    if (diff.truncated) {
      lines.push("");
      lines.push(
        `_${diff.counts.total - diff.listed.length} further path(s) omitted; fetch ` +
          `\`/repos/${repo}/git/trees/${head.revision}?recursive=1\` for the full listing._`,
      );
    }
  }
  lines.push("");

  lines.push(`## Hash catalog (\`${CATALOG_RESOLUTION}\`)`);
  lines.push("");
  lines.push(`- Before: ${formatVersions(catalogs?.before)}`);
  lines.push(`- After: ${formatVersions(catalogs?.after)}`);
  lines.push(`- Added: ${formatVersions(catalogs?.added)}`);
  lines.push(`- Removed: ${formatVersions(catalogs?.removed)}`);
  lines.push("");
  lines.push("## What a reviewer does next");
  lines.push("");
  lines.push("1. Read the changed Python modules in a throwaway checkout; never copy or run them inside ZZMM.");
  lines.push("2. Port anything new to the Rust engine, then regenerate `database.json` and run `cargo test ... fixer` (see `docs/fixer-upstream.md`).");
  lines.push("3. Merge this report only as the record of the revision; it is not the port.");
  lines.push("");
  lines.push(
    "This pull request is generated and must never be auto-merged. Reviewed source ports are " +
      "separate, human-authored pull requests.",
  );
  if (workflowUrl) lines.push(`\nWorkflow: ${workflowUrl}`);
  lines.push("");

  return `${lines.join("\n")}`;
}

/** Upstream paths are untrusted text; keep one table cell per row. */
function mdCell(value) {
  return String(value ?? "")
    .replace(/`/g, "\\`")
    .replace(/\|/g, "\\|")
    .slice(0, 300);
}

function formatVersions(versions) {
  if (!Array.isArray(versions) || versions.length === 0) return "_(none)_";
  return versions.map((v) => `\`Database_${v}\``).join(", ");
}

function indexTree(entries) {
  const map = new Map();
  for (const entry of entries) {
    if (entry && typeof entry.path === "string") map.set(entry.path, entry);
  }
  return map;
}

/** Catalog version deltas between two sorted version lists. */
export function versionDelta(before = [], after = []) {
  const from = new Set(before);
  const to = new Set(after);
  return {
    added: sortVersions(after.filter((v) => !from.has(v))),
    removed: sortVersions(before.filter((v) => !to.has(v))),
  };
}
