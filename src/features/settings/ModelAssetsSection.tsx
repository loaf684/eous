import { useCallback, useEffect, useState } from "react";
import { ExternalLink, RefreshCw } from "lucide-react";

import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { Panel } from "@/components/ui/Panel";
import { api } from "@/lib/api";
import { toUserMessage } from "@/lib/errors";
import type { ModelAssetsStatus } from "@/types/modelAssets";
import { toast } from "@/store/toasts";

const REPOSITORY_URL =
  "https://github.com/leotorrez/ZZ-Model-Importer-Assets";

/**
 * Settings panel for the community model-asset index.
 *
 * A mod ships only what it replaces, so the 3D preview has nothing to paint the
 * parts a mod leaves to the game. This copies the upstream `hash.json` indexes
 * for those parts into the app's folder; the textures and vanilla buffer dumps
 * stay remote and are fetched only when a preview asks for one.
 */
export function ModelAssetsSection() {
  const [status, setStatus] = useState<ModelAssetsStatus | null>(null);
  const [loading, setLoading] = useState(true);
  const [syncing, setSyncing] = useState(false);

  useEffect(() => {
    let active = true;
    api.modelAssets
      .status()
      .then(
        (next) => {
          if (active) setStatus(next);
        },
        () => {
          if (active) setStatus(null);
        },
      )
      .finally(() => {
        if (active) setLoading(false);
      });
    return () => {
      active = false;
    };
  }, []);

  const sync = useCallback(async (force: boolean) => {
    setSyncing(true);
    try {
      const next = await api.modelAssets.sync(force);
      setStatus(next);
      toast.success(
        "Model assets ready",
        next.commit ? `Pinned to ${next.commit.slice(0, 8)}.` : undefined,
      );
    } catch (error) {
      toast.error("Could not sync model assets", toUserMessage(error));
    } finally {
      setSyncing(false);
    }
  }, []);

  return (
    <Panel
      eyebrow="3D preview"
      title="Model assets"
      description="The game's own textures and buffer dumps for the parts a mod does not replace. Fetched from the community asset repository and stored in this app's folder — never bundled with ZZMM, never written into the game."
    >
      <dl className="space-y-3.5">
        <div className="flex items-center justify-between gap-3">
          <dt className="font-display text-[10px] uppercase tracking-[0.18em] text-zinc-500">
            Status
          </dt>
          <dd>
            {syncing ? (
              <Badge tone="cyan">Syncing</Badge>
            ) : loading ? (
              <Badge tone="muted">Reading</Badge>
            ) : status?.synced ? (
              <Badge tone="acid">Synced</Badge>
            ) : (
              <Badge tone="muted">Not synced</Badge>
            )}
          </dd>
        </div>

        {status ? (
          <>
            <div className="flex items-center justify-between gap-3">
              <dt className="font-display text-[10px] uppercase tracking-[0.18em] text-zinc-500">
                Commit
              </dt>
              <dd className="font-mono text-[11px] text-zinc-300">
                {status.commit ? status.commit.slice(0, 8) : "—"}
              </dd>
            </div>
            <div className="flex items-center justify-between gap-3">
              <dt className="font-display text-[10px] uppercase tracking-[0.18em] text-zinc-500">
                Entities
              </dt>
              <dd className="text-[11px] text-zinc-300">
                {status.characters.length}
              </dd>
            </div>
            <div className="flex items-center justify-between gap-3">
              <dt className="font-display text-[10px] uppercase tracking-[0.18em] text-zinc-500">
                Last sync
              </dt>
              <dd className="text-[11px] text-zinc-300">
                {status.syncedAt
                  ? new Date(status.syncedAt * 1000).toLocaleString()
                  : "never"}
              </dd>
            </div>
            <div className="flex items-start gap-3">
              <dt className="shrink-0 font-display text-[10px] uppercase tracking-[0.18em] text-zinc-500">
                Folder
              </dt>
              <dd className="min-w-0 break-all font-mono text-[11px] text-zinc-400">
                {status.dir}
              </dd>
            </div>
          </>
        ) : null}
      </dl>

      <div className="mt-5 flex flex-wrap items-center gap-2">
        <Button
          size="sm"
          variant="primary"
          loading={syncing}
          disabled={syncing}
          onClick={() => void sync(false)}
        >
          <RefreshCw className="h-3.5 w-3.5" aria-hidden />
          {status?.synced ? "Check for updates" : "Sync assets"}
        </Button>
        {status?.synced ? (
          <Button
            size="sm"
            variant="outline"
            disabled={syncing}
            onClick={() => void sync(true)}
          >
            Re-sync
          </Button>
        ) : null}
        <Button
          size="sm"
          variant="ghost"
          onClick={() => void api.mods.openUrl(REPOSITORY_URL)}
        >
          <ExternalLink className="h-3.5 w-3.5" aria-hidden />
          Open repository
        </Button>
      </div>

      <p className="mt-3 text-[11px] leading-relaxed text-zinc-500">
        Indexes are pinned to a commit so a preview is reproducible. Textures and
        vanilla buffer dumps download on demand, the first time a preview needs
        one. The upstream assets are GPL-3.0 and stay the work of their authors.
      </p>
    </Panel>
  );
}