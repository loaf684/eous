import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, mkdirSync, copyFileSync, readFileSync, writeFileSync, existsSync, rmSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { tmpdir } from "node:os";
import { spawnSync } from "node:child_process";

import {
  CATALOG_RESOLUTION,
  KIND,
  MAX_LISTED_FILES,
  SHA_RE,
  assertMetadataUrl,
  catalogVersions,
  classifyPath,
  commitsUrl,
  decideAction,
  diffTrees,
  normalizeBranchPayload,
  normalizeTreePayload,
  parseBundledNotice,
  renderReport,
  reportPath,
  shortSha,
  sortVersions,
  summarize,
  versionDelta,
  watchBranchName,
  branchEndpoint,
  treeEndpoint,
} from "./lib/upstream-watch.mjs";

const REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const HERMETIC_ENV = { ...process.env, GITHUB_TOKEN: "", GH_TOKEN: "", GITHUB_STEP_SUMMARY: "" };

const SHA_A = "a".repeat(40);
const SHA_B = "b".repeat(40);
const SHA_C = "c".repeat(40);
const SHA_D = "d".repeat(40);
const HEAD = "1".repeat(40);
const BASE = "2".repeat(40);

const branchPayload = (revision = HEAD, name = "gui-version") => ({
  name,
  commit: { sha: revision, commit: { committer: { date: "2026-11-29T05:00:00Z" } } },
});

const treeEntries = (entries) => entries;

const blob = (path, sha) => ({ path, type: "blob", sha });
const tree = (path, sha) => ({ path, type: "tree", sha });

function fixtureModel(overrides = {}) {
  const baseEntries = treeEntries([
    blob("Source Codes/Assets/PlayerCharacterPYData/Alice.py", SHA_A),
    tree("Source Codes/ZZZHashIDCharactersDatabase/2048p/Database_3.0", SHA_B),
    blob("Source Codes/zzz-mod-fixer.py", SHA_A),
  ]);
  const headEntries = treeEntries([
    blob("Source Codes/Assets/PlayerCharacterPYData/Alice.py", SHA_C),
    blob("Source Codes/Assets/PlayerCharacterPYData/NewAgent.py", SHA_D),
    tree("Source Codes/ZZZHashIDCharactersDatabase/2048p/Database_3.0", SHA_B),
    tree("Source Codes/ZZZHashIDCharactersDatabase/2048p/Database_3.1", SHA_D),
    blob("Source Codes/zzz-mod-fixer.py", SHA_A),
    blob("Source Codes/zzz-mod-fixer-gui.py", SHA_C),
  ]);
  const diff = { available: true, ...diffTrees(baseEntries, headEntries) };
  const before = catalogVersions(baseEntries, CATALOG_RESOLUTION);
  const after = catalogVersions(headEntries, CATALOG_RESOLUTION);
  return {
    repo: "Vonksdesu/ZZZ-Mod-Fixer",
    branch: "gui-version",
    head: { revision: HEAD, date: "2026-11-29T05:00:00Z" },
    base: { revision: BASE, date: "2026-11-21T14:34:57Z", available: true },
    bundled: { revision: SHA_A, date: "2026-11-21", gameVersion: "3.0" },
    diff,
    catalogs: { before, after, ...versionDelta(before, after) },
    generatedAt: "2026-11-29T06:17:00Z",
    workflowUrl: "https://github.com/loaf684/zzmm/blob/main/.github/workflows/fixer-upstream-watch.yml",
    runUrl: "https://github.com/loaf684/zzmm/actions/runs/1",
    ...overrides,
  };
}

