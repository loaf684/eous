import { AlertTriangle, CheckCircle2, RefreshCw } from "lucide-react";

import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { Notice } from "@/components/ui/Notice";
import { Panel } from "@/components/ui/Panel";
import { formatDate, formatIsoDate } from "@/lib/format";
import { useFixerStore } from "@/store/fixer";
import type { FixerUpstreamState } from "@/types/fixer";

const STATUS_LABEL: Record<FixerUpstreamState, string> = {
  unchecked: "Not checked",
  current: "Current",
  "update-available": "Port required",
  error: "Check failed",
};

function shortRevision(revision: string | null): string {
  return revision ? revision.slice(0, 8) : "—";
}

/**
 * Where the fixer database came from and whether upstream has moved.
 *
 * The panel is deliberately a status surface, not an update button: upstream's
 * fix data is Python modules, and ZZMM never downloads or runs it. "Port
 * required" means a maintainer needs to regenerate and review the database, so
 * the bundled snapshot stays the only thing a scan can execute.
 */
export function UpstreamPanel() {
  const upstream = useFixerStore((state) => state.upstream);
  const loading = useFixerStore((state) => state.upstreamLoading);
  const error = useFixerStore((state) => state.upstreamError);
  const check = useFixerStore((state) => state.checkUpstream);

  if (!upstream) {
    if (!error) return null;

    return (
      <Notice
        className="mt-6"
        tone="warning"
        title="Fixer data status is unavailable"
        message={`${error} Fixing still uses the bundled database.`}
      />
    );
  }

  const status = upstream.status;
  const update = status === "update-available";

  const statusMessage =
    update ? (
      <>
        Upstream has a newer revision. Its fixer data is executable Python, so
        ZZMM cannot safely download and apply it; a reviewed port is required
        before the next release. The bundled database from{" "}
        <span className="font-mono text-[10px] text-zinc-300">
          {shortRevision(upstream.bundledRef)}
        </span>{" "}
        stays active, including offline.
      </>
    ) : status === "current" ? (
      <>
        The bundled database matches the tracked upstream revision. Scans and
        fixes use it directly.
      </>
    ) : status === "error" ? (
      <>
        The last check did not finish. Fixing keeps using the bundled database
        from{" "}
        <span className="font-mono text-[10px] text-zinc-300">
          {shortRevision(upstream.bundledRef)}
        </span>
        ; nothing was replaced.
      </>
    ) : (
      <>
        Not checked yet. ZZMM checks automatically on launch, at most once every
        six hours. Offline fixing works without ever completing a check.
      </>
    );

  return (
    <Panel
      className="mt-6"
      eyebrow="Upstream data"
      title="Fixer database source"
      description="The bundled snapshot is fixed at build time. This check only reports whether upstream has moved; it never downloads or runs upstream code."
      action={
        <div className="flex shrink-0 items-center gap-2">
          <Badge
            tone={
              status === "current"
                ? "acid"
                : status === "update-available"
                  ? "cyan"
                  : status === "error"
                    ? "hot"
                    : "muted"
            }
          >
            {STATUS_LABEL[status]}
          </Badge>
          <Button
            size="sm"
            variant="outline"
            loading={loading}
            onClick={() => void check(true)}
          >
            <RefreshCw className="h-3.5 w-3.5" aria-hidden />
            Check now
          </Button>
        </div>
      }
    >
      <dl className="grid gap-x-6 gap-y-4 sm:grid-cols-2">
        <div className="min-w-0">
          <dt className="font-mono text-[9px] uppercase tracking-[0.16em] text-zinc-600">
            Active source
          </dt>
          <dd
            className="mt-1 truncate font-mono text-[11px] text-zinc-300"
            title={upstream.repo}
          >
            {upstream.repo.replace(/^https?:\/\/github\.com\//, "")}
          </dd>
          <dd className="mt-0.5 font-mono text-[10px] text-zinc-600">
            main@{shortRevision(upstream.bundledRef)} · game{" "}
            {upstream.bundledGameVersion} ·{" "}
            {formatIsoDate(upstream.bundledRefDate)}
          </dd>
        </div>

        <div className="min-w-0">
          <dt className="font-mono text-[9px] uppercase tracking-[0.16em] text-zinc-600">
            Tracked upstream branch
          </dt>
<dd
            className="mt-1 truncate font-mono text-[11px] text-zinc-300"
            title={upstream.remoteRevision ?? undefined}
          >
            {upstream.trackedBranch}@{shortRevision(upstream.remoteRevision)}
          </dd>
          <dd className="mt-0.5 font-mono text-[10px] text-zinc-600">
            {upstream.remoteCommitDate
              ? formatIsoDate(upstream.remoteCommitDate)
              : "No validated revision yet"}
            {upstream.remoteGameVersion
              ? ` · catalog ${upstream.remoteGameVersion}`
              : ""}
          </dd>
        </div>

        <div className="min-w-0">
          <dt className="font-mono text-[9px] uppercase tracking-[0.16em] text-zinc-600">
            Last successful check
          </dt>
          <dd className="mt-1 font-mono text-[11px] text-zinc-300">
            {upstream.lastSuccessAt
              ? formatDate(upstream.lastSuccessAt)
              : "Never"}
          </dd>
          <dd className="mt-0.5 font-mono text-[10px] text-zinc-600">
            {upstream.lastAttemptAt
              ? `last attempt ${formatDate(upstream.lastAttemptAt)}`
              : "no attempt recorded"}
          </dd>
        </div>

        <div className="min-w-0">
          <dt className="font-mono text-[9px] uppercase tracking-[0.16em] text-zinc-600">
            Bundled data
          </dt>
          <dd className="mt-1 font-mono text-[11px] text-zinc-300">
            Compiled into ZZMM · {upstream.bundledLicense.split(" ")[0]}
          </dd>
          <dd className="mt-0.5 font-mono text-[10px] text-zinc-600">
            {formatIsoDate(upstream.bundledRefDate)}
          </dd>
        </div>
      </dl>

      <p className="mt-5 flex items-start gap-2 border-t border-ink-700/60 pt-4 text-[12px] leading-relaxed text-zinc-400">
        {status === "error" ? (
          <AlertTriangle
            className="mt-0.5 h-3.5 w-3.5 shrink-0 text-hot-400"
            aria-hidden
          />
        ) : (
          <CheckCircle2
            className="mt-0.5 h-3.5 w-3.5 shrink-0 text-acid-400/80"
            aria-hidden
          />
        )}
        <span>{statusMessage}</span>
      </p>

      {upstream.lastError ? (
        <Notice
          className="mt-4"
          tone="warning"
          title="The last upstream check failed"
          message={`${upstream.lastError} Fixing keeps using the bundled database.`}
        />
      ) : null}

      {error ? (
        <Notice
          className="mt-4"
          tone="warning"
          title="Could not refresh the status"
          message={`${error} The last known status is shown above.`}
        />
      ) : null}

      <p className="mt-4 text-[11px] leading-relaxed text-zinc-600">
        Port workflow: compare the tracked revision with the bundled commit,
        review the upstream character modules, regenerate{" "}
        <code className="font-mono text-[10px] text-zinc-400">
          database.json
        </code>{" "}
        offline, and ship it in a ZZMM release. See{" "}
        <code className="font-mono text-[10px] text-zinc-400">
          docs/fixer-upstream.md
        </code>
        .
      </p>
    </Panel>
  );
}