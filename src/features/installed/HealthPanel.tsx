import { useCallback, useEffect, useState } from "react";
import {
  AlertOctagon,
  AlertTriangle,
  CheckCircle2,
  FolderOpen,
  Info,
  Loader2,
  PowerOff,
  RefreshCw,
  Search,
  Wrench,
} from "lucide-react";
import { useNavigate } from "react-router-dom";

import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { Panel } from "@/components/ui/Panel";
import { api } from "@/lib/api";
import { toUserMessage } from "@/lib/errors";
import { cn } from "@/lib/cn";
import type { HealthIssue, LibraryHealthReport } from "@/types/mods";

interface HealthPanelProps {
  enabled: boolean;
  busyFolder: string | null;
  onInspect: (baseName: string) => void;
  onDisable: (folderName: string) => Promise<void> | void;
  onOpenFolder: (folderName: string) => void;
}

/** One-click Library Health Check diagnosing broken files, conflicts, outdated hashes, and stray folders. */
export function HealthPanel({
  enabled,
  busyFolder,
  onInspect,
  onDisable,
  onOpenFolder,
}: HealthPanelProps) {
  const navigate = useNavigate();
  const [report, setReport] = useState<LibraryHealthReport | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [severityFilter, setSeverityFilter] = useState<"all" | "error" | "warning" | "info">("all");

  const runScan = useCallback(async () => {
    if (!enabled) return;
    setLoading(true);
    setError(null);
    try {
      const next = await api.mods.scanHealth();
      setReport(next);
    } catch (err) {
      setError(toUserMessage(err));
    } finally {
      setLoading(false);
    }
  }, [enabled]);

  useEffect(() => {
    if (enabled && !report && !loading && !error) {
      void runScan();
    }
  }, [enabled, report, loading, error, runScan]);

  if (!enabled) return null;

  const visibleIssues = (report?.issues ?? []).filter(
    (issue) => severityFilter === "all" || issue.severity === severityFilter,
  );

  return (
    <Panel
      eyebrow="Diagnostics"
      title={
        loading && !report
          ? "Auditing library health…"
          : report
            ? report.issues.length === 0
              ? "Library looks healthy"
              : `${report.issues.length} issue${report.issues.length === 1 ? "" : "s"} found`
            : "Library health check"
      }
      description={
        report
          ? `Checked ${report.scannedMods} mod${report.scannedMods === 1 ? "" : "s"} for missing .buf/.dds files, active hash conflicts, outdated hashes, empty folders, and duplicates.`
          : "Scans active INIs and folders for common issues."
      }
      action={
        <Button
          size="sm"
          variant="outline"
          loading={loading}
          onClick={() => void runScan()}
        >
          <RefreshCw className="h-3.5 w-3.5" aria-hidden />
          Scan again
        </Button>
      }
    >
      {error ? <p className="text-xs text-hot-400">{error}</p> : null}

      {loading && !report ? (
        <p className="flex items-center gap-2 text-xs text-zinc-500">
          <Loader2 className="h-3.5 w-3.5 animate-spin text-acid-400" aria-hidden />
          Inspecting INI resource paths and folder layout…
        </p>
      ) : null}

      {report && report.issues.length === 0 && !error ? (
        <p className="flex items-center gap-2 text-xs text-zinc-400">
          <CheckCircle2 className="h-4 w-4 text-acid-400" aria-hidden />
          No missing files, active hash conflicts, outdated hashes, or stray folders detected.
        </p>
      ) : null}

      {report && report.issues.length > 0 ? (
        <div className="space-y-3">
          <div className="flex flex-wrap items-center gap-1.5">
            {(
              [
                { id: "all", label: "All", count: report.issues.length },
                { id: "error", label: "Errors", count: report.errorCount },
                { id: "warning", label: "Warnings", count: report.warningCount },
                { id: "info", label: "Info", count: report.infoCount },
              ] as const
            ).map((tab) => (
              <button
                key={tab.id}
                type="button"
                onClick={() => setSeverityFilter(tab.id)}
                className={cn(
                  "inline-flex items-center gap-1.5 rounded-lg border px-2.5 py-1 text-[11px] font-medium transition-colors",
                  severityFilter === tab.id
                    ? "border-acid-400/50 bg-acid-400/10 text-acid-300"
                    : "border-ink-700 bg-ink-900 text-zinc-500 hover:text-zinc-200",
                )}
              >
                {tab.label}
                <span className="font-mono text-[10px] opacity-80">{tab.count}</span>
              </button>
            ))}
          </div>

          <ul className="max-h-[420px] space-y-2 overflow-y-auto pr-1">
            {visibleIssues.map((issue) => (
              <HealthIssueRow
                key={issue.id}
                issue={issue}
                busy={busyFolder === issue.folderName}
                onInspect={() => onInspect(issue.baseName)}
                onDisable={() =>
                  void Promise.resolve(onDisable(issue.folderName)).then(() =>
                    runScan(),
                  )
                }
                onOpenFolder={() => onOpenFolder(issue.folderName)}
                onOpenFixer={() => navigate("/fixer")}
              />
            ))}
          </ul>
        </div>
      ) : null}
    </Panel>
  );
}

function HealthIssueRow({
  issue,
  busy,
  onInspect,
  onDisable,
  onOpenFolder,
  onOpenFixer,
}: {
  issue: HealthIssue;
  busy: boolean;
  onInspect: () => void;
  onDisable: () => void;
  onOpenFolder: () => void;
  onOpenFixer: () => void;
}) {
  const Icon =
    issue.severity === "error"
      ? AlertOctagon
      : issue.severity === "warning"
        ? AlertTriangle
        : Info;
  const toneClass =
    issue.severity === "error"
      ? "text-hot-400"
      : issue.severity === "warning"
        ? "text-amber-300"
        : "text-cyan-300";

  return (
    <li className="rounded-xl border border-ink-700/80 bg-ink-850/60 px-3.5 py-2.5">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-2">
            <Icon className={cn("h-3.5 w-3.5 shrink-0", toneClass)} aria-hidden />
            <span className="truncate font-display text-xs font-semibold text-zinc-100">
              {issue.displayName}
            </span>
            <Badge
              tone={
                issue.severity === "error"
                  ? "hot"
                  : issue.severity === "warning"
                    ? "cyan"
                    : "muted"
              }
            >
              {issue.title}
            </Badge>
          </div>
          <p className="mt-1 break-words font-mono text-[10px] leading-relaxed text-zinc-400">
            {issue.detail}
          </p>
        </div>

        <div className="flex shrink-0 flex-wrap items-center gap-1.5">
          {issue.kind === "fixerNeeded" ? (
            <Button size="sm" variant="primary" onClick={onOpenFixer}>
              <Wrench className="h-3 w-3" aria-hidden />
              Fixer
            </Button>
          ) : null}
          {issue.kind !== "emptyFolder" ? (
            <Button size="sm" variant="ghost" onClick={onInspect}>
              <Search className="h-3 w-3" aria-hidden />
              Inspect
            </Button>
          ) : null}
          {issue.enabled &&
          (issue.kind === "missingFile" || issue.kind === "hashConflict") ? (
            <Button size="sm" variant="outline" disabled={busy} onClick={onDisable}>
              <PowerOff className="h-3 w-3" aria-hidden />
              Disable
            </Button>
          ) : null}
          <Button size="sm" variant="ghost" onClick={onOpenFolder}>
            <FolderOpen className="h-3 w-3" aria-hidden />
            Folder
          </Button>
        </div>
      </div>
    </li>
  );
}
