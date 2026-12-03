import { Download, RefreshCw, ShieldCheck } from "lucide-react";

import { Badge } from "@/components/ui/Badge";
import type { BadgeTone } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { Panel } from "@/components/ui/Panel";
import { upToDateSummary } from "@/lib/updates";
import { useUpdaterStore } from "@/store/updater";
import type { UpdateStatus } from "@/store/updater";

const STATUS_LABEL: Record<UpdateStatus, string> = {
  idle: "Not checked yet",
  checking: "Checking",
  "up-to-date": "Up to date",
  available: "Update available",
  downloading: "Downloading",
  installing: "Installing",
  error: "Check failed",
  "not-configured": "Not configured",
};

function toneFor(status: UpdateStatus): BadgeTone {
  if (status === "available" || status === "up-to-date") return "acid";
  if (status === "downloading" || status === "installing") return "cyan";
  if (status === "error" || status === "not-configured") return "hot";
  return "muted";
}

interface UpdatesSectionProps {
  /** Version reported by the running backend. */
  currentVersion: string;
}

/** Settings panel for the in-app updater. */
export function UpdatesSection({ currentVersion }: UpdatesSectionProps) {
  const status = useUpdaterStore((state) => state.status);
  const info = useUpdaterStore((state) => state.info);
  const error = useUpdaterStore((state) => state.error);
  const progress = useUpdaterStore((state) => state.progress);
  const check = useUpdaterStore((state) => state.check);
  const install = useUpdaterStore((state) => state.install);

  const busy =
    status === "checking" ||
    status === "downloading" ||
    status === "installing";
  const version = info?.currentVersion ?? currentVersion;

  return (
    <Panel
      eyebrow="Application"
      title="Updates"
      description="ZZMM checks the signed release feed on launch. Settings and mod files are kept when an update installs."
      action={<Badge tone={toneFor(status)}>{STATUS_LABEL[status]}</Badge>}
    >
      <div className="flex flex-wrap items-start justify-between gap-4">
        <div className="min-w-0 flex-1">
          <p className="font-mono text-[11px] text-zinc-400">ZZMM {version}</p>

          {status === "available" && info?.version ? (
            <p className="mt-1.5 text-[12px] leading-relaxed text-zinc-400">
              <span className="font-medium text-zinc-100">
                ZZMM {info.version}
              </span>{" "}
              has been published. The download is verified against this build's
              public key before the installer runs.
            </p>
          ) : status === "up-to-date" ? (
            <p className="mt-1.5 text-[12px] leading-relaxed text-zinc-500">
              {info ? upToDateSummary(info) : `ZZMM ${version} is up to date.`}
            </p>
          ) : status === "downloading" ? (
            <p className="mt-1.5 text-[12px] leading-relaxed text-zinc-500">
              Downloading ZZMM {info?.version ?? ""} — {progress?.percent ?? 0}%.
            </p>
          ) : status === "installing" ? (
            <p className="mt-1.5 text-[12px] leading-relaxed text-zinc-500">
              The installer is starting. ZZMM will close and relaunch.
            </p>
          ) : status === "error" ? (
            <p className="mt-1.5 text-[12px] leading-relaxed text-hot-400">
              {error ?? "The release feed could not be reached."}
            </p>
          ) : (
            <p className="mt-1.5 text-[12px] leading-relaxed text-zinc-500">
              {status === "not-configured"
                ? "This build cannot check for updates: no release public key is configured."
                : "Check now to look for a newer published release."}
            </p>
          )}

          {status === "available" && info?.notes ? (
            <p className="mt-2 line-clamp-3 whitespace-pre-line border-l border-ink-700 pl-3 font-mono text-[10px] leading-relaxed text-zinc-500">
              {info.notes}
            </p>
          ) : null}
        </div>

        <div className="flex shrink-0 flex-wrap items-center gap-2">
          {status === "available" ? (
            <Button size="sm" onClick={() => void install()}>
              <Download className="h-3.5 w-3.5" aria-hidden />
              Install {info?.version}
            </Button>
          ) : null}
          <Button
            size="sm"
            variant="outline"
            onClick={() => void check({ manual: true })}
            loading={status === "checking"}
            disabled={busy}
          >
            <RefreshCw className="h-3.5 w-3.5" aria-hidden />
            Check now
          </Button>
        </div>
      </div>

      {status === "not-configured" ? (
        <div className="mt-4 border border-hot-500/30 bg-hot-500/5 p-3">
          <p className="text-[11px] leading-relaxed text-zinc-400">
            Update checks stay off until{" "}
            <code className="font-mono text-[10px] text-zinc-300">
              plugins.updater.pubkey
            </code>{" "}
            in <code className="font-mono text-[10px] text-zinc-300">tauri.conf.json</code>{" "}
            holds the public key that matches the private key used to sign the
            release. This build never installs an unsigned package.
          </p>
        </div>
      ) : null}

      <p className="mt-4 flex items-start gap-2 text-[11px] leading-relaxed text-zinc-600">
        <ShieldCheck className="mt-0.5 h-3.5 w-3.5 shrink-0 text-acid-400/70" aria-hidden />
        Signature verification cannot be disabled. Settings and mod files live
        outside the install directory, so an update does not remove them.
      </p>
    </Panel>
  );
}