import { useCallback, useEffect, useState } from "react";
import { ChevronDown, ChevronRight, Loader2, RefreshCw } from "lucide-react";

import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { CharacterAvatar } from "@/components/ui/CharacterAvatar";
import { Notice } from "@/components/ui/Notice";
import { Panel } from "@/components/ui/Panel";
import { api } from "@/lib/api";
import { toUserMessage } from "@/lib/errors";
import { formatDate } from "@/lib/format";
import { useSettingsStore } from "@/store/settings";
import type { CharacterMapStatus } from "@/types/gamebanana";

/** Where the mapping in hand came from. */
const SOURCE_LABELS: Record<string, string> = {
  baseline: "Bundled roster",
  disk: "Saved mapping",
  network: "Live sync",
  empty: "Not synced yet",
};

/**
 * The character categories of the active game: the list a mod can be filed
 * under, with each character's icon, plus the diagnostics of the mapping behind
 * it. The mapping is stored per importer, so the panel always describes one game
 * — switching profiles swaps both the list and the file. It reads the loaded
 * mapping (no network) and can force a refresh; a failed refresh keeps the
 * previous mapping, so this panel reports the failure instead of replacing it.
 */
export function CharacterMapSection() {
  const activeGame = useSettingsStore(
    (state) => state.view?.games.find((game) => game.active) ?? null,
  );

  const [status, setStatus] = useState<CharacterMapStatus | null>(null);
  const [loading, setLoading] = useState(true);
  const [syncing, setSyncing] = useState(false);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [rosterOpen, setRosterOpen] = useState(false);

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
  // The status names the importer it describes, so the panel can never label
  // another game's mapping; the human name comes from the games list.
  const gameLabel = status?.game
    ? activeGame?.id === status.game
      ? activeGame.game
      : status.game
    : (activeGame?.game ?? null);
  // Only Zenless has a bundled roster; another game's categories are all
  // GameBanana's own, so the roster counts would read as a list of misses.
  const rosterGame = status?.game === "ZZMI";

  return (
    <Panel
      eyebrow={gameLabel ? `GameBanana · ${gameLabel}` : "GameBanana"}
      title="Character categories"
      description="Every character category GameBanana lists for the active game, with its icon. This is the list the character filter and the mod picker offer, so a name picked here always matches what Browse and the scanner use."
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
              {SOURCE_LABELS[status.source] ?? status.source}
            </Badge>
            {rosterGame ? (
              <>
                <span className="font-mono text-[10px] text-zinc-500">
                  {status.roster} of {status.subcategories} categories named by
                  the roster
                </span>
                <span className="font-mono text-[10px] text-zinc-500">
                  {status.wikiIcons} wiki portraits
                </span>
              </>
            ) : (
              <span className="font-mono text-[10px] text-zinc-500">
                {status.subcategories} categories from GameBanana
              </span>
            )}
            <span className="font-mono text-[10px] text-zinc-500">
              {status.icons.length} icons
            </span>
            <span className="font-mono text-[10px] text-zinc-500">
              Last synced{" "}
              {status.fetchedAt ? formatDate(status.fetchedAt) : "never"}
            </span>
          </div>

          {error ? (
            <Notice
              tone="warning"
              title="Character sync failed"
              message={`${error}. The last good mapping is still in use.`}
            />
          ) : null}

          <div>
            <div className="flex flex-wrap items-center justify-between gap-2">
              <p className="font-display text-[10px] uppercase tracking-[0.18em] text-zinc-500">
                {status.characters.length} characters
              </p>
              {status.characters.length > 0 ? (
                <button
                  type="button"
                  onClick={() => setRosterOpen((current) => !current)}
                  aria-expanded={rosterOpen}
                  className="inline-flex items-center gap-1 rounded-md px-2 py-0.5 text-[11px] font-medium text-zinc-400 transition-colors hover:bg-ink-800 hover:text-zinc-100"
                >
                  {rosterOpen ? (
                    <ChevronDown className="h-3.5 w-3.5" aria-hidden />
                  ) : (
                    <ChevronRight className="h-3.5 w-3.5" aria-hidden />
                  )}
                  {rosterOpen ? "Hide list" : "Show list"}
                </button>
              ) : null}
            </div>
            <p className="mt-1 text-[11px] leading-relaxed text-zinc-500">
              {rosterGame
                ? "Every category a Zenless mod can be filed under. The bundled roster names most of them; the rest keep GameBanana's own name, and a later sync or roster update converges them onto the roster name."
                : "GameBanana's own character categories for this game — no bundled roster exists for it, so these names are the whole vocabulary browse, grouping and the picker share."}
            </p>
            {status.characters.length > 0 ? (
              rosterOpen ? (
                <ul className="mt-2.5 grid max-h-80 grid-cols-2 gap-1 overflow-y-auto pr-1 sm:grid-cols-3">
                  {status.characters.map((name) => (
                    <li
                      key={name}
                      className="flex min-w-0 items-center gap-1.5 rounded-md border border-ink-700/60 bg-ink-900/40 px-1.5 py-1"
                    >
                      <CharacterAvatar character={name} icons={status.icons} />
                      <span
                        className="truncate text-[11px] text-zinc-300"
                        title={name}
                      >
                        {name}
                      </span>
                    </li>
                  ))}
                </ul>
              ) : null
            ) : (
              <p className="mt-2 text-[11px] leading-relaxed text-zinc-500">
                No character categories yet. Sync now to read them from
                GameBanana.
              </p>
            )}
          </div>

          {rosterGame && status.auto > 0 ? (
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
          ) : null}

          {rosterGame && status.auto === 0 ? (
            <p className="text-[11px] leading-relaxed text-zinc-500">
              Every GameBanana character category is named by the roster.
            </p>
          ) : null}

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
