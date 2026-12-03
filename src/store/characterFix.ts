import { create } from "zustand";

import { useModsStore } from "@/store/mods";
import type { InstalledMod } from "@/types/mods";

/** One freshly installed mod whose character the app could not settle. */
export interface CharacterFix {
  folderName: string;
  displayName: string;
  /** What the scan guessed, empty when it had no idea at all. */
  guessed: string;
}

interface CharacterFixStore {
  /** Mods waiting for the user to name a character, oldest first. */
  queue: CharacterFix[];
  /**
   * Offer the dialog for the mods in `folderNames` the scan could not place. Read
   * from the scan result rather than from the install response: that response
   * carries folder names only, and the fresh scan is where the guess lives.
   */
  offer: (folderNames: string[]) => void;
  /** Drop one mod from the queue, after the user assigned or skipped it. */
  resolve: (folderName: string) => void;
  clear: () => void;
}

/**
 * True when the scan's character is a guess worth confirming: no character at
 * all, the catch-all bucket, or a name read out of the mod's own contents
 * (a resource file name, free text) rather than out of its names or hashes.
 */
export function needsCharacter(mod: InstalledMod): boolean {
  const character = mod.character.trim();
  return !character || character === "Uncategorized" || mod.characterInferred;
}

/**
 * The post-install character prompt. Installing a mod the app cannot place (an
 * archive whose folder name is just `eldreda`, a pack with no INI names) used to
 * leave it under "Uncategorized" with nothing to say about it; the dialog asks
 * once, writes the answer to the mod's sidecar, and the mod moves into the right
 * group on the spot.
 */
export const useCharacterFixStore = create<CharacterFixStore>((set, get) => ({
  queue: [],

  offer: (folderNames) => {
    if (folderNames.length === 0) return;

    const wanted = new Set(folderNames);
    const mods = useModsStore.getState().result?.mods ?? [];
    const queued = new Set(get().queue.map((fix) => fix.folderName));

    const found: CharacterFix[] = [];
    for (const mod of mods) {
      if (!wanted.has(mod.folderName) || queued.has(mod.folderName)) continue;
      if (!needsCharacter(mod)) continue;
      found.push({
        folderName: mod.folderName,
        displayName: mod.displayName,
        guessed: mod.character.trim(),
      });
    }

    if (found.length > 0) set({ queue: [...get().queue, ...found] });
  },

  resolve: (folderName) =>
    set({ queue: get().queue.filter((fix) => fix.folderName !== folderName) }),

  clear: () => set({ queue: [] }),
}));
