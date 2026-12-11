import { Loader2 } from "lucide-react";

import { Badge } from "@/components/ui/Badge";
import { Panel } from "@/components/ui/Panel";
import { useSettingsStore } from "@/store/settings";

/**
 * The active game profile, in detail.
 *
 * Switching lives in the sidebar's game switcher, which is in reach from every
 * page; this panel is where the importer, the linked Mods folder and the
 * GameBanana row the profile is keyed to are spelled out.
 */
export function GameSection() {
  const view = useSettingsStore((state) => state.view);
  const switchingGame = useSettingsStore((state) => state.switchingGame);

  if (!view) return null;

  const active = view.games.find((entry) => entry.active);

  return (
    <Panel
      eyebrow="Game profile"
      title={active ? `Managing ${active.game}` : "No game selected"}
      description="Switch games from the switcher at the top of the sidebar. Every game keeps its own Mods folder link, so Installed, Browse, Fixer and Preview follow the active one."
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
      <dl className="grid gap-y-1.5 text-[11px] sm:grid-cols-[6.5rem_1fr]">
        <dt className="text-zinc-500">Importer</dt>
        <dd className="font-mono text-zinc-300">{active?.importer ?? "—"}</dd>
        <dt className="text-zinc-500">Mods folder</dt>
        <dd
          className="min-w-0 truncate font-mono text-zinc-300"
          title={active?.modsDir ?? undefined}
        >
          {active?.modsDir ?? "Not linked yet"}
        </dd>
        <dt className="text-zinc-500">GameBanana</dt>
        <dd className="font-mono text-zinc-300">
          {active ? `game ${active.gameBananaId}` : "—"}
        </dd>
      </dl>

      <p className="mt-3 text-[11px] leading-relaxed text-zinc-500">
        Browse and search use each game&apos;s own GameBanana category tree, and
        character detection follows the game&apos;s roster.
      </p>
    </Panel>
  );
}
