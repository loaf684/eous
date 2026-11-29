import { create } from "zustand";

import { api } from "@/lib/api";
import { toUserMessage } from "@/lib/errors";
import { toast } from "@/store/toasts";
import type {
  FixerIgnoredEntry,
  FixerSnapshotEntry,
  FixerStateView,
  FixerUpstreamStatus,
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
  /** Last upstream check and the bundled database's provenance. */
  upstream: FixerUpstreamStatus | null;
  upstreamLoading: boolean;
  /** Set when the status command itself failed (not a network check failure). */
  upstreamError: string | null;

  load: () => Promise<void>;
  setIgnored: (
    target: FixerIgnoreTarget,
    ignored: boolean,
  ) => Promise<FixerStateView | null>;
  /** Read the cached status without touching the network. */
  loadUpstream: () => Promise<void>;
  /** Check upstream; `manual` bypasses the backend's six-hour throttle. */
  checkUpstream: (manual?: boolean) => Promise<void>;
}

/**
 * The ignore list and the restorable snapshots, backed by `fixer_state`. The
 * page reads this on mount, so both survive navigating to another tab and back
 * (and an app restart: the backend keeps them in the config folder).
 */
export const useFixerStore = create<FixerStore>((set, get) => ({
  ignored: [],
  snapshots: [],
  isLoading: false,
  isBusy: false,
  loadError: null,
  upstream: null,
  upstreamLoading: false,
  upstreamError: null,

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

  loadUpstream: async () => {
    try {
      const upstream = await api.fixer.upstreamStatus();
      set({ upstream, upstreamError: null });
    } catch (error) {
      // Browser preview and a broken bridge both land here. The fixer itself
      // still works; the panel just cannot show provenance.
      set({ upstreamError: toUserMessage(error) });
    }
  },

  checkUpstream: async (manual = false) => {
    // A launch check and the page mount can race; one request is enough.
    if (get().upstreamLoading) return;

    set({ upstreamLoading: true, upstreamError: null });
    try {
      const upstream = await api.fixer.checkUpstream(manual);
      set({ upstream, upstreamLoading: false });

      if (manual) {
        if (upstream.status === "update-available") {
          toast.info(
            "Upstream has a newer fixer revision",
            "Upstream's fix data is Python-only, so a reviewed port is required. The bundled database stays active offline.",
          );
        } else if (upstream.status === "current") {
          toast.success(
            "Fixer data is current",
            `The bundled database matches ${upstream.trackedBranch}@${upstream.remoteRevision?.slice(0, 8) ?? ""}.`,
          );
        } else if (upstream.status === "error") {
          toast.error(
            "Fixer data check failed",
            upstream.lastError ??
              "GitHub could not be reached. Offline fixing still uses the bundled database.",
          );
        }
      }
    } catch (error) {
      // A command-level failure is not a network outcome; surface it only when
      // the user asked, and keep the cached status on screen.
      const message = toUserMessage(error);
      set({ upstreamLoading: false, upstreamError: message });
      if (manual) toast.error("Fixer data check failed", message);
    }
  },
}));