test("classifyPath separates fixer code from fix data and hash catalogs", () => {
  assert.equal(classifyPath("Source Codes/Assets/PlayerCharacterPYData/Alice.py"), KIND.fixData);
  assert.equal(classifyPath("Source Codes/ZZZHashIDCharactersDatabase/2048p/Database_3.1/x.json"), KIND.catalog);
  assert.equal(classifyPath("Source Codes/zzz-mod-fixer.py"), KIND.fixerCode);
  assert.equal(classifyPath("Source Codes/Config/config.json"), KIND.fixerCode);
  assert.equal(classifyPath("Source Codes/zzz-mod-fixer-gui.spec"), KIND.fixerCode);
  // Guide text, icons, a .gitignore and directory entries are not code: they
  // must not force a Rust port.
  assert.equal(classifyPath("Source Codes/Assets/Guide/GUIDES.md"), KIND.other);
  assert.equal(classifyPath("Source Codes/Assets/Icons/refresh.png"), KIND.other);
  assert.equal(classifyPath("Source Codes/.gitignore"), KIND.other);
  assert.equal(classifyPath("Source Codes/Assets"), KIND.other);
  assert.equal(classifyPath("Source Codes/Assets", "tree"), KIND.other);
  assert.equal(classifyPath("Source Codes/ZZZHashIDCharactersDatabase/2048p/Database_3.1", "tree"), KIND.catalog);
  assert.equal(classifyPath("README.md"), KIND.other);
  assert.equal(classifyPath(""), KIND.other);
  assert.equal(classifyPath(null), KIND.other);
});

test("normalizeBranchPayload accepts a real shape and rejects drift", () => {
  assert.deepEqual(normalizeBranchPayload(branchPayload(), "gui-version"), {
    revision: HEAD,
    date: "2026-11-29T05:00:00Z",
  });
  assert.throws(() => normalizeBranchPayload(branchPayload(HEAD, "main"), "gui-version"), /expected branch/);
  assert.throws(() => normalizeBranchPayload(branchPayload("not-a-sha"), "gui-version"), /40-character hex/);
  assert.throws(
    () => normalizeBranchPayload({ name: "gui-version", commit: { sha: HEAD } }, "gui-version"),
    /commit date/,
  );
  assert.ok(SHA_RE.test(HEAD));
});

test("normalizeTreePayload bounds and validates listings", () => {
  const entries = normalizeTreePayload({
    truncated: false,
    tree: [
      { path: "Source Codes/zzz-mod-fixer.py", type: "blob", sha: SHA_A, size: 10 },
      { path: "Source Codes/Assets", type: "tree", sha: SHA_B },
      { path: "submodule", type: "commit", sha: SHA_C },
      { path: "no-sha", type: "blob" },
    ],
  });
  assert.equal(entries.length, 2);
  assert.throws(() => normalizeTreePayload({ tree: "nope" }), /not a git tree/);
  assert.throws(() => normalizeTreePayload({ tree: [] }), /no usable entries/);
});

test("diffTrees reports added, removed and modified paths without content", () => {
  const base = [blob("a.py", SHA_A), blob("b.py", SHA_A), tree("Catalog", SHA_B)];
  const head = [blob("a.py", SHA_C), blob("c.py", SHA_D), tree("Catalog", SHA_B)];
  const diff = diffTrees(base, head);
  assert.deepEqual(
    diff.files.map((file) => [file.path, file.status]),
    [
      ["a.py", "modified"],
      ["b.py", "removed"],
      ["c.py", "added"],
    ],
  );
  assert.deepEqual(diff.counts, { added: 1, modified: 1, removed: 1, total: 3 });
  assert.equal(diff.truncated, false);
});

test("diffTrees truncates long listings and keeps counts complete", () => {
  const base = [];
  const head = Array.from({ length: MAX_LISTED_FILES + 7 }, (_, index) => blob(`f-${index}.py`, SHA_A));
  const diff = diffTrees(base, head);
  assert.equal(diff.files.length, MAX_LISTED_FILES + 7);
  assert.equal(diff.listed.length, MAX_LISTED_FILES);
  assert.equal(diff.truncated, true);
  assert.equal(diff.counts.total, MAX_LISTED_FILES + 7);
});

