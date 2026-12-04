import { useEffect, useState } from "react";

import { api } from "@/lib/api";
import type { CharacterCategory } from "@/types/mods";

/**
 * The categories the backend can assign a mod to. The list is built in Rust
 * (`mods::catalog`), so the picker here and automatic detection share one
 * vocabulary: the roster, then the GameBanana names the daily sync saw, then
 * `UI`, `Bangboo Skins` and `Uncategorized`.
 *
 * The command is pure in-memory work, so it is re-read per mount instead of
 * cached: a sync that just added a character shows up on the next open.
 */
export function useCharacterCatalog(): CharacterCategory[] {
  const [entries, setEntries] = useState<CharacterCategory[]>([]);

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
  }, []);

  return entries;
}
