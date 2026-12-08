import { call, callBytes } from "@/lib/api/client";
import type {
  MeshPreview,
  PreviewToggle,
  PreviewToggleSave,
  PreviewToggleState,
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
   * The prepared RGBA for one colour map of the current preview, as bytes.
   *
   * The key comes from the preview payload. Nothing is encoded for transport:
   * the loader hands over the pixels it decoded.
   */
  bytes(key: string): Promise<ArrayBuffer> {
    return callBytes("load_preview_texture_bytes", { key });
  },

  /**
   * The switches the mod offers, for a preview that is already on screen.
   *
   * Building the list re-walks every INI once per candidate value, so on a mod
   * with many selectors it costs more than the mesh does; the viewer asks for
   * the model first and for the controls when they are ready.
   */
  controls(
    folderName: string,
    toggles?: Record<string, string>,
  ): Promise<PreviewToggle[]> {
    const overrides =
      toggles && Object.keys(toggles).length > 0
        ? Object.entries(toggles).map(([name, value]) => ({ name, value }))
        : null;

    return call<PreviewToggle[]>("load_mod_preview_controls", {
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
};