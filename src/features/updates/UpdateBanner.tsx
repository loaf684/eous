import { ArrowDownToLine, Loader2, X } from "lucide-react";

import { Button } from "@/components/ui/Button";
import { useUpdaterStore } from "@/store/updater";

/**
 * In-flow, sticky strip at the top of the content area. Placed here rather than
 * bottom-right so it never competes with toasts or the archive install
 * indicator, and it stays visible while a page scrolls.
 */
export function UpdateBanner() {
  const status = useUpdaterStore((state) => state.status);
  const info = useUpdaterStore((state) => state.info);
  const progress = useUpdaterStore((state) => state.progress);
  const dismissedVersion = useUpdaterStore((state) => state.dismissedVersion);
  const install = useUpdaterStore((state) => state.install);
  const dismiss = useUpdaterStore((state) => state.dismiss);

  const available =
    status === "available" &&
    info?.available === true &&
    dismissedVersion !== info.version;
  const downloading = status === "downloading" || status === "installing";

  if (!available && !downloading) return null;

  if (downloading) {
    const percent = progress?.percent ?? 0;

    return (
      <div className="sticky top-0 z-40 border-b border-acid-400/30 bg-ink-900/95 px-4 py-2.5 backdrop-blur">
        <div className="mx-auto flex w-full max-w-[1500px] items-center gap-3">
          <Loader2
            className="h-4 w-4 shrink-0 animate-spin text-acid-400"
            aria-hidden
          />
          <div className="min-w-0 flex-1">
            <p className="flex items-baseline gap-2 font-display text-[11px] uppercase tracking-[0.16em] text-zinc-200">
              {status === "installing"
                ? "Installing update"
                : `Downloading ZZMM ${info?.version ?? ""}`}
              {status === "downloading" ? (
                <span className="font-mono text-[10px] text-zinc-500">
                  {percent}%
                </span>
              ) : null}
            </p>
            <p className="mt-0.5 truncate font-mono text-[10px] text-zinc-500">
              {status === "installing"
                ? "The installer will close and relaunch ZZMM."
                : "The signed package is verified before the installer runs."}
            </p>
            {status === "downloading" ? (
              <div className="mt-1.5 h-1 overflow-hidden rounded-full bg-ink-800">
                <div
                  className="h-full rounded-full bg-acid-400 transition-[width] duration-150"
                  style={{ width: `${Math.min(100, Math.max(2, percent))}%` }}
                />
              </div>
            ) : null}
          </div>
        </div>
      </div>
    );
  }

  return (
    <div className="sticky top-0 z-40 border-b border-acid-400/30 bg-ink-900/95 px-4 py-2.5 backdrop-blur">
      <div className="mx-auto flex w-full max-w-[1500px] items-center gap-3">
        <ArrowDownToLine className="h-4 w-4 shrink-0 text-acid-400" aria-hidden />
        <p className="min-w-0 flex-1 text-[12px] leading-relaxed text-zinc-300">
          <span className="font-medium text-zinc-100">
            ZZMM {info?.version} is available.
          </span>{" "}
          You are running {info?.currentVersion}.
        </p>
        <Button size="sm" onClick={() => void install()}>
          Install update
        </Button>
        <Button
          size="sm"
          variant="ghost"
          aria-label="Remind me later"
          title="Remind me later"
          onClick={dismiss}
        >
          <X className="h-3.5 w-3.5" aria-hidden />
          Later
        </Button>
      </div>
    </div>
  );
}