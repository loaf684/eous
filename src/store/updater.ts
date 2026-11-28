import { create } from "zustand";

import { api } from "@/lib/api";
import { toUserMessage } from "@/lib/errors";
import { toast } from "@/store/toasts";
import type { AppUpdateInfo, UpdateProgress } from "@/types/updater";

export type UpdateStatus =
  | "idle"
  | "checking"
  | "up-to-date"
  | "available"
  | "downloading"
  | "installing"
  | "error"
  | "not-configured";

const DISMISS_KEY = "zzmm.dismissedUpdate";

/** A dismissed version stays dismissed across launches; Settings still shows it. */
function readDismissedVersion(): string | null {
  try {
    return localStorage.getItem(DISMISS_KEY);
  } catch {
    return null;
  }
}

interface UpdaterStore {
  status: UpdateStatus;
  info: AppUpdateInfo | null;
  error: string | null;
  progress: UpdateProgress | null;
  dismissedVersion: string | null;
  /** `manual` surfaces the outcome in a toast; the startup check stays quiet. */
  check: (options?: { manual?: boolean }) => Promise<void>;
  install: () => Promise<void>;
  dismiss: () => void;
  setProgress: (progress: UpdateProgress) => void;
}

export const useUpdaterStore = create<UpdaterStore>((set, get) => ({
  status: "idle",
  info: null,
  error: null,
  progress: null,
  dismissedVersion: readDismissedVersion(),

  check: async ({ manual = false } = {}) => {
    const { status } = get();
    if (
      status === "checking" ||
      status === "downloading" ||
      status === "installing"
    ) {
      return;
    }

    set({ status: "checking", error: null });

    try {
      const info = await api.updater.check();

      if (!info.configured) {
        set({ status: "not-configured", info, error: null });
        if (manual) {
          toast.error(
            "Updates are not configured",
            "This build has no updater public key, so it cannot verify a download.",
          );
        }
        return;
      }

      if (info.available) {
        set({ status: "available", info, error: null });
        if (manual) {
          toast.success(
            `ZZMM ${info.version} is available`,
            "Install it from here or from Settings.",
          );
        }
        return;
      }

      set({ status: "up-to-date", info, error: null });
      if (manual) {
        toast.success(
          "You're up to date",
          `ZZMM ${info.currentVersion} is the newest published release.`,
        );
      }
    } catch (error) {
      const message = toUserMessage(error);
      set({ status: "error", error: message });
      // The automatic startup check must not toast on a flaky network.
      if (manual) toast.error("Update check failed", message);
    }
  },

  install: async () => {
    const { status, info } = get();
    if (status === "downloading" || status === "installing") return;
    if (!info?.available) {
      toast.error("No update to install", "Check for updates again first.");
      return;
    }

    set({
      status: "downloading",
      error: null,
      progress: { stage: "downloading", downloaded: 0, total: null, percent: 0 },
    });

    try {
      // On Windows the app exits inside this call once the installer starts, so
      // reaching the next line means the install did not hand off.
      await api.updater.install();
      set({
        status: "error",
        progress: null,
        error: "The installer could not be started. Restart ZZMM and try again.",
      });
    } catch (error) {
      const message = toUserMessage(error);
      set({ status: "error", progress: null, error: message });
      toast.error("Update failed", message);
    }
  },

  dismiss: () => {
    const version = get().info?.version ?? null;
    set({ dismissedVersion: version });
    try {
      if (version) localStorage.setItem(DISMISS_KEY, version);
    } catch {
      // A blocked localStorage only costs us the remembered dismissal.
    }
  },

  setProgress: (progress) => {
    const { status } = get();
    if (status !== "downloading" && status !== "installing") return;

    set({
      progress,
      status: progress.stage === "installing" ? "installing" : "downloading",
    });
  },
}));