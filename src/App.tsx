import { Suspense, lazy, useEffect } from "react";
import { HashRouter, Navigate, Route, Routes } from "react-router-dom";

import { AppShell } from "@/components/layout/AppShell";
import { InstalledPage } from "@/features/installed/InstalledPage";

const BrowsePage = lazy(() =>
  import("@/features/browse/BrowsePage").then((m) => ({ default: m.BrowsePage })),
);
const ModDetailPage = lazy(() =>
  import("@/features/browse/ModDetailPage").then((m) => ({ default: m.ModDetailPage })),
);
const FixerPage = lazy(() =>
  import("@/features/fixer/FixerPage").then((m) => ({ default: m.FixerPage })),
);
const SettingsPage = lazy(() =>
  import("@/features/settings/SettingsPage").then((m) => ({ default: m.SettingsPage })),
);
import {
  onDownloadProgress,
  onInstallProgress,
  onModScanProgress,
  onPreviewToggleSync,
  onUpdateProgress,
} from "@/lib/api/events";
import { useBrowseStore } from "@/store/browse";
import { useDownloadStore } from "@/store/download";
import { useFixerStore } from "@/store/fixer";
import { useGameIconsStore } from "@/store/gameIcons";
import { useInstallerStore } from "@/store/installer";
import { useModsStore } from "@/store/mods";
import { usePreviewStore } from "@/store/preview";
import { useSettingsStore } from "@/store/settings";
import { useUpdaterStore } from "@/store/updater";

export default function App() {
  // Load persisted settings once; every feature reads from this store.
  useEffect(() => {
    void useSettingsStore.getState().load();
  }, []);

  // The GameBanana category map: the sidebar draws a character whose category
  // GameBanana added after this build with the portrait from that map, so it is
  // loaded with the app rather than when Browse is first opened.
  useEffect(() => {
    void useBrowseStore.getState().loadCharacterMap();
  }, []);

  // Game icons for the sidebar's game switcher: fetched once, and a game without
  // one is drawn as its own tile, so this never blocks the UI.
  useEffect(() => {
    void useGameIconsStore.getState().load();
  }, []);

  // Automatic update check. Delayed so the first paint and the settings read
  // are not competing with the GitHub request.
  useEffect(() => {
    const timer = setTimeout(() => {
      void useUpdaterStore.getState().check();
    }, 3000);
    return () => clearTimeout(timer);
  }, []);

  // Signed fixer-database check. The backend throttles this to one attempt
  // every six hours, does nothing when automatic updates are disabled, and
  // installs only a newer verified database. Any failure leaves the current
  // database and offline fixing untouched. Only a profile the fixer has data
  // for is checked: the feed is that game's patch data, so there is nothing to
  // fetch for any other (and its Fixer page says so instead).
  useEffect(() => {
    const timer = setTimeout(() => {
      const active = useSettingsStore
        .getState()
        .view?.games.find((game) => game.active);
      if (active?.fixer) void useFixerStore.getState().checkDatabase(false);
    }, 4000);
    return () => clearTimeout(timer);
  }, []);

  // Scan progress is global UI state; keep the listener alive for the whole app.
  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;

    void onModScanProgress((progress) => {
      useModsStore.getState().setProgress(progress);
    })
      .then((stop) => {
        if (disposed) stop();
        else unlisten = stop;
      })
      .catch(() => {
        // Browser-only preview: the Tauri event bridge is unavailable.
      });

    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  // Installer progress feeds the global install indicator in the app shell.
  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;

    void onInstallProgress((progress) => {
      useInstallerStore.getState().setProgress(progress);
    })
      .then((stop) => {
        if (disposed) stop();
        else unlisten = stop;
      })
      .catch(() => {
        // Browser-only preview: the Tauri event bridge is unavailable.
      });

    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  // GameBanana download/install progress, shown on the mod detail page.
  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;

    void onDownloadProgress((progress) => {
      useDownloadStore.getState().setProgress(progress);
    })
      .then((stop) => {
        if (disposed) stop();
        else unlisten = stop;
      })
      .catch(() => {
        // Browser-only preview: the Tauri event bridge is unavailable.
      });

    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  // Toggle watcher status: a saved value re-applied after the running game
  // rewrote `d3dx_user.ini`, or why the watcher stopped. Global so the status
  // survives closing and reopening the panel.
  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;

    void onPreviewToggleSync((status) => {
      usePreviewStore.getState().setToggleSync(status);
    })
      .then((stop) => {
        if (disposed) stop();
        else unlisten = stop;
      })
      .catch(() => {
        // Browser-only preview: the Tauri event bridge is unavailable.
      });

    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  // Update download/install progress drives the sticky update banner.
  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;

    void onUpdateProgress((progress) => {
      useUpdaterStore.getState().setProgress(progress);
    })
      .then((stop) => {
        if (disposed) stop();
        else unlisten = stop;
      })
      .catch(() => {
        // Browser-only preview: the Tauri event bridge is unavailable.
      });

    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  return (
    <HashRouter>
      <Suspense fallback={null}>
        <Routes>
          <Route element={<AppShell />}>
            <Route index element={<Navigate to="/installed" replace />} />
            <Route path="/installed" element={<InstalledPage />} />
            <Route path="/browse" element={<BrowsePage />} />
            <Route path="/browse/:modId" element={<ModDetailPage />} />
            <Route path="/settings" element={<SettingsPage />} />
            <Route path="/fixer" element={<FixerPage />} />
            {/* Old dedicated pages now live inside the mod detail panel. */}
            <Route path="/hotkeys" element={<Navigate to="/installed" replace />} />
            <Route path="/preview" element={<Navigate to="/installed" replace />} />
            <Route path="*" element={<Navigate to="/installed" replace />} />
          </Route>
        </Routes>
      </Suspense>
    </HashRouter>
  );
}