test("catalogVersions only reads the maintained resolution and sorts numerically", () => {
  const entries = [
    tree("Source Codes/ZZZHashIDCharactersDatabase/2048p/Database_3.9", SHA_A),
    tree("Source Codes/ZZZHashIDCharactersDatabase/2048p/Database_3.10", SHA_B),
    tree("Source Codes/ZZZHashIDCharactersDatabase/2048p/Database_2.8", SHA_C),
    tree("Source Codes/ZZZHashIDCharactersDatabase/1024p/Database_9.9", SHA_D),
    blob("Source Codes/ZZZHashIDCharactersDatabase/2048p/README.md", SHA_A),
  ];
  assert.deepEqual(catalogVersions(entries), ["2.8", "3.9", "3.10"]);
  assert.deepEqual(sortVersions(["3.10", "3.9", "3.0"]), ["3.0", "3.9", "3.10"]);
  assert.deepEqual(versionDelta(["2.8", "3.0"], ["3.0", "3.1"]), { added: ["3.1"], removed: ["2.8"] });
});

test("summarize ties the Rust-port verdict to fixer code only", () => {
  const catalogOnly = summarize([{ path: "x", status: "modified", kind: KIND.catalog }]);
  assert.equal(catalogOnly.portRequired, false);
  assert.equal(catalogOnly.catalogOnly, true);
  assert.equal(catalogOnly.dataOnly, true);

  const dataOnly = summarize([
    { path: "x", status: "modified", kind: KIND.fixData },
    { path: "y", status: "added", kind: KIND.catalog },
  ]);
  assert.equal(dataOnly.portRequired, false);
  assert.equal(dataOnly.regenerationRequired, true);
  assert.equal(dataOnly.catalogOnly, false);

  const code = summarize([{ path: "x", status: "modified", kind: KIND.fixerCode }]);
  assert.equal(code.portRequired, true);
  assert.equal(code.dataOnly, false);
  assert.equal(code.regenerationRequired, false);
});

test("decideAction reports each revision once", () => {
  assert.deepEqual(decideAction({ headRevision: HEAD, recordedRevision: HEAD, existingPr: null }), {
    action: "none",
    reason: `revision ${shortSha(HEAD)} is already recorded`,
  });
  assert.equal(
    decideAction({ headRevision: HEAD, recordedRevision: BASE, existingPr: { number: 12, state: "open" } }).action,
    "none",
  );
  const stacked = decideAction({
    headRevision: HEAD,
    recordedRevision: BASE,
    existingPr: null,
    openWatchPr: { number: 21, state: "open" },
  });
  assert.equal(stacked.action, "none");
  assert.match(stacked.reason, /not stacking another/);
  assert.equal(decideAction({ headRevision: HEAD, recordedRevision: null, existingPr: null }).action, "create");
});

test("watch helpers derive stable names and links", () => {
  assert.equal(watchBranchName(HEAD), `chore/fixer-upstream-watch-${HEAD.slice(0, 12)}`);
  assert.equal(reportPath(HEAD, "2026-11-29T06:17:00Z"), `docs/upstream-watch/2026-11-29-${HEAD.slice(0, 12)}.md`);
  assert.match(commitsUrl("o/r", "gui-version"), /^https:\/\/github\.com\/o\/r\/commits\/gui-version$/);
});

test("registering no upstream content endpoints is enforced", () => {
  const endpoints = [
    branchEndpoint("Vonksdesu/ZZZ-Mod-Fixer", "gui-version"),
    treeEndpoint("Vonksdesu/ZZZ-Mod-Fixer", HEAD),
  ];
  assert.deepEqual(endpoints, [
    "/repos/Vonksdesu/ZZZ-Mod-Fixer/branches/gui-version",
    `/repos/Vonksdesu/ZZZ-Mod-Fixer/git/trees/${HEAD}?recursive=1`,
  ]);
  for (const route of endpoints) {
    assert.ok(!route.includes("/contents/"), `${route} must be metadata only`);
    assert.ok(!route.includes("raw"), route);
  }
  assert.throws(() => assertMetadataUrl("https://raw.githubusercontent.com/o/r/main/x.py"), /refusing/);
  assert.throws(() => assertMetadataUrl("https://github.com/o/r/archive/refs/heads/main.zip"), /refusing/);
  assert.equal(
    assertMetadataUrl("https://api.github.com/repos/o/r/git/trees/abc?recursive=1"),
    "https://api.github.com/repos/o/r/git/trees/abc?recursive=1",
  );
});

