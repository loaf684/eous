import { useState } from "react";
import {
  AlertCircle,
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  Clock,
  Download,
  Loader2,
  RotateCcw,
  Trash2,
  X,
} from "lucide-react";
import { useNavigate } from "react-router-dom";

import { cn } from "@/lib/cn";
import { useDownloadStore, type DownloadQueueItem } from "@/store/download";

/**
 * Floating collapsible Download Queue drawer for GameBanana installs.
 * Stays hidden until at least one download is active, queued, or recently settled.
 */
export function DownloadQueue() {
  const queue = useDownloadStore((state) => state.queue);
  const cancel = useDownloadStore((state) => state.cancel);
  const retry = useDownloadStore((state) => state.retry);
  const dismiss = useDownloadStore((state) => state.dismiss);
  const clearFinished = useDownloadStore((state) => state.clearFinished);
  const navigate = useNavigate();

  const [expanded, setExpanded] = useState(true);

  if (queue.length === 0) return null;

  const activeItems = queue.filter(
    (item) =>
      item.status === "downloading" ||
      item.status === "installing" ||
      item.status === "queued",
  );
  const finishedCount = queue.length - activeItems.length;
  const activeCount = activeItems.length;

  const aggregatePercent =
    activeCount > 0
      ? Math.round(
          activeItems.reduce(
            (sum, item) => sum + (item.progress?.percent ?? 0),
            0,
          ) / activeCount,
        )
      : 100;

  return (
    <div className="pointer-events-auto w-[340px] max-w-[calc(100vw-19rem)] animate-toast-in overflow-hidden rounded-2xl border border-ink-700/90 bg-ink-900/95 shadow-pop backdrop-blur">
      <div className="flex items-center justify-between gap-2 border-b border-ink-800/80 px-3.5 py-2.5">
        <button
          type="button"
          onClick={() => setExpanded((current) => !current)}
          className="flex min-w-0 flex-1 items-center gap-2 text-left"
        >
          {activeCount > 0 ? (
            <Loader2 className="h-3.5 w-3.5 shrink-0 animate-spin text-acid-400" aria-hidden />
          ) : (
            <Download className="h-3.5 w-3.5 shrink-0 text-acid-300" aria-hidden />
          )}
          <span className="truncate font-display text-[12px] font-semibold text-zinc-100">
            {activeCount > 0
              ? `Downloading ${activeCount} mod${activeCount === 1 ? "" : "s"}`
              : `Downloads (${queue.length})`}
          </span>
          {activeCount > 0 ? (
            <span className="font-mono text-[10px] text-acid-300">
              {aggregatePercent}%
            </span>
          ) : null}
        </button>

        <div className="flex shrink-0 items-center gap-1">
          {finishedCount > 0 ? (
            <button
              type="button"
              onClick={clearFinished}
              title="Clear finished downloads"
              aria-label="Clear finished downloads"
              className="rounded-md p-1 text-zinc-500 transition-colors hover:bg-ink-800 hover:text-zinc-200"
            >
              <Trash2 className="h-3.5 w-3.5" aria-hidden />
            </button>
          ) : null}
          <button
            type="button"
            onClick={() => setExpanded((current) => !current)}
            aria-label={expanded ? "Collapse download queue" : "Expand download queue"}
            className="rounded-md p-1 text-zinc-500 transition-colors hover:bg-ink-800 hover:text-zinc-200"
          >
            {expanded ? (
              <ChevronDown className="h-3.5 w-3.5" aria-hidden />
            ) : (
              <ChevronUp className="h-3.5 w-3.5" aria-hidden />
            )}
          </button>
        </div>
      </div>

      {!expanded && activeCount > 0 ? (
        <div className="h-1 bg-ink-800">
          <div
            className="h-full bg-acid-400 transition-[width] duration-150"
            style={{ width: `${Math.min(100, Math.max(3, aggregatePercent))}%` }}
          />
        </div>
      ) : null}

      {expanded ? (
        <ul className="max-h-72 divide-y divide-ink-800/70 overflow-y-auto">
          {queue.map((item) => (
            <QueueRow
              key={item.modId}
              item={item}
              onOpen={() => navigate(`/browse/${item.modId}`)}
              onCancel={() => void cancel(item.modId)}
              onRetry={() => void retry(item.modId)}
              onDismiss={() => dismiss(item.modId)}
            />
          ))}
        </ul>
      ) : null}
    </div>
  );
}

