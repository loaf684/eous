import { useCallback, useEffect, useState } from "react";
import { Loader2, RefreshCw } from "lucide-react";

import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { Panel } from "@/components/ui/Panel";
import { api } from "@/lib/api";
import { toUserMessage } from "@/lib/errors";
import { formatDate } from "@/lib/format";
import type { CharacterMapStatus } from "@/types/gamebanana";

/**
 * Diagnostic surface for the GameBanana -> roster character mapping. It reads
 * the loaded mapping (no network) and can force a refresh. A failed refresh
 * keeps the previous mapping, so this panel reports the failure instead of
 * replacing the counts.
 */
export function CharacterMapSection() {
  const [status, setStatus] = useState<CharacterMapStatus | null>(null);
  const [loading, setLoading] = useState(true);
  const [syncing, setSyncing] = useState(false);
  const [loadError, setLoadError] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      setStatus(await api.gamebanana.characterMap());
      setLoadError(null);
    } catch (error) {
      setLoadError(toUserMessage(error));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const syncNow = async () => {
    setSyncing(true);
    try {
      setStatus(await api.gamebanana.syncCharacterMap(true));
      setLoadError(null);
    } catch (error) {
      setLoadError(toUserMessage(error));
    } finally {
      setSyncing(false);
    }
  };

  const error = loadError ?? status?.error ?? null;

  return (
    <Panel
      eyebrow="GameBanana"
      title="Character categories"
      description="Character skins are mapped onto the Eous roster automatically. A GameBanana category the roster has not named yet becomes its own category under GameBanana's name, with no manual step; a later sync or roster update converges it onto the roster name."
      action={
        <Button
          size="sm"
          variant="outline"
          onClick={() => void syncNow()}
          loading={syncing}
        >
          {syncing ? null : <RefreshCw className="h-3.5 w-3.5" aria-hidden />}
          Sync now
        </Button>
      }
    >
      {loading ? (
        <p className="flex items-center gap-2 text-xs text-zinc-400">
          <Loader2 className="h-3.5 w-3.5 animate-spin text-acid-400" aria-hidden />
          Reading the character mapping...
        </p>
      ) : status ? (
        <div className="space-y-4">
          <div className="flex flex-wrap items-center gap-2">
            <Badge tone={status.stale ? "hot" : "acid"}>
              {status.stale ? "Refresh due" : "Up to date"}
            </Badge>
            <Badge tone="muted">
              {status.source === "baseline"
                ? "Bundled baseline"
                : status.source === "disk"
                  ? "Saved mapping"
                  : "Live sync"}
            </Badge>
            <span className="font-mono text-[10px] text-zinc-500">
              {status.roster} of {status.subcategories} categories named by the
              roster
            </span>
            <span className="font-mono text-[10px] text-zinc-500">
              {status.wikiIcons} wiki portraits
            </span>
            <span className="font-mono text-[10px] text-zinc-500">
              Last synced{" "}
              {status.fetchedAt ? formatDate(status.fetchedAt) : "never"}
            </span>
          </div>

          {error ? (
            <p className="border border-hot-500/30 bg-hot-500/5 px-3 py-2 text-[11px] leading-relaxed text-zinc-300">
              Character sync failed: {error}. The last good mapping is still in
              use.
            </p>
          ) : null}

          {status.auto > 0 ? (
            <div>
              <p className="font-display text-[10px] uppercase tracking-[0.18em] text-zinc-500">
                Named by GameBanana
              </p>
              <p className="mt-1 text-[11px] leading-relaxed text-zinc-500">
                The roster does not name these categories yet. They are ordinary
                categories under GameBanana's own name, and a later sync or
                roster update converges them onto the roster name.
              </p>
              <p className="mt-1 flex flex-wrap gap-1.5">
                {status.autoNames.map((name) => (
                  <span
                    key={name}
                    className="rounded border border-ink-600 bg-ink-800/70 px-1.5 py-0.5 font-mono text-[10px] text-zinc-300"
                  >
                    {name}
                  </span>
                ))}
              </p>
            </div>
          ) : (
            <p className="text-[11px] leading-relaxed text-zinc-500">
              Every GameBanana character category is named by the roster.
            </p>
          )}

          <div>
            <p className="font-display text-[10px] uppercase tracking-[0.18em] text-zinc-500">
              Endpoint
            </p>
            <code className="mt-1 block break-all font-mono text-[10px] text-zinc-400">
              {status.endpoint}
            </code>
          </div>
        </div>
      ) : (
        <p className="text-[11px] leading-relaxed text-zinc-500">
          The character mapping is unavailable. Browse still shows GameBanana's
          own category names.
        </p>
      )}
    </Panel>
  );
}