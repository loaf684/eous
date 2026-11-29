#!/usr/bin/env node
/**
 * Upstream fixer watcher.
 *
 * Notices when Vonksdesu/ZZZ-Mod-Fixer (tracked branch `gui-version`) moves and
 * opens exactly one reviewable ZZMM pull request that records the movement:
 * the report in `docs/upstream-watch/` plus the state file in `.github/`.
 *
 * Safety rules, enforced here and in `scripts/lib/upstream-watch.mjs`:
 * - GitHub *metadata* only: the tracked branch head and `git/trees?recursive=1`
 *   listings. No raw file, no blob, no upstream code is downloaded or run.
 * - `database.json`, the Rust engine and everything a scan/apply reads are never
 *   touched. A new hash catalog does not change fixer behavior.
 * - Never merges anything; never pushes to `main`.
 *
 * Run:  node scripts/fixer-upstream-watch.mjs [--dry-run] [--base <sha>]
 *                                                [--head <sha>] [--fixture <file>]
 * Docs: docs/fixer-upstream.md
 */

import { mkdir, readFile, writeFile } from "node:fs/promises";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import {
  CATALOG_RESOLUTION,
  SHA_RE,
  TRACKED_BRANCH,
  UPSTREAM_REPO,
  assertMetadataUrl,
  catalogVersions,
  decideAction,
  diffTrees,
  normalizeBranchPayload,
  normalizeTreePayload,
  parseBundledNotice,
  renderReport,
  reportPath,
  shortSha,
  versionDelta,
  watchBranchName,
  branchEndpoint,
  treeEndpoint,
} from "./lib/upstream-watch.mjs";

const DEFAULT_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const STATE_PATH = ".github/fixer-upstream-watch.json";
const NOTICE_PATH = "src-tauri/assets/zzz-mod-fixer/NOTICE.md";
const STATE_SCHEMA_VERSION = 1;
const MAX_PR_BODY = 60000;

function parseArgs(argv) {
  const options = {
    dryRun: false,
    repo: UPSTREAM_REPO,
    branch: TRACKED_BRANCH,
    base: null,
    head: null,
    fixture: null,
    root: DEFAULT_ROOT,
    prBranchPrefix: "chore/fixer-upstream-watch",
    apiUrl: process.env.GITHUB_API_URL || "https://api.github.com",
    token: process.env.GITHUB_TOKEN || process.env.GH_TOKEN || "",
    target: process.env.GITHUB_REPOSITORY || "loaf684/zzmm",
    targetBase: "main",
  };
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    const value = () => {
      const next = argv[i + 1];
      if (next === undefined || next.startsWith("--")) throw new Error(`${arg} needs a value`);
      i += 1;
      return next;
    };
    switch (arg) {
      case "--dry-run": options.dryRun = true; break;
      case "--repo": options.repo = value(); break;
      case "--branch": options.branch = value(); break;
      case "--base": options.base = value(); break;
      case "--head": options.head = value(); break;
      case "--fixture": options.fixture = value(); options.dryRun = true; break;
      case "--api-url": options.apiUrl = value(); break;
      case "--root": options.root = resolve(value()); break;
      case "--target": options.target = value(); break;
      case "--target-base": options.targetBase = value(); break;
      case "--pr-branch-prefix": options.prBranchPrefix = value(); break;
      case "--help":
      case "-h":
        console.log(
          "usage: node scripts/fixer-upstream-watch.mjs [--dry-run] [--base <40-hex>] [--head <40-hex>] [--fixture file]",
        );
        process.exit(0);
        break;
      default:
        throw new Error(`unknown argument ${arg}`);
    }
  }
  return options;
}