function QueueRow({
  item,
  onOpen,
  onCancel,
  onRetry,
  onDismiss,
}: {
  item: DownloadQueueItem;
  onOpen: () => void;
  onCancel: () => void;
  onRetry: () => void;
  onDismiss: () => void;
}) {
  const isRunning =
    item.status === "downloading" || item.status === "installing";
  const isQueued = item.status === "queued";
  const canRetry = item.status === "failed" || item.status === "cancelled";

  return (
    <li className="px-3.5 py-2.5">
      <div className="flex items-start justify-between gap-2">
        <button
          type="button"
          onClick={onOpen}
          className="min-w-0 flex-1 text-left"
          title={item.name}
        >
          <p className="flex items-center gap-1.5 truncate text-[12px] font-medium text-zinc-100 hover:text-acid-300">
            {item.status === "completed" ? (
              <CheckCircle2 className="h-3.5 w-3.5 shrink-0 text-acid-400" aria-hidden />
            ) : item.status === "failed" ? (
              <AlertCircle className="h-3.5 w-3.5 shrink-0 text-hot-400" aria-hidden />
            ) : isQueued ? (
              <Clock className="h-3.5 w-3.5 shrink-0 text-zinc-500" aria-hidden />
            ) : isRunning ? (
              <Loader2 className="h-3.5 w-3.5 shrink-0 animate-spin text-acid-400" aria-hidden />
            ) : (
              <X className="h-3.5 w-3.5 shrink-0 text-zinc-500" aria-hidden />
            )}
            <span className="truncate">{item.name}</span>
          </p>
        </button>

        <div className="flex shrink-0 items-center gap-1">
          {isRunning || isQueued ? (
            <button
              type="button"
              onClick={onCancel}
              disabled={item.cancelling}
              title="Cancel download"
              aria-label={`Cancel ${item.name}`}
              className="rounded px-1.5 py-0.5 text-[10px] text-zinc-400 transition-colors hover:bg-ink-800 hover:text-zinc-100 disabled:opacity-40"
            >
              {item.cancelling ? "…" : "Cancel"}
            </button>
          ) : null}
          {canRetry ? (
            <button
              type="button"
              onClick={onRetry}
              title="Retry download"
              aria-label={`Retry ${item.name}`}
              className="rounded p-1 text-acid-300 transition-colors hover:bg-ink-800"
            >
              <RotateCcw className="h-3 w-3" aria-hidden />
            </button>
          ) : null}
          {!isRunning && !isQueued ? (
            <button
              type="button"
              onClick={onDismiss}
              title="Dismiss"
              aria-label={`Dismiss ${item.name}`}
              className="rounded p-1 text-zinc-600 transition-colors hover:bg-ink-800 hover:text-zinc-300"
            >
              <X className="h-3 w-3" aria-hidden />
            </button>
          ) : null}
        </div>
      </div>

      {isRunning ? (
        <div className="mt-1.5">
          <div className="h-1 overflow-hidden rounded-full bg-ink-800">
            <div
              className="h-full rounded-full bg-acid-400 transition-[width] duration-150"
              style={{
                width: `${Math.min(100, Math.max(4, item.progress?.percent ?? 4))}%`,
              }}
            />
          </div>
          <div className="mt-1 flex items-center justify-between gap-2 text-[10px] text-zinc-500">
            <span className="truncate">
              {item.progress?.message ?? "Downloading…"}
            </span>
            <span className="font-mono">{item.progress?.percent ?? 0}%</span>
          </div>
        </div>
      ) : (
        <p
          className={cn(
            "mt-1 truncate text-[10px]",
            item.status === "failed"
              ? "text-hot-400"
              : item.status === "completed"
                ? "text-acid-300/80"
                : "text-zinc-500",
          )}
          title={item.error ?? item.progress?.message}
        >
          {item.error ??
            (isQueued
              ? "Waiting for download slot…"
              : item.progress?.message ?? "Done")}
        </p>
      )}
    </li>
  );
}
