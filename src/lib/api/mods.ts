import { call } from "@/lib/api/client";
import type {
  ApplyModStatesResult,
  BulkActionResult,
  CharacterCategory,
  LibraryHealthReport,
  LoadoutApplyResult,
  LoadoutSummary,
  ModDetails,
  ModScanResult,
  ModStateUpdate,
  SetModEnabledResult,
} from "@/types/mods";

export const modsApi = {
  scan(): Promise<ModScanResult> {
    return call<ModScanResult>("scan_mods");
  },

  setEnabled(folderName: string, enabled: boolean): Promise<SetModEnabledResult> {
    return call<SetModEnabledResult>("set_mod_enabled", { folderName, enabled });
  },

  setFavorite(folderName: string, favorite: boolean): Promise<ModScanResult> {
    return call<ModScanResult>("set_mod_favorite", { folderName, favorite });
  },

  setTags(folderName: string, tags: string[]): Promise<ModScanResult> {
    return call<ModScanResult>("set_mod_tags", { folderName, tags });
  },

  savePreviewBytes(folderName: string, bytes: Uint8Array): Promise<ModScanResult> {
    return call<ModScanResult>("save_mod_preview_bytes", {
      folderName,
      bytes: Array.from(bytes),
    });
  },

  bulkDelete(folders: string[]): Promise<BulkActionResult> {
    return call<BulkActionResult>("bulk_delete_mods", { folders });
  },

  bulkSetCharacter(
    folders: string[],
    character: string | null,
  ): Promise<BulkActionResult> {
    return call<BulkActionResult>("bulk_set_mod_character", { folders, character });
  },

  bulkAddTag(folders: string[], tag: string): Promise<BulkActionResult> {
    return call<BulkActionResult>("bulk_add_mod_tag", { folders, tag });
  },

  remove(folderName: string): Promise<ModScanResult> {
    return call<ModScanResult>("delete_mod", { folderName });
  },

  /** `null` opens the Mods folder itself. */
  openFolder(folderName: string | null = null): Promise<void> {
    return call<void>("open_mod_folder", { folderName });
  },

  getDetails(folderName: string): Promise<ModDetails> {
    return call<ModDetails>("get_mod_details", { folderName });
  },

  setNotes(folderName: string, notes: string): Promise<ModScanResult> {
    return call<ModScanResult>("set_mod_notes", { folderName, notes });
  },

  rename(folderName: string, newName: string): Promise<ModScanResult> {
    return call<ModScanResult>("rename_mod", { folderName, newName });
  },

  /** `null` means the native picker was cancelled. */
  changePreview(folderName: string): Promise<ModScanResult | null> {
    return call<ModScanResult | null>("change_mod_preview", { folderName });
  },

  openUrl(url: string): Promise<void> {
    return call<void>("open_external_url", { url });
  },

  applyStates(updates: ModStateUpdate[]): Promise<ApplyModStatesResult> {
    return call<ApplyModStatesResult>("apply_mod_states", { updates });
  },

  setCharacter(
    folderName: string,
    character: string | null,
  ): Promise<ModScanResult> {
    return call<ModScanResult>("set_mod_character", { folderName, character });
  },

  /** Every category a mod can be assigned to, in display order. */
  listCharacterCategories(): Promise<CharacterCategory[]> {
    return call<CharacterCategory[]>("list_character_categories");
  },

  listLoadouts(): Promise<LoadoutSummary[]> {
    return call<LoadoutSummary[]>("list_loadouts");
  },

  saveLoadout(name: string): Promise<LoadoutSummary> {
    return call<LoadoutSummary>("save_loadout", { name });
  },

  saveLoadoutFromSelection(
    name: string,
    folders: string[],
  ): Promise<LoadoutSummary> {
    return call<LoadoutSummary>("save_loadout_from_selection", { name, folders });
  },

  deleteLoadout(name: string): Promise<void> {
    return call<void>("delete_loadout", { name });
  },

  applyLoadout(name: string): Promise<LoadoutApplyResult> {
    return call<LoadoutApplyResult>("apply_loadout", { name });
  },

  scanHealth(): Promise<LibraryHealthReport> {
    return call<LibraryHealthReport>("scan_library_health");
  },
};
