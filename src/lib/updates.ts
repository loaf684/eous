import type { AppUpdateInfo } from "@/types/updater";

/**
 * What "no update" means for this build.
 *
 * A check that finds nothing newer has two very different reasons, and only one
 * of them is "up to date": a build ahead of the feed (a local or
 * not-yet-published release) has nothing to install either, but claiming it is
 * the newest published release is wrong and reads as a broken updater. Shared
 * by the Settings panel and the manual-check toast so both say the same thing.
 */
export function upToDateSummary(info: AppUpdateInfo): string {
  const latest = info.latestVersion;
  if (latest && latest !== info.currentVersion) {
    return `ZZMM ${info.currentVersion} is newer than the newest published release (${latest}), so there is nothing to install.`;
  }

  return `ZZMM ${info.currentVersion} is the newest published release.`;
}
