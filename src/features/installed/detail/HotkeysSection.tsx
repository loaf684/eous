import { AlertTriangle, Loader2, RefreshCw, Undo2 } from "lucide-react";

import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { IconButton } from "@/components/ui/IconButton";
import { Notice } from "@/components/ui/Notice";
import { KeyCapture } from "@/features/hotkeys/KeyCapture";
import { cn } from "@/lib/cn";
import type { ModHotkey } from "@/types/mods";
import { describeHotkey } from "../hotkeyLabels";
import { SectionHeading } from "./Primitives";

export const HOTKEY_TYPES = ["activate", "hold", "toggle", "cycle"] as const;

export type HotkeyDraft = { binding: string; actionType: string };

export function hotkeyKey(hotkey: ModHotkey): string {
  return `${hotkey.file}::${hotkey.section}::${hotkey.line}`;
}

export interface HotkeyConflictView {
  key: string;
  binding: string;
  others: Array<{ displayName: string }>;
}

interface HotkeysSectionProps {
  modEnabled: boolean;
  hotkeys: ModHotkey[] | undefined;
  hotkeyGroups: Array<[string, ModHotkey[]]>;
  hotkeyLoading: boolean;
  hotkeyError: string | null;
  dismissedHotkeyError: string | null;
  onDismissError: (error: string) => void;
  onRescan: () => void;
  modConflicts: HotkeyConflictView[];
  isScanningConflicts: boolean;
  captureNoModifiers: boolean;
  onCaptureNoModifiersChange: (checked: boolean) => void;
  capturingHotkey: string | null;
  onCapturingHotkeyChange: (next: string | null | ((current: string | null) => string | null)) => void;
  hotkeyDrafts: Record<string, HotkeyDraft>;
  savingHotkeys: boolean;
  onUpdateDraft: (hotkey: ModHotkey, patch: Partial<HotkeyDraft>) => void;
  onDiscardOne: (key: string) => void;
}

