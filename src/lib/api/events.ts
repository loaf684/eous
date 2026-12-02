import { listen, type UnlistenFn } from "@tauri-apps/api/event";

import type { DownloadProgress } from "@/types/gamebanana";
import type { InstallProgress } from "@/types/installer";
import type { ModScanProgress } from "@/types/mods";
import type { PreviewToggleSync } from "@/types/preview";
import type { UpdateProgress } from "@/types/updater";

export const MOD_SCAN_PROGRESS_EVENT = "mods:scan-progress";
export const INSTALL_PROGRESS_EVENT = "install:progress";
export const DOWNLOAD_PROGRESS_EVENT = "download:progress";
export const UPDATE_PROGRESS_EVENT = "update:progress";
export const PREVIEW_TOGGLE_SYNC_EVENT = "preview:toggles-sync";

/** Subscribe to backend scan progress. The caller owns the returned unlistener. */
export function onModScanProgress(
  handler: (progress: ModScanProgress) => void,
): Promise<UnlistenFn> {
  return listen<ModScanProgress>(MOD_SCAN_PROGRESS_EVENT, (event) => {
    handler(event.payload);
  });
}

/** Subscribe to archive install progress. */
export function onInstallProgress(
  handler: (progress: InstallProgress) => void,
): Promise<UnlistenFn> {
  return listen<InstallProgress>(INSTALL_PROGRESS_EVENT, (event) => {
    handler(event.payload);
  });
}

/** Subscribe to GameBanana download/install progress. */
export function onDownloadProgress(
  handler: (progress: DownloadProgress) => void,
): Promise<UnlistenFn> {
  return listen<DownloadProgress>(DOWNLOAD_PROGRESS_EVENT, (event) => {
    handler(event.payload);
  });
}

/** Subscribe to in-app update download/install progress. */
export function onUpdateProgress(
  handler: (progress: UpdateProgress) => void,
): Promise<UnlistenFn> {
  return listen<UpdateProgress>(UPDATE_PROGRESS_EVENT, (event) => {
    handler(event.payload);
  });
}

/**
 * Subscribe to the toggle watcher. It reports every re-application after the
 * running game rewrites `d3dx_user.ini`, and why it stopped.
 */
export function onPreviewToggleSync(
  handler: (status: PreviewToggleSync) => void,
): Promise<UnlistenFn> {
  return listen<PreviewToggleSync>(PREVIEW_TOGGLE_SYNC_EVENT, (event) => {
    handler(event.payload);
  });
}
