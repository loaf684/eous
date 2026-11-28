import { call } from "@/lib/api/client";
import type { AppUpdateInfo } from "@/types/updater";

export const updaterApi = {
  /** Ask the configured release manifest for a newer ZZMM version. */
  check(): Promise<AppUpdateInfo> {
    return call<AppUpdateInfo>("check_app_update");
  },

  /**
   * Download, verify, and install the published update. On Windows the process
   * exits once the installer starts, so this promise does not resolve then.
   */
  install(): Promise<void> {
    return call<void>("install_app_update");
  },
};