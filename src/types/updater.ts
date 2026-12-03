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
  /**
   * The version the release feed advertises, even when it is not newer than this
   * build. A local (or not-yet-published) build is *ahead* of the feed, not
   * "up to date", and saying so is the difference between a working check and
   * one that looks broken.
   */
  latestVersion: string | null;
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