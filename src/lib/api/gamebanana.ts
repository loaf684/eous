import { call } from "@/lib/api/client";
import type {
  BrowsePage,
  BrowseParams,
  BrowseShelf,
  CategoryChip,
  CharacterMapStatus,
  DownloadOutcome,
  ModDetail,
  NsfwFilter,
  UpdateCheckResult,
} from "@/types/gamebanana";

export const gamebananaApi = {
  browse(params: BrowseParams): Promise<BrowsePage> {
    return call<BrowsePage>("browse_gamebanana", { params });
  },

  detail(modId: number): Promise<ModDetail> {
    return call<ModDetail>("get_gamebanana_mod", { modId });
  },

  categories(): Promise<CategoryChip[]> {
    return call<CategoryChip[]>("get_gamebanana_categories");
  },

  /** The storefront shelf: GameBanana's trending character mods, already
   *  grouped and trimmed by the backend. */
  rails(nsfw: NsfwFilter): Promise<BrowseShelf[]> {
    return call<BrowseShelf[]>("browse_gamebanana_rails", { nsfw });
  },

  /** The current GameBanana -> roster mapping, without network access. */
  characterMap(): Promise<CharacterMapStatus> {
    return call<CharacterMapStatus>("get_character_map");
  },

  /** Refresh the mapping; `force` bypasses the once-a-day throttle. */
  syncCharacterMap(force = false): Promise<CharacterMapStatus> {
    return call<CharacterMapStatus>("sync_character_map", { force });
  },

  install(
    modId: number,
    fileId: number | null,
    replaceFolder: string | null = null,
  ): Promise<DownloadOutcome> {
    return call<DownloadOutcome>("install_gamebanana_mod", {
      modId,
      fileId,
      replaceFolder,
    });
  },

  checkUpdates(): Promise<UpdateCheckResult> {
    return call<UpdateCheckResult>("check_mod_updates");
  },

  /** Stop one GameBanana download; other running downloads keep going. */
  cancelInstall(modId: number): Promise<boolean> {
    return call<boolean>("cancel_gamebanana_install", { modId });
  },
};