/** Bounded GitHub REST call. Metadata in, JSON out; nothing is executed. */
async function api(options, route, { method = "GET", body = null, maxBytes = 8 * 1024 * 1024 } = {}) {
  const url = assertMetadataUrl(route.startsWith("http") ? route : `${options.apiUrl}${route}`);
  const headers = {
    Accept: "application/vnd.github+json",
    "X-GitHub-Api-Version": "2022-11-28",
    "User-Agent": "zzmm-fixer-upstream-watch",
  };
  if (options.token) headers.Authorization = `Bearer ${options.token}`;
  if (body !== null) headers["Content-Type"] = "application/json";

  let response;
  try {
    response = await fetch(url, { method, headers, body: body === null ? undefined : JSON.stringify(body) });
  } catch (error) {
    throw new Error(`GitHub could not be reached (${method} ${route}): ${error.message}`);
  }

  const bytes = new Uint8Array(await response.arrayBuffer());
  if (bytes.byteLength > maxBytes) {
    throw new Error(`GitHub returned ${bytes.byteLength} bytes for ${route}; limit is ${maxBytes}`);
  }
  const text = new TextDecoder().decode(bytes);

  if (!response.ok) {
    let detail = text.slice(0, 300);
    try {
      detail = JSON.parse(text).message || detail;
    } catch {
      /* keep the raw prefix */
    }
    const hint =
      response.status === 403 || response.status === 429
        ? " (rate limit or access policy; check GITHUB_TOKEN and its permissions)"
        : "";
    throw new Error(`GitHub ${response.status} for ${method} ${route}: ${detail}${hint}`);
  }

  if (text.trim() === "") return null;
  try {
    return JSON.parse(text);
  } catch (error) {
    throw new Error(`GitHub returned non-JSON for ${route}: ${error.message}`);
  }
}

async function readJsonIfPresent(path) {
  try {
    return JSON.parse(await readFile(path, "utf8"));
  } catch (error) {
    if (error.code === "ENOENT") return null;
    if (error instanceof SyntaxError) {
      console.warn(`::warning::ignoring unreadable ${path}: ${error.message}`);
      return null;
    }
    throw error;
  }
}

function unavailableDiff(error) {
  return {
    available: false,
    error,
    files: [],
    listed: [],
    truncated: false,
    counts: { added: 0, modified: 0, removed: 0, total: 0 },
    byKind: { catalog: 0, "fix-data": 0, "fixer-code": 0, other: 0 },
  };
}

function runUrl() {
  const { GITHUB_SERVER_URL, GITHUB_REPOSITORY, GITHUB_RUN_ID } = process.env;
  if (!GITHUB_SERVER_URL || !GITHUB_REPOSITORY || !GITHUB_RUN_ID) return null;
  return `${GITHUB_SERVER_URL}/${GITHUB_REPOSITORY}/actions/runs/${GITHUB_RUN_ID}`;
}

