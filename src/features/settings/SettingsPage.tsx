import { useCallback, useEffect, useState } from "react";
import { Loader2 } from "lucide-react";

import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { Notice } from "@/components/ui/Notice";
import { Panel } from "@/components/ui/Panel";
import { Switch } from "@/components/ui/Switch";
import { api } from "@/lib/api";
import { toUserMessage } from "@/lib/errors";
import { useSettingsStore } from "@/store/settings";
import { toast } from "@/store/toasts";
import type { ModsDirState } from "@/types/settings";
import { CharacterMapSection } from "./CharacterMapSection";
import { GameSection } from "./GameSection";
import { ModsFolderSection } from "./ModsFolderSection";
import { StorageSection } from "./StorageSection";
import { UpdatesSection } from "./UpdatesSection";

/**
 * First-run install detection runs at most once per app session. A profile
 * switch remounts this page (`<Outlet key={activeGame}>`), so a per-mount ref
 * would run it again and switch straight back to the game whose folder happens
 * to have mods, silently undoing the switch.
 */
let autoDetectAttempted = false;

export function SettingsPage() {
  const view = useSettingsStore((state) => state.view);
  const isLoading = useSettingsStore((state) => state.isLoading);
  const isSaving = useSettingsStore((state) => state.isSaving);
  const loadError = useSettingsStore((state) => state.loadError);
  const load = useSettingsStore((state) => state.load);
  const save = useSettingsStore((state) => state.save);

  const [draft, setDraft] = useState<string | null>(null);
  const [draftState, setDraftState] = useState<ModsDirState | null>(null);
  const [validating, setValidating] = useState(false);

  const [detecting, setDetecting] = useState(false);

  // The draft is the editable copy; it resets whenever persisted settings change.
  useEffect(() => {
    if (!view) return;
    setDraft(view.settings.modsDir);
    setDraftState(view.modsDirState);
  }, [view]);

  /**
   * Look for an installed loader and fill the draft with what it finds. The
   * draft is not saved: the folder is still the user's to confirm, and the
   * validation below reports what that folder holds before it is written.
   */
  const setActiveGame = useSettingsStore((state) => state.setActiveGame);

  const runDetection = useCallback(async () => {
    setDetecting(true);
    try {
      const results = await api.settings.detectModsDirs();
      // The backend walks the usual launcher folders in order and may find an
      // empty `Mods` beside a populated one; prefer a folder that has mods.
      const best = results.find((result) => result.modCount > 0) ?? results[0];
      if (!best) {
        toast.error(
          "No install detected",
          "Eous checked the usual XXMI folders for every supported game. Use Browse to pick yours.",
        );
        return;
      }
      // A folder under another importer switches the profile with it: saving the
      // path alone would link it to the game that is active right now.
      if (best.game && best.game !== view?.settings.game) {
        await setActiveGame(best.game);
      }
      setDraft(best.path);
      toast.success("Install detected", best.path);
    } catch (error) {
      toast.error("Detection failed", toUserMessage(error));
    } finally {
      setDetecting(false);
    }
  }, [setActiveGame, view?.settings.game]);

  // First run convenience: look for a likely install automatically. It runs
  // once per app session (a profile switch remounts this page) and only while
  // *no* game has a folder linked: a game the user just switched to has no
  // folder of its own yet, and detecting one there would switch the profile back
  // to whichever game already has mods.
  useEffect(() => {
    if (!view || autoDetectAttempted) return;
    autoDetectAttempted = true;
    if (view.games.every((game) => !game.modsDir)) {
      void runDetection();
    }
  }, [view, runDetection]);

  // Debounced validation for the edited path. Unchanged values reuse the state
  // returned with the persisted settings, avoiding a needless round trip.
  useEffect(() => {
    if (!draft) {
      setDraftState(null);
      return;
    }

    const saved = view?.settings.modsDir ?? null;
    if (draft.trim() === (saved ?? "")) {
      setDraftState(view?.modsDirState ?? null);
      return;
    }

    let cancelled = false;
    const timer = setTimeout(() => {
      setValidating(true);
      api.settings
        .validateModsDir(draft)
        .then((state) => {
          if (!cancelled) setDraftState(state);
        })
        .catch((error: unknown) => {
          if (!cancelled) {
            toast.error("Could not check folder", toUserMessage(error));
          }
        })
        .finally(() => {
          if (!cancelled) setValidating(false);
        });
    }, 300);

    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  }, [draft, view]);

  const handleBrowse = async () => {
    try {
      const picked = await api.settings.chooseModsFolder();
      if (picked) setDraft(picked);
    } catch (error) {
      toast.error("Folder picker failed", toUserMessage(error));
    }
  };

  const handleSave = async () => {
    const value = draft?.trim() ?? "";
    if (!value) {
      toast.error(
        "No folder selected",
        "Choose the Mods folder used by the active game before saving.",
      );
      return;
    }

    const saved = await save({
      ...(view?.settings ?? {
        schemaVersion: 2,
        game: "ZZMI",
        modsDir: null,
        modsDirs: {},
        fixerAutoUpdate: true,
        autoDisableConflicts: false,
      }),
      modsDir: value,
    });
    if (saved) {
      const active = view?.games.find((game) => game.active);
      toast.success(
        "Settings saved",
        `Eous is linked to ${active?.game ?? "your"} Mods folder.`,
      );
    }
  };

  const dirty = (draft?.trim() ?? null) !== (view?.settings.modsDir ?? null);

  return (
    <div className="mx-auto w-full max-w-4xl px-8 py-8">
      <header className="flex flex-wrap items-end justify-between gap-4">
        <div>
          <p className="eyebrow">Configuration</p>
          <h1 className="mt-1.5 font-display text-[26px] font-semibold tracking-tight text-zinc-50">
            Settings
          </h1>
          <p className="mt-1.5 max-w-xl text-[13px] leading-relaxed text-zinc-500">
            Pick a game, link its Mods folder, and keep an eye on local
            storage. Each game keeps its own profile.
          </p>
        </div>
        <Badge tone="muted">Local only</Badge>
      </header>

      {isLoading && !view ? (
        <LoadingState />
      ) : !view && loadError ? (
        <ErrorState message={loadError} onRetry={() => void load()} />
      ) : view ? (
        <div className="mt-8 space-y-5">
          <GameSection />

          <ModsFolderSection
            draft={draft}
            saved={view.settings.modsDir}
            dirty={dirty}
            state={draftState}
            validating={validating}
            saving={isSaving}
            detecting={detecting}
            onDraftChange={setDraft}
            onBrowse={() => void handleBrowse()}
            onSave={() => void handleSave()}
            onDetect={() => void runDetection()}
          />

          <Panel
            eyebrow="Behavior"
            title="Skin conflict handling"
            description="Control what happens when you enable a mod that overrides the same mesh or texture hash as another enabled mod."
          >
            <div className="flex items-center justify-between gap-4 rounded-xl border border-ink-800/80 bg-ink-900/50 px-4 py-3">
              <div className="min-w-0">
                <p className="text-[13px] font-medium text-zinc-100">
                  Auto-swap conflicting skins on enable
                </p>
                <p className="mt-0.5 text-[11px] leading-relaxed text-zinc-500">
                  Automatically disable any currently enabled mod that shares an active hash before enabling the selected mod.
                </p>
              </div>
              <Switch
                checked={view.settings.autoDisableConflicts}
                disabled={isSaving}
                label="Auto-swap conflicting skins on enable"
                onCheckedChange={(checked) => {
                  void save({
                    ...view.settings,
                    autoDisableConflicts: checked,
                  }).then((ok) => {
                    if (ok) {
                      toast.success(
                        checked
                          ? "Auto-swap enabled"
                          : "Auto-swap disabled",
                        checked
                          ? "Enabling a skin will disable conflicting skins automatically."
                          : "Conflicting skins will stay enabled side by side.",
                      );
                    }
                  });
                }}
              />
            </div>
          </Panel>

          <StorageSection paths={view.paths} />

          <CharacterMapSection />

          <UpdatesSection currentVersion={view.paths.appVersion} />
        </div>
      ) : null}
    </div>
  );
}

function LoadingState() {
  return (
    <Panel className="mt-8">
      <div className="flex items-center gap-3 py-6 text-sm text-zinc-400">
        <Loader2 className="h-4 w-4 animate-spin text-acid-400" aria-hidden />
        Reading local configuration…
      </div>
    </Panel>
  );
}

function ErrorState({ message, onRetry }: { message: string; onRetry: () => void }) {
  return (
    <Notice
      className="mt-8"
      title="Could not load settings"
      message={message}
      action={
        <Button size="sm" variant="outline" onClick={onRetry}>
          Retry
        </Button>
      }
    />
  );
}