test("renderReport states revisions, verdict, paths, catalogs and the no-auto-change rule", () => {
  const report = renderReport(fixtureModel());
  assert.match(report, /^# Upstream fixer change: `Vonksdesu\/ZZZ-Mod-Fixer@111111111111`/);
  assert.match(report, /New upstream `gui-version` head \| `1{40}` \| 2026-11-29T05:00:00Z/);
  assert.match(report, /Previously reported \| `2{40}`/);
  assert.match(report, /Bundled database \| `a{40}`/);
  assert.match(report, /Upstream fixer code changed: yes/);
  assert.match(report, /A reviewed Rust port is required/);
  assert.match(report, /Fix data changed: yes/);
  assert.match(report, /Hash catalog changed: yes/);
  assert.match(report, /Added: `Database_3\.1`/);
  assert.match(report, /`Source Codes\/zzz-mod-fixer-gui\.py` \| added \| fixer-code/);
  assert.match(report, /do not edit that database, the Rust engine, or anything a scan\/apply reads/);
  assert.match(report, /A hash-catalog change on its own never changes what the fixer does/);
  assert.match(report, /must never be auto-merged/);
  assert.match(report, /https:\/\/github\.com\/loaf684\/zzmm\/actions\/runs\/1/);
  assert.ok(!report.includes("download available"), "must not imply an update is downloadable");
});

test("renderReport keeps untrusted upstream paths inside one table cell", () => {
  const base = [];
  const head = [blob("Source Codes/weird`name|pipe.py", SHA_A)];
  const report = renderReport(fixtureModel({ diff: { available: true, ...diffTrees(base, head) } }));
  assert.match(report, /\| `Source Codes\/weird\\`name\\\|pipe\.py` \| added \| fixer-code \|/);
});

test("renderReport says catalog-only changes need no Rust port", () => {
  const baseEntries = [blob("Source Codes/Assets/PlayerCharacterPYData/Alice.py", SHA_A)];
  const headEntries = [
    blob("Source Codes/Assets/PlayerCharacterPYData/Alice.py", SHA_A),
    tree("Source Codes/ZZZHashIDCharactersDatabase/2048p/Database_3.1", SHA_B),
  ];
  const diff = { available: true, ...diffTrees(baseEntries, headEntries) };
  const report = renderReport(
    fixtureModel({
      diff,
      catalogs: { before: [], after: ["3.1"], added: ["3.1"], removed: [] },
      bundled: null,
    }),
  );
  assert.match(report, /Upstream fixer code changed: no/);
  assert.match(report, /Fix data changed: no/);
  assert.match(report, /Hash catalog changed: yes/);
  assert.match(report, /cannot drive fixes/);
});

test("renderReport explains an unavailable base diff instead of inventing one", () => {
  const report = renderReport(
    fixtureModel({
      base: { revision: BASE, date: null, available: false, error: `revision ${shortSha(BASE)} is no longer readable upstream` },
      diff: { available: false, error: `revision ${shortSha(BASE)} is no longer readable upstream`, files: [] },
    }),
  );
  assert.match(report, /Diff against `222222222222` is unavailable/);
  assert.match(report, /re-baseline with a fresh reviewed port/);
});

test("parseBundledNotice reads the pinned provenance it is meant to track", () => {
  const notice = readFileSync(join(REPO_ROOT, "src-tauri/assets/zzz-mod-fixer/NOTICE.md"), "utf8");
  const parsed = parseBundledNotice(notice);
  assert.match(parsed.revision ?? "", SHA_RE);
  assert.match(parsed.date ?? "", /^\d{4}-\d{2}-\d{2}$/);
  assert.match(parsed.gameVersion ?? "", /^\d+\.\d+$/);

  const generator = readFileSync(join(REPO_ROOT, "src-tauri/assets/zzz-mod-fixer/generate_database.py"), "utf8");
  const ref = /^REF = "([0-9a-f]{40})"/m.exec(generator)?.[1];
  assert.equal(parsed.revision, ref, "NOTICE commit and generate_database.py REF must agree");
});

test("offline fixture run writes a report and state, then reports no change", () => {
  const root = mkdtempSync(join(tmpdir(), "zzmm-watch-"));
  try {
    mkdirSync(join(root, "src-tauri/assets/zzz-mod-fixer"), { recursive: true });
    copyFileSync(
      join(REPO_ROOT, "src-tauri/assets/zzz-mod-fixer/NOTICE.md"),
      join(root, "src-tauri/assets/zzz-mod-fixer/NOTICE.md"),
    );
    const fixture = join(root, "fixture.json");
    writeFileSync(
      fixture,
      JSON.stringify({
        branch: branchPayload(),
        baseTree: {
          tree: [
            blob("Source Codes/Assets/PlayerCharacterPYData/Alice.py", SHA_A),
            tree("Source Codes/ZZZHashIDCharactersDatabase/2048p/Database_3.0", SHA_B),
          ],
        },
        headTree: {
          tree: [
            blob("Source Codes/Assets/PlayerCharacterPYData/Alice.py", SHA_C),
            tree("Source Codes/ZZZHashIDCharactersDatabase/2048p/Database_3.1", SHA_D),
            blob("Source Codes/zzz-mod-fixer-gui.py", SHA_C),
          ],
        },
      }),
    );

    const script = join(REPO_ROOT, "scripts/fixer-upstream-watch.mjs");
    const first = spawnSync(
      process.execPath,
      [script, "--root", root, "--fixture", fixture, "--base", BASE],
      { encoding: "utf8", env: HERMETIC_ENV },
    );
    assert.equal(first.status, 0, first.stderr);
    assert.match(first.stdout, /create \(new upstream revision 111111111111\)/);
    assert.match(first.stdout, /Upstream fixer code changed: yes/);

    const statePath = join(root, ".github/fixer-upstream-watch.json");
    assert.ok(existsSync(statePath), "state file written");
    const state = JSON.parse(readFileSync(statePath, "utf8"));
    assert.equal(state.lastSeenRevision, HEAD);
    assert.equal(state.bundledRevision, parseBundledNotice(readFileSync(join(root, "src-tauri/assets/zzz-mod-fixer/NOTICE.md"), "utf8")).revision);
    assert.ok(existsSync(join(root, state.lastReport)), "report file written from the state pointer");

    const second = spawnSync(
      process.execPath,
      [script, "--root", root, "--fixture", fixture],
      { encoding: "utf8", env: HERMETIC_ENV },
    );
    assert.equal(second.status, 0, second.stderr);
    assert.match(second.stdout, /none \(revision 111111111111 is already recorded\)/);
    assert.ok(!second.stdout.includes("dry run:"), "no second report push for the same revision");
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test("fixture without a token never needs network or writes to a PR", () => {
  const root = mkdtempSync(join(tmpdir(), "zzmm-watch-"));
  try {
    mkdirSync(join(root, "src-tauri/assets/zzz-mod-fixer"), { recursive: true });
    copyFileSync(
      join(REPO_ROOT, "src-tauri/assets/zzz-mod-fixer/NOTICE.md"),
      join(root, "src-tauri/assets/zzz-mod-fixer/NOTICE.md"),
    );
    const fixture = join(root, "fixture.json");
    writeFileSync(
      fixture,
      JSON.stringify({ branch: branchPayload(), headTree: { tree: [blob("README.md", SHA_A)] } }),
    );
    const result = spawnSync(
      process.execPath,
      [join(REPO_ROOT, "scripts/fixer-upstream-watch.mjs"), "--root", root, "--fixture", fixture],
      { encoding: "utf8", env: HERMETIC_ENV },
    );
    assert.equal(result.status, 0, result.stderr);
    assert.match(result.stdout, /dry run: wrote docs\/upstream-watch\//);
    assert.match(result.stdout, /no previously recorded revision/);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});