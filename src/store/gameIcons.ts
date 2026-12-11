import { create } from "zustand";

import { api } from "@/lib/api";

interface GameIconsStore {
  /** Importer id → absolute GameBanana icon URL. A game without one is absent. */
  icons: Record<string, string>;
  load: () => Promise<void>;
}

/**
 * Game icons for the switcher at the top of the sidebar.
 *
 * Loaded once per session — the icons are branding that cannot change while the
 * app runs, and the backend caches each one for twelve hours. A failure leaves
 * the map empty, which is a supported state: the switcher draws its own tile for
 * a game without an icon, so an offline launch still switches games.
 */
let inFlight: Promise<void> | null = null;

export const useGameIconsStore = create<GameIconsStore>((set) => ({
  icons: {},

  load: () => {
    inFlight ??= api.settings.gameIcons().then(
      (icons) => {
        set({
          icons: Object.fromEntries(
            icons.flatMap((icon) =>
              icon.iconUrl ? [[icon.id, icon.iconUrl] as const] : [],
            ),
          ),
        });
      },
      () => {
        // No desktop bridge, or GameBanana is unreachable: keep the tiles.
      },
    );

    return inFlight;
  },
}));