async function main() {
  const options = parseArgs(process.argv.slice(2));
  const statePath = join(options.root, STATE_PATH);
  const state = (await readJsonIfPresent(statePath)) ?? { version: STATE_SCHEMA_VERSION };
  const notice = await readFile(join(options.root, NOTICE_PATH), "utf8").catch(() => "");
  const bundled = parseBundledNotice(notice);

  // Resolve the upstream revision: metadata only, either from a fixture (tests),
  // an explicit override, or the tracked branch head.
  let head;
  let baseEntries = null;
  let headEntries = null;
  let fixtureNote = "";
  if (options.fixture) {
    const fixture = JSON.parse(await readFile(options.fixture, "utf8"));
    head = normalizeBranchPayload(fixture.branch, options.branch);
    baseEntries = fixture.baseTree ? normalizeTreePayload(fixture.baseTree) : null;
    headEntries = normalizeTreePayload(fixture.headTree);
    fixtureNote = ` (offline fixture ${options.fixture})`;
  } else {
    if (options.head) {
      if (!SHA_RE.test(options.head)) throw new Error("--head must be a 40-character hex revision");
      head = { revision: options.head, date: "not fetched" };
    } else {
      head = normalizeBranchPayload(await api(options, branchEndpoint(options.repo, options.branch)), options.branch);
    }
    headEntries = normalizeTreePayload(await api(options, treeEndpoint(options.repo, head.revision)));
  }

  const baseRevision = options.base || state.lastSeenRevision || null;
  if (options.fixture) {
    /* base tree came from the fixture */
  } else if (baseRevision && SHA_RE.test(baseRevision)) {
    try {
      baseEntries = normalizeTreePayload(await api(options, treeEndpoint(options.repo, baseRevision)));
    } catch (error) {
      console.warn(`::warning::could not read the previously recorded revision: ${error.message}`);
    }
  }

  const diff = baseEntries
    ? { available: true, ...diffTrees(baseEntries, headEntries) }
    : unavailableDiff(
        baseRevision
          ? `revision ${shortSha(baseRevision)} is no longer readable upstream`
          : "no previously recorded revision",
      );

  const before = baseEntries ? catalogVersions(baseEntries, CATALOG_RESOLUTION) : [];
  const after = catalogVersions(headEntries, CATALOG_RESOLUTION);
  const catalogs = { before, after, ...versionDelta(before, after) };

  const prBranch = watchBranchName(head.revision, options.prBranchPrefix);
  const existingPr = await findExistingPr(options, prBranch);
  const openWatchPr = existingPr ? null : await findOpenWatchPr(options, options.prBranchPrefix);
  const decision = decideAction({
    headRevision: head.revision,
    recordedRevision: state.lastSeenRevision ?? null,
    existingPr,
    openWatchPr,
  });

  const generatedAt = new Date().toISOString().replace(/\.\d{3}Z$/, "Z");
  const report = renderReport({
    repo: options.repo,
    branch: options.branch,
    head,
    base: {
      revision: baseRevision,
      date: state.lastSeenCommitDate ?? state.lastSeenAt ?? null,
      available: Boolean(baseEntries),
      error: diff.error,
    },
    bundled,
    diff,
    catalogs,
    generatedAt,
    workflowUrl: `${(process.env.GITHUB_SERVER_URL || "https://github.com")}/${options.target}/blob/${options.targetBase}/.github/workflows/fixer-upstream-watch.yml`,
    runUrl: runUrl(),
  });

  const reportFile = join(options.root, reportPath(head.revision, generatedAt));
  await mkdir(dirname(reportFile), { recursive: true });
  await writeFile(reportFile, report, "utf8");

  const nextState = {
    version: STATE_SCHEMA_VERSION,
    repo: options.repo,
    trackedBranch: options.branch,
    lastSeenRevision: head.revision,
    lastSeenAt: generatedAt,
    lastSeenCommitDate: head.date,
    bundledRevision: bundled.revision,
    lastReport: reportPath(head.revision, generatedAt),
    lastPrNumber: existingPr?.number ?? openWatchPr?.number ?? state.lastPrNumber ?? null,
  };
  await mkdir(dirname(statePath), { recursive: true });
  await writeFile(statePath, `${JSON.stringify(nextState, null, 2)}\n`, "utf8");

  const summary =
    `fixer upstream watch${fixtureNote}: ${options.branch}@${shortSha(head.revision)}; ` +
    `${diff.counts.total} changed path(s); catalog ${after[after.length - 1] ?? "unknown"}; ${decision.action} (${decision.reason})`;
  console.log(summary);
  await appendStepSummary(`## Fixer upstream watch\n\n- ${summary}\n- report: \`${nextState.lastReport}\`\n`);
  if (decision.action === "none") {
    console.log(report);
    return;
  }

  if (options.dryRun) {
    console.log(`dry run: wrote ${nextState.lastReport} and ${STATE_PATH}; no branch or pull request was created`);
    console.log(report);
    return;
  }

  if (!options.token) {
    throw new Error("GITHUB_TOKEN is required to open the pull request; use --dry-run for a local report");
  }

  await publish(options, {
    head,
    prBranch,
    report,
    reportFile: nextState.lastReport,
    stateJson: `${JSON.stringify(nextState, null, 2)}\n`,
  });
}

async function findExistingPr(options, prBranch) {
  if (options.fixture && !options.token) return null;
  const [owner] = options.target.split("/");
  try {
    const pulls = await api(
      options,
      `/repos/${options.target}/pulls?state=all&head=${encodeURIComponent(`${owner}:${prBranch}`)}&per_page=10`,
    );
    if (!Array.isArray(pulls) || pulls.length === 0) return null;
    const newest = pulls[0];
    return { number: newest.number, state: newest.state, url: newest.html_url };
  } catch (error) {
    // A failed lookup must not silently create a duplicate pull request.
    throw new Error(`could not list existing watch pull requests: ${error.message}`);
  }
}

