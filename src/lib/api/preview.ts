import { call, callBytes } from "@/lib/api/client";
import { probeGpuTextureSupport } from "@/lib/api/gpuSupport";
import { parsePreviewBinary } from "@/lib/api/previewBinary";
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
   *
   * Returns zero-copy `Uint8Array` mesh streams unpacked from the backend's
   * binary `ZZMP` response envelope, and advertises WebGL2 compressed texture
   * capabilities so eligible DDS textures bypass CPU decompression.
   */
  async load(
    folderName: string,
    toggles?: Record<string, string>,
  ): Promise<MeshPreview> {
    const overrides =
      toggles && Object.keys(toggles).length > 0
        ? Object.entries(toggles).map(([name, value]) => ({ name, value }))
        : null;

    const buffer = await callBytes("load_mod_preview", {
      folderName,
      toggles: overrides,
      gpuFormats: probeGpuTextureSupport(),
    });
    return parsePreviewBinary(buffer);
  },

  /**
   * Prepared bytes for one texture of the current preview — either raw RGBA or
   * concatenated GPU block-compressed mip levels matching `PreviewTexture.encoding`.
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
