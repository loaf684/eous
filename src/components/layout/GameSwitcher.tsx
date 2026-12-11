import { useEffect, useRef, useState } from "react";
import { Check, ChevronDown, Loader2 } from "lucide-react";

import { cn } from "@/lib/cn";
import { useGameIconsStore } from "@/store/gameIcons";
import { useSettingsStore } from "@/store/settings";
import type { GameSummary } from "@/types/settings";

/**
 * The game switcher, at the top of the sidebar.
 *
 * One XXMI Launcher install can host several importers, each with its own Mods
 * folder, so the profile is a first-class control rather than a row of cards on
 * a settings page: the button shows the game being managed, the list shows every
 * game the launcher can mod with that game's own icon, and switching repoints
 * Installed, Browse, Fixer and Preview.
 */
export function GameSwitcher() {
  const view = useSettingsStore((state) => state.view);
  const switchingGame = useSettingsStore((state) => state.switchingGame);
  const setActiveGame = useSettingsStore((state) => state.setActiveGame);
  const icons = useGameIconsStore((state) => state.icons);

  const [open, setOpen] = useState(false);
  const root = useRef<HTMLDivElement>(null);

  // The list is a popover: anything outside it, or Escape, closes it.
  useEffect(() => {
    if (!open) return;

    const onPointerDown = (event: PointerEvent) => {
      if (!root.current?.contains(event.target as Node)) setOpen(false);
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") setOpen(false);
    };

    document.addEventListener("pointerdown", onPointerDown);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [open]);

  const active = view?.games.find((entry) => entry.active);

  // Before the settings load there is no game to name; the switcher is a control
  // for that view, so it stays out of the way instead of guessing.
  if (!view || !active) return null;

  return (
    <div ref={root} className="relative px-2 pt-3">
      <button
        type="button"
        onClick={() => setOpen((value) => !value)}
        disabled={switchingGame}
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-label={`Game profile: ${active.game}. Change game`}
        className={cn(
          "flex w-full items-center gap-2.5 rounded-lg border px-1.5 py-1.5 text-left transition-colors duration-150 ease-smooth",
          open
            ? "border-ink-700 bg-ink-900"
            : "border-transparent hover:border-ink-700/70 hover:bg-ink-900/70",
          switchingGame && "cursor-not-allowed opacity-70",
        )}
      >
        <GameTile game={active} url={icons[active.id]} size="md" />
        <span className="min-w-0 flex-1">
          <span className="block truncate font-display text-[13px] font-semibold tracking-tight text-zinc-100">
            {active.game}
          </span>
          <span className="block truncate font-mono text-[10px] uppercase tracking-[0.16em] text-zinc-500">
            {active.id}
          </span>
        </span>
        {switchingGame ? (
          <Loader2 className="h-3.5 w-3.5 shrink-0 animate-spin text-acid-400" aria-hidden />
        ) : (
          <ChevronDown
            aria-hidden
            className={cn(
              "h-4 w-4 shrink-0 text-zinc-600 transition-transform duration-150",
              open && "rotate-180",
            )}
          />
        )}
      </button>

      {open ? (
        <ul
          role="listbox"
          aria-label="Games"
          className="absolute left-2 right-2 top-full z-[90] mt-1 max-h-[min(28rem,70vh)] overflow-y-auto rounded-lg border border-ink-700 bg-ink-900 p-1 shadow-pop"
        >
          {view.games.map((game) => (
            <li key={game.id}>
              <button
                type="button"
                role="option"
                aria-selected={game.active}
                onClick={() => {
                  setOpen(false);
                  if (!game.active) void setActiveGame(game.id);
                }}
                className={cn(
                  "flex w-full items-center gap-2.5 rounded-md px-1.5 py-1.5 text-left transition-colors duration-150 ease-smooth",
                  game.active
                    ? "bg-ink-800 text-zinc-50"
                    : "text-zinc-400 hover:bg-ink-800/60 hover:text-zinc-200",
                )}
              >
                <GameTile game={game} url={icons[game.id]} size="sm" />
                <span className="min-w-0 flex-1">
                  <span className="block truncate text-[12px] font-medium">
                    {game.game}
                  </span>
                  <span className="block truncate font-mono text-[10px] uppercase tracking-[0.12em] text-zinc-500">
                    {game.id}
                  </span>
                </span>
                {game.active ? (
                  <Check className="h-3.5 w-3.5 shrink-0 text-acid-400" aria-hidden />
                ) : null}
              </button>
            </li>
          ))}
        </ul>
      ) : null}
    </div>
  );
}

/**
 * A game's icon, or — because GameBanana has no icon for every game, and an
 * offline launch has none at all — a tile carrying the game's own abbreviation.
 */
function GameTile({
  game,
  url,
  size,
}: {
  game: GameSummary;
  url: string | undefined;
  size: "sm" | "md";
}) {
  const box = size === "md" ? "h-8 w-8" : "h-6 w-6";

  if (url) {
    return (
      <img
        src={url}
        alt=""
        className={cn(box, "shrink-0 rounded-md bg-ink-950 object-contain")}
      />
    );
  }

  return (
    <span
      aria-hidden
      className={cn(
        box,
        "flex shrink-0 items-center justify-center rounded-md border border-ink-700 bg-ink-950 font-mono text-acid-300",
        size === "md" ? "text-[9px]" : "text-[8px]",
      )}
    >
      {initials(game.game)}
    </span>
  );
}

/**
 * Initials of a game's name — `ZZZ`, `HSR`, `GI` — for the tile that stands in
 * for a game GameBanana has no icon for, and for every game on an offline
 * launch. Punctuation is dropped, so `Honkai: Star Rail` reads as three words.
 */
function initials(game: string): string {
  return game
    .split(/\s+/)
    .map((word) => word.replace(/[^\p{L}\p{N}]/gu, "").charAt(0))
    .join("")
    .slice(0, 3)
    .toUpperCase();
}