async function findOpenWatchPr(options, prefix) {
  if (options.fixture && !options.token) return null;
  try {
    const pulls = await api(options, `/repos/${options.target}/pulls?state=open&per_page=100`);
    if (!Array.isArray(pulls)) return null;
    const found = pulls.find((pull) => typeof pull?.head?.ref === "string" && pull.head.ref.startsWith(prefix));
    return found ? { number: found.number, state: "open", url: found.html_url } : null;
  } catch (error) {
    throw new Error(`could not list open watch pull requests: ${error.message}`);
  }
}

/** Push one commit to a per-revision branch and open its pull request. */
async function publish(options, { head, prBranch, report, reportFile, stateJson }) {
  const baseRef = await api(options, `/repos/${options.target}/git/ref/heads/${options.targetBase}`);
  const baseSha = baseRef?.object?.sha;
  if (typeof baseSha !== "string" || !SHA_RE.test(baseSha)) {
    throw new Error(`could not resolve ${options.targetBase} to a commit`);
  }
  const baseCommit = await api(options, `/repos/${options.target}/git/commits/${baseSha}`);
  const baseTree = baseCommit?.tree?.sha;
  if (typeof baseTree !== "string") throw new Error("could not resolve the base tree");

  const reportBlob = await api(options, `/repos/${options.target}/git/blobs`, {
    method: "POST",
    body: { content: report, encoding: "utf-8" },
  });
  const stateBlob = await api(options, `/repos/${options.target}/git/blobs`, {
    method: "POST",
    body: { content: stateJson, encoding: "utf-8" },
  });

  const tree = await api(options, `/repos/${options.target}/git/trees`, {
    method: "POST",
    body: {
      base_tree: baseTree,
      tree: [
        { path: reportFile, mode: "100644", type: "blob", sha: reportBlob.sha },
        { path: STATE_PATH, mode: "100644", type: "blob", sha: stateBlob.sha },
      ],
    },
  });

  const title = `Fixer upstream watch: ${options.branch}@${shortSha(head.revision, 12)}`;
  const commit = await api(options, `/repos/${options.target}/git/commits`, {
    method: "POST",
    body: {
      message:
        `${title}\n\n` +
        "Metadata-only record of an upstream revision change; the bundled database and Rust engine are untouched.\n" +
        `Report: ${reportFile}`,
      tree: tree.sha,
      parents: [baseSha],
    },
  });

  const refRoute = `/repos/${options.target}/git/refs/heads/${prBranch}`;
  const existingRef = await api(options, `/repos/${options.target}/git/ref/heads/${prBranch}`).catch(() => null);
  if (existingRef) {
    await api(options, refRoute, { method: "PATCH", body: { sha: commit.sha, force: true } });
  } else {
    await api(options, `/repos/${options.target}/git/refs`, {
      method: "POST",
      body: { ref: `refs/heads/${prBranch}`, sha: commit.sha },
    });
  }

  const body = [
    `Upstream ${options.repo}\`@${options.branch}\` moved to \`${head.revision}\`.`,
    "",
    "This pull request is generated by `.github/workflows/fixer-upstream-watch.yml` and only records the revision; it must never be auto-merged.",
    "",
    "---",
    "",
    report.slice(0, MAX_PR_BODY),
  ].join("\n");

  const pr = await api(options, `/repos/${options.target}/pulls`, {
    method: "POST",
    body: { title, head: prBranch, base: options.targetBase, body },
  });
  console.log(`opened pull request #${pr.number}: ${pr.html_url} (branch ${prBranch})`);
  await appendStepSummary(`- opened pull request [#${pr.number}](${pr.html_url})\n`);
}

async function appendStepSummary(text) {
  const target = process.env.GITHUB_STEP_SUMMARY;
  if (!target) return;
  try {
    await writeFile(target, text, { encoding: "utf8", flag: "a" });
  } catch (error) {
    console.warn(`::warning::could not write the step summary: ${error.message}`);
  }
}

main().catch((error) => {
  console.error(`::error::fixer upstream watch failed: ${error.message}`);
  process.exitCode = 1;
});
