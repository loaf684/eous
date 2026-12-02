import { call } from "@/lib/api/client";
import type {
  MeshPreview,
  PreviewToggleSave,
  PreviewToggleState,
  PreviewTogglesReset,
} from "@/types/preview";

export const previewApi = {
  /**
   * Build the preview for one mod. `toggles` are the viewer's explicit
   * `$variable` choices; the backend ignores names the mod does not gate on.
   */
  load(
    folderName: string,
    toggles?: Record<string, string>,
  ): Promise<MeshPreview> {
    const overrides =
      toggles && Object.keys(toggles).length > 0
        ? Object.entries(toggles).map(([name, value]) => ({ name, value }))
        : null;

    return call<MeshPreview>("load_mod_preview", {
      folderName,
      toggles: overrides,
    });
  },

  /**
   * The toggle values the app remembers for one mod, so switching, disabling
   * and restarting never lose them. Values the mod no longer declares are
   * dropped, and values written before this store existed are adopted from
   * `d3dx_user.ini`.
   */
  async toggles(folderName: string): Promise<Record<string, string>> {
    const state = await call<PreviewToggleState>("get_preview_toggles", {
      folderName,
    });
    return Object.fromEntries(
      state.values.map((entry) => [entry.name, entry.value]),
    );
  },

  /**
   * Persist the viewer's choices where the loader reads them (`d3dx_user.ini`
   * under the declaring INI's namespace) and in the app's own record, so the
   * game starts on the same variant the preview shows. Only toggles the mod
   * declares are written; the rest come back in `missing`/`ambiguous`.
   */
  save(
    folderName: string,
    values: Record<string, string>,
  ): Promise<PreviewToggleSave> {
    const list = Object.entries(values).map(([name, value]) => ({ name, value }));
    return call<PreviewToggleSave>("save_preview_toggles", {
      folderName,
      values: list,
    });
  },

  /**
   * Forget the mod's stored values, in the app's record and in `d3dx_user.ini`,
   * so the mod's own `[Constants]` defaults apply again.
   */
  reset(folderName: string): Promise<PreviewTogglesReset> {
    return call<PreviewTogglesReset>("reset_preview_toggles", { folderName });
  },
};