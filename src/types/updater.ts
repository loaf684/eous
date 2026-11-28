/**
 * Types mirroring the Rust models in `src-tauri/src/updater/mod.rs`.
 * Keep both sides in sync when fields change.
 */

export interface AppUpdateInfo {
  /** False when this build has no updater public key configured. */
  configured: boolean;
  currentVersion: string;
  available: boolean;
  version: string | null;
  notes: string | null;
  publishedAt: string | null;
}

export type UpdateStage = "downloading" | "installing";

export interface UpdateProgress {
  stage: UpdateStage;
  downloaded: number;
  total: number | null;
  percent: number;
}