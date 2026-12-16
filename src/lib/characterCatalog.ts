import { useEffect, useState } from "react";

import { api } from "@/lib/api";
import { useBrowseStore } from "@/store/browse";
import { useSettingsStore } from "@/store/settings";
import type { CharacterCategory } from "@/types/mods";

/**
 * The categories the backend can assign a mod to. The list is built in Rust
 * (`mods::catalog`), so the picker here and automatic detection share one
 * vocabulary: the roster, then the GameBanana names the daily sync saw, then
 * `UI`, `Bangboo Skins` and `Uncategorized`.
 *
 * Re-reads whenever the active game switches or a fresh character-map sync
 * arrives so pickers always reflect the current game's vocabulary.
 */
export function useCharacterCatalog(): CharacterCategory[] {
  const [entries, setEntries] = useState<CharacterCategory[]>([]);
  const activeGame = useSettingsStore((state) => state.view?.settings.game);
  const mapVersion = useBrowseStore(
    (state) =>
      `${state.characterMap?.game ?? ""}:${state.characterMap?.fetchedAt ?? 0}:${state.characterMap?.subcategories ?? 0}`,
  );

  useEffect(() => {
    let active = true;

    void api.mods.listCharacterCategories().then(
      (next) => {
        if (active) setEntries(next);
      },
      () => {
        // A failure only costs the suggestions; the picker keeps free text.
      },
    );

    return () => {
      active = false;
    };
  }, [activeGame, mapVersion]);

  return entries;
}
