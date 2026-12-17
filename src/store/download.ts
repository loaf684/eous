import { create } from "zustand";

import { api } from "@/lib/api";
import { ApiError } from "@/lib/api/client";
import { toUserMessage } from "@/lib/errors";
import { useCharacterFixStore } from "@/store/characterFix";
import { useModsStore } from "@/store/mods";
import { toast } from "@/store/toasts";
import type { DownloadProgress } from "@/types/gamebanana";

export interface InstallTarget {
  modId: number;
  name: string;
  fileId?: number | null;
  /** Existing folder being updated; disabled after a successful install. */
  replaceFolder?: string | null;
}

/** One in-flight or queued GameBanana download. Keyed by mod ID so unrelated
 *  mods never share progress, errors, or a cancel request. */
export interface DownloadJob {
  name: string;
  cancelling: boolean;
  progress: DownloadProgress | null;
}

export type DownloadQueueStatus =
  | "queued"
  | "downloading"
  | "installing"
  | "completed"
  | "failed"
  | "cancelled";

export interface DownloadQueueItem {
  modId: number;
  name: string;
  target: InstallTarget;
  status: DownloadQueueStatus;
  cancelling: boolean;
  progress: DownloadProgress | null;
  error: string | null;
  updatedAt: number;
}

interface PendingEntry {
  target: InstallTarget;
  resolve: (ok: boolean) => void;
}

interface DownloadStore {
  /** Active + queued downloads by GameBanana mod ID (for per-mod buttons). */
  jobs: Record<number, DownloadJob>;
  /** Full visible download queue (active, queued, and recent finished items). */
  queue: DownloadQueueItem[];
  install: (target: InstallTarget) => Promise<boolean>;
  cancel: (modId: number) => Promise<void>;
  retry: (modId: number) => Promise<boolean>;
  dismiss: (modId: number) => void;
  clearFinished: () => void;
  setProgress: (progress: DownloadProgress | null) => void;
}

const MAX_CONCURRENT = 2;
const MAX_HISTORY = 12;