export function HotkeysSection({
  modEnabled,
  hotkeys,
  hotkeyGroups,
  hotkeyLoading,
  hotkeyError,
  dismissedHotkeyError,
  onDismissError,
  onRescan,
  modConflicts,
  isScanningConflicts,
  captureNoModifiers,
  onCaptureNoModifiersChange,
  capturingHotkey,
  onCapturingHotkeyChange,
  hotkeyDrafts,
  savingHotkeys,
  onUpdateDraft,
  onDiscardOne,
}: HotkeysSectionProps) {
  return (
    <section aria-label="Hotkeys">
      <SectionHeading
        title={
          <span className="flex items-center gap-2">
            Hotkeys
            {hotkeys && hotkeys.length > 0 ? (
              <span className="font-mono text-[10px] normal-case tracking-normal text-zinc-600">
                {hotkeys.length}
              </span>
            ) : null}
            {modConflicts.length > 0 ? <Badge tone="hot">Conflict</Badge> : null}
          </span>
        }
        action={
          <div className="flex items-center gap-3">
            <label
              className="flex cursor-pointer items-center gap-1.5 text-[10px] text-zinc-500 transition-colors hover:text-zinc-300"
              title="Write NO_MODIFIERS so presses with Ctrl/Alt/Shift don't trigger the binding"
            >
              <input
                type="checkbox"
                checked={captureNoModifiers}
                onChange={(event) => onCaptureNoModifiersChange(event.target.checked)}
                className="h-3 w-3 rounded accent-acid-400"
              />
              No modifiers
            </label>
            <IconButton label="Rescan hotkeys" onClick={onRescan}>
              <RefreshCw className="h-3 w-3" aria-hidden />
            </IconButton>
          </div>
        }
      />

      {hotkeyLoading && !hotkeys ? (
        <div className="mt-3 flex items-center gap-2 text-[11px] text-zinc-500">
          <Loader2 className="h-3.5 w-3.5 animate-spin text-acid-400" aria-hidden />
          Reading hotkeys…
        </div>
      ) : null}

      {hotkeyError && dismissedHotkeyError !== hotkeyError ? (
        <Notice
          className="mt-2"
          message={hotkeyError}
          onDismiss={() => onDismissError(hotkeyError)}
          action={
            <Button size="sm" variant="outline" onClick={onRescan}>
              Try again
            </Button>
          }
        />
      ) : null}

      {modConflicts.length > 0 ? (
        <div className="mt-2 rounded-xl border border-hot-500/25 bg-hot-500/[0.04] p-3">
          <p className="flex items-center gap-1.5 text-[11px] font-medium text-hot-400">
            <AlertTriangle className="h-3.5 w-3.5" aria-hidden />
            {modConflicts.length} hotkey conflict
            {modConflicts.length === 1 ? "" : "s"} with enabled mods
          </p>
          <ul className="mt-1.5 space-y-1">
            {modConflicts.slice(0, 4).map((conflict, index) => (
              <li
                key={`${conflict.key}-${conflict.binding}-${index}`}
                className="text-[10px] leading-relaxed text-zinc-400"
              >
                <span className="font-mono text-hot-300">
                  {conflict.binding || conflict.key}
                </span>
                <span className="text-zinc-600"> — </span>
                {[...new Set(conflict.others.map((entry) => entry.displayName))].join(", ")}
              </li>
            ))}
          </ul>
        </div>
      ) : isScanningConflicts && modEnabled ? (
        <p className="mt-2 flex items-center gap-1.5 text-[10px] text-zinc-600">
          <Loader2 className="h-3 w-3 animate-spin" aria-hidden />
          Checking other enabled mods…
        </p>
      ) : null}

      {!hotkeyLoading && hotkeys && hotkeys.length === 0 ? (
        <p className="mt-2 rounded-xl border border-dashed border-ink-800 px-3 py-3 text-[11px] text-zinc-600">
          No `[Key…]` bindings found in this mod&apos;s INI files.
        </p>
      ) : null}

      {hotkeyGroups.length > 0 ? (
        <div className="mt-2 overflow-hidden rounded-2xl border border-ink-800/80 bg-ink-900/40">
          <div className="divide-y divide-ink-800/70">
            {hotkeyGroups.map(([file, entries]) => (
              <div key={file} className="px-3.5 py-3">
                <p className="truncate font-mono text-[10px] text-zinc-600" title={file}>
                  {file}
                </p>
                <ul className="mt-2 space-y-1">
                  {entries.map((hotkey) => {
                    const key = hotkeyKey(hotkey);
                    const draft = hotkeyDrafts[key] ?? {
                      binding: hotkey.binding,
                      actionType: hotkey.actionType,
                    };
                    const dirty =
                      draft.binding !== hotkey.binding ||
                      draft.actionType !== hotkey.actionType;
                    return (
                      <li
                        key={key}
                        className={cn(
                          "group rounded-xl px-2 py-2 transition-colors",
                          dirty
                            ? "bg-amber-400/[0.04] ring-1 ring-inset ring-amber-400/20"
                            : "hover:bg-ink-900/70",
                        )}
                      >
                        <div className="flex items-center gap-2">
                          <KeyCapture
                            value={draft.binding}
                            capturing={capturingHotkey === key}
                            noModifiers={captureNoModifiers}
                            disabled={savingHotkeys}
                            onToggle={() =>
                              onCapturingHotkeyChange((current) =>
                                current === key ? null : key,
                              )
                            }
                            onCommit={(binding) => {
                              onUpdateDraft(hotkey, { binding });
                              onCapturingHotkeyChange(null);
                            }}
                          />
                          <span aria-hidden className="text-zinc-700">
                            →
                          </span>
                          <span
                            className="min-w-0 flex-1 truncate text-[11px] text-zinc-300"
                            title={describeHotkey(hotkey.section, hotkey.description)}
                          >
                            {describeHotkey(hotkey.section, hotkey.description)}
                          </span>
                          {hotkey.options > 1 ? (
                            <span className="shrink-0 font-mono text-[9px] text-zinc-600">
                              {hotkey.options} options
                            </span>
                          ) : null}
                          {dirty ? (
                            <IconButton
                              label={`Discard change to ${hotkey.section}`}
                              onClick={() => onDiscardOne(key)}
                            >
                              <Undo2 className="h-3 w-3" aria-hidden />
                            </IconButton>
                          ) : null}
                        </div>
                        <div className="mt-1 flex flex-wrap items-center gap-x-2 gap-y-1 pl-2 font-mono text-[9px] text-zinc-600">
                          <span>[{hotkey.section}]</span>
                          <label
                            className="inline-flex items-center gap-1"
                            title="How the key press is interpreted"
                          >
                            <span className="sr-only">Action type</span>
                            <select
                              value={draft.actionType}
                              disabled={savingHotkeys}
                              onChange={(event) =>
                                onUpdateDraft(hotkey, {
                                  actionType: event.target.value,
                                })
                              }
                              className="h-5 rounded border border-ink-700 bg-ink-900 px-1 font-mono text-[9px] uppercase tracking-[0.1em] text-zinc-300 transition-colors hover:border-ink-600 focus:border-acid-400/60 focus:outline-none disabled:opacity-50"
                            >
                              {HOTKEY_TYPES.map((type) => (
                                <option
                                  key={type}
                                  value={type}
                                  className="bg-ink-900 text-zinc-200"
                                >
                                  {type}
                                </option>
                              ))}
                              {draft.actionType === "custom" ? (
                                <option
                                  value="custom"
                                  disabled
                                  className="bg-ink-900 text-zinc-500"
                                >
                                  custom
                                </option>
                              ) : null}
                            </select>
                          </label>
                          {dirty ? (
                            <span className="rounded border border-amber-400/25 px-1 py-0.5 uppercase tracking-[0.1em] text-amber-300/80">
                              pending
                            </span>
                          ) : null}
                          {hotkey.condition ? (
                            <span
                              className="min-w-0 truncate text-cyan-300/60"
                              title={hotkey.condition}
                            >
                              if {hotkey.condition}
                            </span>
                          ) : null}
                        </div>
                      </li>
                    );
                  })}
                </ul>
              </div>
            ))}
          </div>
        </div>
      ) : null}
    </section>
  );
}
