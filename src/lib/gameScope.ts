import { useBrowseStore } from "@/store/browse";
import { useCharacterFixStore } from "@/store/characterFix";
import { useFixerStore } from "@/store/fixer";
import { useHotkeysStore } from "@/store/hotkeys";
import { useLoadoutsStore } from "@/store/loadouts";
import { useModsStore } from "@/store/mods";
import { usePreviewStore } from "@/store/preview";
import { useUpdatesStore } from "@/store/updates";

/**
 * Drop every piece of client state that belongs to the game being left.
 *
 * The backend keeps one Mods folder, one loadout file, one fixer state and one
 * character map per importer, so the UI must not carry the previous game's rows,
 * filters, loadouts or conflicts into the next one: switching profiles is a
 * change of library, not a filter over one.
 *
 * Page-local state (a fixer scan, an expanded row, a selected detail) is covered
 * by `AppShell` remounting the routed element, which is keyed by the active
 * game. This clears what outlives a page — the stores the shell, the mod panel
 * and the list pages read.
 */
export function resetGameScopedState() {
  useModsStore.getState().setResult(null);
  useBrowseStore.getState().resetForGame();
  useFixerStore.getState().resetForGame();
  useUpdatesStore.getState().reset();
  useLoadoutsStore.getState().reset();
  useHotkeysStore.getState().clearConflicts();
  usePreviewStore.getState().clear();
  useCharacterFixStore.getState().clear();
}