export const useDownloadStore = create<DownloadStore>((set, get) => {
  const pending: PendingEntry[] = [];
  const running = new Set<number>();

  const upsertQueueItem = (item: DownloadQueueItem) => {
    set((state) => {
      const rest = state.queue.filter((entry) => entry.modId !== item.modId);
      const next = [item, ...rest];
      // Keep all active/queued items plus up to MAX_HISTORY settled items.
      const active = next.filter(
        (e) =>
          e.status === "downloading" ||
          e.status === "installing" ||
          e.status === "queued",
      );
      const settled = next
        .filter(
          (e) =>
            e.status === "completed" ||
            e.status === "failed" ||
            e.status === "cancelled",
        )
        .slice(0, MAX_HISTORY);
      return { queue: [...active, ...settled] };
    });
  };

  const patchQueueItem = (
    modId: number,
    patch: Partial<DownloadQueueItem>,
  ) => {
    set((state) => ({
      queue: state.queue.map((entry) =>
        entry.modId === modId
          ? { ...entry, ...patch, updatedAt: Date.now() }
          : entry,
      ),
    }));
  };

  const pump = () => {
    while (running.size < MAX_CONCURRENT && pending.length > 0) {
      const next = pending.shift();
      if (!next) break;
      void runEntry(next);
    }
  };

  const runEntry = async ({ target, resolve }: PendingEntry) => {
    running.add(target.modId);

    const startProgress: DownloadProgress = {
      modId: target.modId,
      name: target.name,
      stage: "downloading",
      percent: 0,
      received: 0,
      total: 0,
      message: "Preparing download…",
    };

    set((state) => ({
      jobs: {
        ...state.jobs,
        [target.modId]: {
          name: target.name,
          cancelling: false,
          progress: startProgress,
        },
      },
    }));
    patchQueueItem(target.modId, {
      status: "downloading",
      cancelling: false,
      progress: startProgress,
      error: null,
    });

    let succeeded = false;
    try {
      const outcome = await api.gamebanana.install(
        target.modId,
        target.fileId ?? null,
        target.replaceFolder ?? null,
      );

      const where = outcome.installed.join(", ");
      toast.success(
        `${outcome.modName} installed`,
        outcome.replacedFolder
          ? `${where}. The previous version "${outcome.replacedFolder}" was disabled.`
          : where || undefined,
      );

      if (outcome.warnings.length > 0) {
        toast.info("Installed with warnings", outcome.warnings[0]);
      }

      patchQueueItem(target.modId, {
        status: "completed",
        cancelling: false,
        progress: {
          modId: target.modId,
          name: target.name,
          stage: "done",
          percent: 100,
          received: 0,
          total: 0,
          message: where ? `Installed ${where}` : "Installed",
        },
        error: null,
      });

      await useModsStore.getState().scan();
      useCharacterFixStore.getState().offer(outcome.installed);
      succeeded = true;
    } catch (error) {
      if (error instanceof ApiError && error.code === "install_cancelled") {
        toast.info("Installation cancelled", "No mod folder was installed.");
        patchQueueItem(target.modId, {
          status: "cancelled",
          cancelling: false,
          error: "Cancelled",
        });
      } else {
        const message = toUserMessage(error);
        toast.error("Install failed", message);
        patchQueueItem(target.modId, {
          status: "failed",
          cancelling: false,
          error: message,
        });
      }
    } finally {
      running.delete(target.modId);
      set((state) => {
        const jobs = { ...state.jobs };
        delete jobs[target.modId];
        return { jobs };
      });
      resolve(succeeded);
      pump();
    }
  };

  return {
    jobs: {},
    queue: [],

    setProgress: (progress) => {
      if (!progress) return;

      set((state) => {
        const job = state.jobs[progress.modId];
        if (!job) return {};

        const nextStatus: DownloadQueueStatus =
          progress.stage === "installing" ? "installing" : "downloading";

        return {
          jobs: {
            ...state.jobs,
            [progress.modId]: { ...job, progress },
          },
          queue: state.queue.map((entry) =>
            entry.modId === progress.modId
              ? {
                  ...entry,
                  status: nextStatus,
                  progress,
                  updatedAt: Date.now(),
                }
              : entry,
          ),
        };
      });
    },

    install: (target) => {
      // Prevent duplicate active or queued entries for the same mod ID.
      if (get().jobs[target.modId]) return Promise.resolve(false);

      const queuedProgress: DownloadProgress = {
        modId: target.modId,
        name: target.name,
        stage: "downloading",
        percent: 0,
        received: 0,
        total: 0,
        message: running.size >= MAX_CONCURRENT ? "Queued…" : "Preparing download…",
      };

      set((state) => ({
        jobs: {
          ...state.jobs,
          [target.modId]: {
            name: target.name,
            cancelling: false,
            progress: queuedProgress,
          },
        },
      }));

      upsertQueueItem({
        modId: target.modId,
        name: target.name,
        target,
        status: running.size >= MAX_CONCURRENT ? "queued" : "downloading",
        cancelling: false,
        progress: queuedProgress,
        error: null,
        updatedAt: Date.now(),
      });

      return new Promise<boolean>((resolve) => {
        pending.push({ target, resolve });
        pump();
      });
    },

    cancel: async (modId) => {
      // If still waiting in the frontend queue, remove immediately without IPC.
      const queuedIdx = pending.findIndex((entry) => entry.target.modId === modId);
      if (queuedIdx >= 0) {
        const [removed] = pending.splice(queuedIdx, 1);
        set((state) => {
          const jobs = { ...state.jobs };
          delete jobs[modId];
          return { jobs };
        });
        patchQueueItem(modId, {
          status: "cancelled",
          cancelling: false,
          error: "Cancelled",
        });
        removed.resolve(false);
        return;
      }

      const job = get().jobs[modId];
      if (!job || job.cancelling) return;

      set({
        jobs: {
          ...get().jobs,
          [modId]: { ...job, cancelling: true },
        },
      });
      patchQueueItem(modId, { cancelling: true });

      try {
        await api.gamebanana.cancelInstall(modId);
      } catch (error) {
        const current = get().jobs[modId];
        if (current) {
          set({
            jobs: {
              ...get().jobs,
              [modId]: { ...current, cancelling: false },
            },
          });
          patchQueueItem(modId, { cancelling: false });
        }
        toast.error("Could not cancel the download", toUserMessage(error));
      }
    },

    retry: (modId) => {
      const existing = get().queue.find((entry) => entry.modId === modId);
      if (!existing) return Promise.resolve(false);
      return get().install(existing.target);
    },

    dismiss: (modId) => {
      set((state) => ({
        queue: state.queue.filter(
          (entry) =>
            entry.modId !== modId ||
            entry.status === "downloading" ||
            entry.status === "installing" ||
            entry.status === "queued",
        ),
      }));
    },

    clearFinished: () => {
      set((state) => ({
        queue: state.queue.filter(
          (entry) =>
            entry.status === "downloading" ||
            entry.status === "installing" ||
            entry.status === "queued",
        ),
      }));
    },
  };
});
