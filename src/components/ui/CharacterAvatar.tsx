import { useEffect, useMemo, useState } from "react";

import { characterIcon, characterIconFrom } from "@/lib/characterIcons";
import { cn } from "@/lib/cn";
import { useBrowseStore } from "@/store/browse";
import { useSettingsStore } from "@/store/settings";

interface CharacterAvatarProps {
  character: string;
  active?: boolean;
  /** `sm` for navigation rows, `xs` for dense card metadata. */
  size?: "xs" | "sm";
  /** Icons to draw from. Defaults to the browse store's mapping; a panel that
   *  holds its own fresher status (Settings) passes that instead. */
  icons?: ReadonlyArray<{ character: string; url: string; path?: string | null }>;
  className?: string;
}

/**
 * Circular character portrait. The bundled roster image comes first (Zenless);
 * a character the roster does not ship uses the icon from the daily GameBanana
 * sync — the wiki's portrait for Zenless, GameBanana's own category image for
 * every other game — and with neither, the name's initial.
 */
export function CharacterAvatar({
  character,
  active = false,
  size = "sm",
  icons,
  className,
}: CharacterAvatarProps) {
  const [failed, setFailed] = useState(false);
  const storedIcons = useBrowseStore((state) => state.characterMap?.icons);
  const activeGame = useSettingsStore((state) => state.view?.settings.game);
  const categoryIcons = icons ?? storedIcons;
  const allowBundledZzmiIcon = !activeGame || activeGame.toUpperCase() === "ZZMI";

  useEffect(() => {
    setFailed(false);
  }, [character, activeGame]);

  const src = useMemo(
    () =>
      failed
        ? null
        : (allowBundledZzmiIcon ? characterIcon(character) : null) ??
          characterIconFrom(categoryIcons, character),
    [character, categoryIcons, failed, allowBundledZzmiIcon],
  );

  return (
    <span
      aria-hidden
      className={cn(
        "flex shrink-0 items-center justify-center overflow-hidden rounded-full border font-mono",
        size === "xs" ? "h-4 w-4 text-[8px]" : "h-6 w-6 text-[9px]",
        active
          ? "border-acid-400/50 bg-acid-400/10 text-acid-300"
          : "border-ink-700 bg-ink-900 text-zinc-500",
        className,
      )}
    >
      {src ? (
        <img
          src={src}
          alt=""
          draggable={false}
          className="h-full w-full object-cover"
          onError={() => setFailed(true)}
        />
      ) : (
        (character.trim().slice(0, 1) || "?").toUpperCase()
      )}
    </span>
  );
}