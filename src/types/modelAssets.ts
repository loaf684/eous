/** Local copy of the community model-asset index (see
 *  `src-tauri/src/model_assets`). */
export interface ModelAssetsStatus {
  synced: boolean;
  /** Upstream commit the local copy is pinned to. */
  commit: string | null;
  /** Unix seconds of the last successful sync. */
  syncedAt: number | null;
  /** Entity folders in that commit (characters, Bangboo, NPCs). */
  characters: string[];
  /** Where the copy lives on this machine. */
  dir: string;
}