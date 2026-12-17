import { useEffect, useState } from "react";
import {
  ArrowDownToLine,
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  ExternalLink,
  FileArchive,
  Loader2,
  RefreshCw,
  X,
} from "lucide-react";
import { useNavigate } from "react-router-dom";

import { Button } from "@/components/ui/Button";
import { Panel } from "@/components/ui/Panel";
import { cn } from "@/lib/cn";
import { formatBytes, formatDate } from "@/lib/format";
import { useDownloadStore } from "@/store/download";
import { useUpdatesStore } from "@/store/updates";
import type { UpdateInfo } from "@/types/gamebanana";

interface UpdatesPanelProps {
  /** False while no mods folder is linked; the panel stays hidden. */
  enabled: boolean;
}

/**
 * Compares the `.zzmm.json` file IDs of GameBanana-installed mods with the
 * latest file on the site. Updating downloads the new file, installs it as a new
 * folder and disables the old one (nothing is deleted).
 */
export function UpdatesPanel({ enabled }: UpdatesPanelProps) {
  const result = useUpdatesStore((state) => state.result);
  const isChecking = useUpdatesStore((state) => state.isChecking);
  const error = useUpdatesStore((state) => state.error);
  const check = useUpdatesStore((state) => state.check);

  const jobs = useDownloadStore((state) => state.jobs);
  const install = useDownloadStore((state) => state.install);
  const cancel = useDownloadStore((state) => state.cancel);
  const navigate = useNavigate();

  const [expandedKeys, setExpandedKeys] = useState<Record<string, boolean>>({});
  const [selectedFileByMod, setSelectedFileByMod] = useState<
    Record<string, number>
  >({});

  // One background check per session, not on every render.
  useEffect(() => {
    if (!enabled) return;
    const store = useUpdatesStore.getState();
    if (!store.result && !store.isChecking) void store.check();
  }, [enabled]);

  if (!enabled || (!result && !isChecking && !error)) return null;

  const updates = result?.updates.filter((item) => item.hasUpdate) ?? [];
  const failures = result?.updates.filter((item) => item.error) ?? [];

  const chosenFileId = (item: UpdateInfo): number | null =>
    selectedFileByMod[item.folderName] ?? item.latestFileId;

  const toggleExpanded = (folderName: string) => {
    setExpandedKeys((current) => ({
      ...current,
      [folderName]: !current[folderName],
    }));
  };

  const updateOne = async (item: UpdateInfo) => {
    const fileId = chosenFileId(item);
    const installed = await install({
      modId: item.modId,
      name: item.name,
      fileId,
      replaceFolder: item.folderName,
    });

    if (installed) await check();
  };

  const updateAll = async () => {
    const targets = updates
      .map((item) => ({ item, fileId: chosenFileId(item) }))
      .filter((entry) => entry.fileId !== null);
    if (targets.length === 0) return;

    await Promise.all(
      targets.map(({ item, fileId }) =>
        install({
          modId: item.modId,
          name: item.name,
          fileId,
          replaceFolder: item.folderName,
        }),
      ),
    );
    await check();
  };

  const anyBusy = Object.keys(jobs).length > 0;

  return (
    <Panel
      eyebrow="GameBanana link"
      title={
        isChecking
          ? "Checking for updates…"
          : updates.length > 0
            ? `${updates.length} update${updates.length === 1 ? "" : "s"} available`
            : "Mods are up to date"
      }
      description={
        result
          ? `${result.checked} linked mod${result.checked === 1 ? "" : "s"} compared against GameBanana's latest files.`
          : "Comparing installed file IDs with GameBanana."
      }
      action={
        <div className="flex items-center gap-1.5">
          {updates.length > 1 ? (
            <Button
              size="sm"
              variant="primary"
              disabled={isChecking || anyBusy}
              onClick={() => void updateAll()}
            >
              <ArrowDownToLine className="h-3.5 w-3.5" aria-hidden />
              Update all
            </Button>
          ) : null}
          <Button
            size="sm"
            variant="outline"
            loading={isChecking}
            onClick={() => void check()}
          >
            <RefreshCw className="h-3.5 w-3.5" aria-hidden />
            Check again
          </Button>
        </div>
      }
    >
      {error ? (
        <p className="text-xs leading-relaxed text-hot-400">{error}</p>
      ) : null}

      {isChecking && !result ? (
        <p className="flex items-center gap-2 text-xs text-zinc-500">
          <Loader2 className="h-3.5 w-3.5 animate-spin text-acid-400" aria-hidden />
          Reading GameBanana…
        </p>
      ) : null}

      {updates.length === 0 && result && !error ? (
        <p className="flex items-center gap-2 text-xs text-zinc-500">
          <CheckCircle2 className="h-3.5 w-3.5 text-acid-400" aria-hidden />
          {result.checked === 0
            ? "No mods are linked to GameBanana yet. Install one from Browse to enable update checks."
            : "Every linked mod already has the latest published file."}
        </p>
      ) : null}

      {updates.length > 0 ? (
        <ul className="space-y-2">
          {updates.map((item) => {
            const job = jobs[item.modId];
            const busyHere = Boolean(job);
            const expanded = Boolean(expandedKeys[item.folderName]);
            const activeFileId = chosenFileId(item);
            const hasDetails =
              Boolean(item.latestChangelog) ||
              Boolean(item.latestFileDescription) ||
              item.files.length > 0;

            return (
              <li
                key={item.folderName}
                className="rounded-lg border border-ink-700/80 bg-ink-850/60 px-3 py-2.5"
              >
                <div className="flex flex-wrap items-center justify-between gap-3">
                  <div className="min-w-0 flex-1">
                    <p className="truncate font-display text-xs font-semibold text-zinc-100">
                      {item.name}
                    </p>
                    <p className="mt-0.5 truncate font-mono text-[10px] text-zinc-500">
                      {item.folderName}
                    </p>
                    <p className="mt-0.5 flex flex-wrap items-center gap-x-2 gap-y-0.5 font-mono text-[10px] text-zinc-600">
                      <span>
                        <span className="text-zinc-400">
                          {item.installedVersion ?? "installed"}
                        </span>
                        {" → "}
                        <span className="text-acid-300">
                          {item.latestVersion ?? "latest file"}
                        </span>
                      </span>
                      {item.latestFileName ? (
                        <span className="truncate text-zinc-500" title={item.latestFileName}>
                          · {item.latestFileName}
                        </span>
                      ) : null}
                      {item.latestFileSize ? (
                        <span className="text-zinc-500">
                          ({formatBytes(item.latestFileSize)})
                        </span>
                      ) : null}
                      {item.latestFileDate ? (
                        <span className="text-zinc-600">
                          · {formatDate(item.latestFileDate)}
                        </span>
                      ) : null}
                    </p>
                  </div>

                  <div className="flex items-center gap-1.5">
                    {hasDetails ? (
                      <Button
                        size="sm"
                        variant="ghost"
                        onClick={() => toggleExpanded(item.folderName)}
                        aria-expanded={expanded}
                      >
                        {expanded ? (
                          <ChevronUp className="h-3.5 w-3.5" aria-hidden />
                        ) : (
                          <ChevronDown className="h-3.5 w-3.5" aria-hidden />
                        )}
                        Notes &amp; files
                      </Button>
                    ) : null}
                    <Button
                      size="sm"
                      variant="primary"
                      loading={busyHere}
                      disabled={busyHere || activeFileId === null}
                      onClick={() => void updateOne(item)}
                    >
                      <ArrowDownToLine className="h-3.5 w-3.5" aria-hidden />
                      Update
                    </Button>
                    {busyHere ? (
                      <Button
                        size="sm"
                        variant="ghost"
                        onClick={() => void cancel(item.modId)}
                        disabled={job?.cancelling ?? false}
                      >
                        <X className="h-3.5 w-3.5" aria-hidden />
                        {job?.cancelling ? "Cancelling..." : "Cancel"}
                      </Button>
                    ) : null}
                  </div>
                </div>

                {expanded ? (
                  <div className="mt-2.5 space-y-2.5 border-t border-ink-800/80 pt-2.5">
                    <div className="space-y-1">
                      <div className="flex items-center justify-between gap-2">
                        <p className="font-mono text-[10px] uppercase tracking-[0.14em] text-zinc-500">
                          Changelog &amp; release notes
                        </p>
                        <button
                          type="button"
                          onClick={() => navigate(`/browse/${item.modId}`)}
                          className="inline-flex items-center gap-1 text-[10px] text-acid-300 transition-colors hover:text-acid-200"
                        >
                          Open mod page
                          <ExternalLink className="h-3 w-3" aria-hidden />
                        </button>
                      </div>
                      {item.latestChangelog ? (
                        <pre className="whitespace-pre-wrap rounded-md border border-ink-800 bg-ink-950/70 p-2 font-sans text-[11px] leading-relaxed text-zinc-300">
                          {item.latestChangelog}
                        </pre>
                      ) : item.latestFileDescription ? (
                        <p className="rounded-md border border-ink-800 bg-ink-950/70 p-2 text-[11px] leading-relaxed text-zinc-300">
                          {item.latestFileDescription}
                        </p>
                      ) : (
                        <p className="text-[11px] text-zinc-500">
                          No changelog notes published for this update.
                        </p>
                      )}
                      {item.latestChangelog &&
                      item.latestFileDescription &&
                      item.latestFileDescription !== item.latestChangelog ? (
                        <p className="text-[11px] leading-relaxed text-zinc-400">
                          File note: {item.latestFileDescription}
                        </p>
                      ) : null}
                    </div>

                    {item.files.length > 0 ? (
                      <div className="space-y-1.5">
                        <p className="font-mono text-[10px] uppercase tracking-[0.14em] text-zinc-500">
                          Choose file to install ({item.files.length})
                        </p>
                        <div className="space-y-1">
                          {item.files.map((file) => {
                            const selected = activeFileId === file.id;
                            const isInstalled = item.installedFileId === file.id;
                            return (
                              <button
                                key={file.id}
                                type="button"
                                onClick={() =>
                                  setSelectedFileByMod((current) => ({
                                    ...current,
                                    [item.folderName]: file.id,
                                  }))
                                }
                                className={cn(
                                  "flex w-full items-start justify-between gap-2 rounded-md border px-2.5 py-1.5 text-left transition-colors",
                                  selected
                                    ? "border-acid-400/50 bg-acid-400/10 text-zinc-100"
                                    : "border-ink-800 bg-ink-950/50 text-zinc-400 hover:border-ink-700 hover:text-zinc-200",
                                )}
                              >
                                <div className="min-w-0 flex-1">
                                  <p className="flex items-center gap-1.5 truncate font-mono text-[11px]">
                                    <FileArchive className="h-3 w-3 shrink-0 text-zinc-500" aria-hidden />
                                    <span className="truncate">{file.name}</span>
                                    {file.version ? (
                                      <span className="rounded bg-ink-800 px-1 py-0.5 text-[9px] text-acid-300">
                                        {file.version}
                                      </span>
                                    ) : null}
                                    {isInstalled ? (
                                      <span className="rounded bg-ink-800 px-1 py-0.5 text-[9px] text-zinc-400">
                                        installed
                                      </span>
                                    ) : null}
                                  </p>
                                  {file.description ? (
                                    <p className="mt-0.5 line-clamp-2 text-[10px] text-zinc-500">
                                      {file.description}
                                    </p>
                                  ) : null}
                                </div>
                                <span className="shrink-0 font-mono text-[10px] text-zinc-500">
                                  {formatBytes(file.size)}
                                </span>
                              </button>
                            );
                          })}
                        </div>
                      </div>
                    ) : null}
                  </div>
                ) : null}

                {job?.progress ? (
                  <div className="mt-2">
                    <div className="flex items-center justify-between text-[10px] text-zinc-500">
                      <span className="truncate">{job.progress.message || "Updating…"}</span>
                      <span className="font-mono">{job.progress.percent}%</span>
                    </div>
                    <div className="mt-1 h-1 overflow-hidden rounded-full bg-ink-800">
                      <div
                        className="h-full rounded-full bg-acid-400 transition-[width] duration-150"
                        style={{
                          width: `${Math.min(100, Math.max(4, job.progress.percent))}%`,
                        }}
                      />
                    </div>
                  </div>
                ) : null}
              </li>
            );
          })}
        </ul>
      ) : null}

      {failures.length > 0 ? (
        <p
          className={cn(
            "mt-3 font-mono text-[10px] leading-relaxed text-zinc-600",
            updates.length === 0 && "mt-2",
          )}
        >
          {failures.length} mod{failures.length === 1 ? "" : "s"} could not be
          checked ({failures[0]?.error ?? "unknown error"}).
        </p>
      ) : null}
    </Panel>
  );
}
