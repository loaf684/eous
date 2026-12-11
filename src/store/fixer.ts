import { create } from "zustand";

import { api } from "@/lib/api";
import { toUserMessage } from "@/lib/errors";
import { toast } from "@/store/toasts";
import type {
  FixerDatabaseStatus,
  FixerIgnoredEntry,
  FixerSnapshotEntry,
  FixerStateView,
} from "@/types/fixer";
import type { FixerIgnoreTarget } from "@/lib/api/fixer";

interface FixerStore {
  /** Persisted ignore list, newest entry last. */
  ignored: FixerIgnoredEntry[];
  /** Mods whose last fix can still be undone, newest capture first. */
  snapshots: FixerSnapshotEntry[];
  isLoading: boolean;
  isBusy: boolean;
  /** Set when the state file could not be read, so the lists are incomplete. */
  loadError: string | null;
  /** Active database + last check/install state. */
  database: FixerDatabaseStatus | null;
  databaseLoading: boolean;
  databaseUpdating: boolean;
  /** Set when the status/check command itself failed (not a feed failure). */
  databaseError: string | null;

  load: () => Promise<void>;
  /**
   * Forget the previous game's ignore list and undo snapshots. The signed
   * database status is left alone: one database exists and the panel says which
   * game it belongs to.
   */
  resetForGame: () => void;
  setIgnored: (
    target: FixerIgnoreTarget,
    ignored: boolean,
  ) => Promise<FixerStateView | null>;
  /** Read the cached database status without touching the network. */
  loadDatabase: () => Promise<void>;
  /** Check the feed; `manual` bypasses throttle and the auto-update switch. */
  checkDatabase: (manual?: boolean) => Promise<void>;
  /** Download, verify and activate the published database. */
  updateDatabase: () => Promise<void>;
}

/**
 * The ignore list, restorable snapshots and the signed database status. The
 * page reads this on mount, so all of it survives navigating away and back (and
 * an app restart: the backend keeps the files in the config folder).
 */
export const useFixerStore = create<FixerStore>((set, get) => ({
  ignored: [],
  snapshots: [],
  isLoading: false,
  isBusy: false,
  loadError: null,
  database: null,
  databaseLoading: false,
  databaseUpdating: false,
  databaseError: null,

  resetForGame: () =>
    set({
      ignored: [],
      snapshots: [],
      isLoading: false,
      isBusy: false,
      loadError: null,
    }),

  load: async () => {
    set({ isLoading: true });
    try {
      const view = await api.fixer.state();
      set({
        ignored: view.ignored,
        snapshots: view.snapshots,
        isLoading: false,
        loadError: null,
      });
    } catch (error) {
      set({ isLoading: false, loadError: toUserMessage(error) });
    }
  },

  setIgnored: async (target, ignored) => {
    set({ isBusy: true });
    try {
      const view = await api.fixer.setIgnored(target, ignored);
      set({
        ignored: view.ignored,
        snapshots: view.snapshots,
        isLoading: false,
        loadError: null,
        isBusy: false,
      });
      return view;
    } catch (error) {
      set({ isBusy: false });
      toast.error(
        ignored ? "Could not ignore that" : "Could not unignore that",
        toUserMessage(error),
      );
      return null;
    }
  },

  loadDatabase: async () => {
    try {
      const database = await api.fixer.databaseStatus();
      set({ database, databaseError: null });
    } catch (error) {
      // Browser preview and a broken bridge both land here. Fixing still works
      // with the bundled database; the panel just cannot show the status.
      set({ databaseError: toUserMessage(error) });
    }
  },

  checkDatabase: async (manual = false) => {
    // A launch check and the page mount can race; one request is enough.
    if (get().databaseLoading || get().databaseUpdating) return;

    const previous = get().database;
    set({ databaseLoading: true, databaseError: null });
    try {
      const database = await api.fixer.checkDatabase(manual);
      set({ database, databaseLoading: false });

      if (manual) {
        if (database.status === "available") {
          toast.info(
            `Fixer database v${database.latestVersion ?? "?"} is available`,
            "Press Update fixer database to download and verify it.",
          );
        } else if (database.status === "current") {
          toast.success(
            "Fixer database is current",
            `v${database.activeVersion} is the newest published version.`,
          );
        } else if (database.status === "incompatible") {
          toast.info(
            `Fixer database v${database.latestVersion ?? "?"} is not installable`,
            `It targets game version ${database.latestGameVersion ?? "?"}; the installer refuses an older game version.`,
          );
        } else if (database.status === "error") {
          toast.error(
            "Fixer database check failed",
            database.lastError ??
              "The feed could not be reached. The current database stays active.",
          );
        }
      } else if (
        previous &&
        database.activeVersion > previous.activeVersion
      ) {
        toast.success(
          `Fixer database updated to v${database.activeVersion}`,
          "The signed database was verified and activated. Scanning uses it now.",
        );
      }
    } catch (error) {
      const message = toUserMessage(error);
      set({ databaseLoading: false, databaseError: message });
      if (manual) toast.error("Fixer database check failed", message);
    }
  },

  updateDatabase: async () => {
    if (get().databaseLoading || get().databaseUpdating) return;

    const previous = get().database;
    set({ databaseUpdating: true, databaseError: null });
    try {
      const database = await api.fixer.updateDatabase();
      set({ database, databaseUpdating: false });

      const installed =
        !previous || database.activeVersion > previous.activeVersion;
      if (installed) {
        toast.success(
          `Fixer database updated to v${database.activeVersion}`,
          "Signature, schema and version were verified before activation.",
        );
      } else {
        toast.error(
          "Fixer database was not updated",
          database.lastError ??
            (database.status === "incompatible"
              ? `The published v${database.latestVersion ?? "?"} targets game version ${database.latestGameVersion ?? "?"}, older than the active ${database.activeGameVersion}.`
              : "The published version is not newer than the active database."),
        );
      }
    } catch (error) {
      const message = toUserMessage(error);
      set({ databaseUpdating: false, databaseError: message });
      toast.error("Fixer database update failed", message);
    }
  },
}));