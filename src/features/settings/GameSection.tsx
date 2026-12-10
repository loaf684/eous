import { Loader2 } from "lucide-react";

import { Badge } from "@/components/ui/Badge";
import { Panel } from "@/components/ui/Panel";
import { cn } from "@/lib/cn";
import { useSettingsStore } from "@/store/settings";
import type { GameSummary } from "@/types/settings";

/**
 * The game profile switcher. One XXMI Launcher install can host several
 * importers; each one has its own Mods folder, and every feature of the app
 * (Installed, Browse, Fixer, Preview) follows the active game.
 */
export function GameSection() {
  const view = useSettingsStore((state) => state.view);
  const switchingGame = useSettingsStore((state) => state.switchingGame);
  const setActiveGame = useSettingsStore((state) => state.setActiveGame);

  if (!view) return null;

  const active = view.games.find((entry) => entry.active);

  return (
    <Panel
      eyebrow="Game profile"
      title={active ? active.game : "No game selected"}
      description="Every game the app can manage. Switching points Installed, Browse, Fixer and Preview at that game's Mods folder; each game keeps its own link."
      action={
        switchingGame ? (
          <Badge tone="cyan">
            <Loader2 className="mr-1 h-3 w-3 animate-spin" />
            Switching…
          </Badge>
        ) : active?.modsDirState.valid ? (
          <Badge tone="acid">{active.modsDirState.modCount} mods linked</Badge>
        ) : (
          <Badge tone="muted">Folder not linked</Badge>
        )
      }
    >
      <ul className="grid gap-2 sm:grid-cols-2 xl:grid-cols-3">
        {view.games.map((game) => (
          <GameTile
            key={game.id}
            game={game}
            disabled={switchingGame}
            onSelect={() => void setActiveGame(game.id)}
          />
        ))}
      </ul>
      <p className="mt-3 text-[11px] leading-relaxed text-zinc-500">
        Browse and search use each game&apos;s own GameBanana category tree, and
        character detection follows the game&apos;s roster.
      </p>
    </Panel>
  );
}

function GameTile({
  game,
  disabled,
  onSelect,
}: {
  game: GameSummary;
  disabled: boolean;
  onSelect: () => void;
}) {
  return (
    <li>
      <button
        type="button"
        onClick={onSelect}
        disabled={disabled || game.active}
        className={cn(
          "w-full rounded-lg border px-3 py-2.5 text-left transition",
          game.active
            ? "border-acid-400/60 bg-acid-400/10"
            : "border-ink-700/70 bg-ink-950/40 hover:border-ink-600 hover:bg-ink-900",
          disabled && "cursor-not-allowed opacity-60",
        )}
      >
        <span className="flex items-center justify-between gap-2">
          <span className="font-display text-[13px] font-semibold text-zinc-100">
            {game.game}
          </span>
          <span className="font-mono text-[10px] uppercase tracking-[0.16em] text-zinc-500">
            {game.id}
          </span>
        </span>
        <span className="mt-0.5 flex items-center justify-between gap-2 text-[11px] text-zinc-500">
          <span className="truncate">{game.modsDir ?? "No Mods folder linked"}</span>
          {game.modsDirState.valid ? (
            <span className="shrink-0 text-zinc-400">
              {game.modsDirState.modCount}
            </span>
          ) : null}
        </span>
      </button>
    </li>
  );
}