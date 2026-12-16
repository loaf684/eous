import { useEffect, useId, useMemo, useState } from "react";
import { UserRoundSearch } from "lucide-react";

import { Button } from "@/components/ui/Button";
import { SuggestionInput } from "@/components/ui/SuggestionInput";
import { useCharacterCatalog } from "@/lib/characterCatalog";
import { compareModCategories } from "@/lib/modCategoryOrder";
import { useCharacterFixStore, type CharacterFix } from "@/store/characterFix";
import { useModsStore } from "@/store/mods";

interface CharacterFixDialogProps {
  fix: CharacterFix;
  /** Position in the queue when several installed mods need an answer. */
  position: { index: number; total: number } | null;
  /** Characters already in the library, then GameBanana's own categories. */
  suggestions: string[];
  busy: boolean;
  onAssign: (character: string) => void;
  onSkip: () => void;
  onSkipAll?: () => void;
}

/**
 * The prompt itself, kept presentational so the queue wiring stays in one place
 * (and so it can be rendered on its own).
 */
export function CharacterFixDialog({
  fix,
  position,
  suggestions,
  busy,
  onAssign,
  onSkip,
  onSkipAll,
}: CharacterFixDialogProps) {
  const [draft, setDraft] = useState("");
  const titleId = useId();

  useEffect(() => {
    // A fresh mod starts from a clean field rather than the last answer.
    setDraft("");
  }, [fix.folderName]);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !busy) onSkip();
    };

    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [busy, onSkip]);

  const canAssign = draft.trim().length > 0 && !busy;

  return (
    <div className="fixed inset-0 z-[60] flex items-center justify-center bg-ink-950/70 p-6 backdrop-blur-sm">
      <form
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        className="w-full max-w-md animate-fade-in rounded-xl border border-ink-700 bg-ink-900 p-5 shadow-pop"
        onSubmit={(event) => {
          event.preventDefault();
          if (canAssign) onAssign(draft.trim());
        }}
      >
        <div className="flex items-start gap-3">
          <UserRoundSearch className="mt-0.5 h-4 w-4 shrink-0 text-acid-300" aria-hidden />
          <div className="min-w-0">
            <h2
              id={titleId}
              className="font-display text-[15px] font-semibold leading-snug text-zinc-100"
            >
              Which character is this mod for?
            </h2>
            <p className="mt-2 text-[12px] leading-relaxed text-zinc-400">
              <span className="font-medium text-zinc-200">{fix.displayName}</span>{" "}
              was installed, but Eous could not tell which character it belongs
              to
              {fix.guessed ? ` — it guessed “${fix.guessed}”` : ""}. Name the
              character and the mod moves into that group; skipping leaves it
              where it is, and you can always set it from the mod's details.
            </p>
            {position && position.total > 1 ? (
              <p className="mt-2 font-mono text-[10px] uppercase tracking-[0.12em] text-zinc-500">
                {position.index} of {position.total} installed mods need a character
              </p>
            ) : null}
          </div>
        </div>

        <div className="mt-4">
          <SuggestionInput
            value={draft}
            onChange={setDraft}
            suggestions={suggestions}
            placeholder="Character or GameBanana category"
            ariaLabel={`Character for ${fix.displayName}`}
            maxLength={80}
            disabled={busy}
            inputClassName="w-full text-zinc-100"
          />
        </div>

        <div className="mt-5 flex items-center justify-between gap-2">
          <span className="truncate font-mono text-[10px] text-zinc-600" title={fix.folderName}>
            {fix.folderName}
          </span>
          <div className="flex shrink-0 gap-2">
            {position && position.total > 1 && onSkipAll ? (
              <Button
                variant="ghost"
                size="sm"
                onClick={onSkipAll}
                disabled={busy}
              >
                Skip all
              </Button>
            ) : null}
            <Button variant="ghost" size="sm" onClick={onSkip} disabled={busy}>
              Skip
            </Button>
            <Button type="submit" size="sm" disabled={!canAssign} loading={busy}>
              Assign
            </Button>
          </div>
        </div>
      </form>
    </div>
  );
}

/**
 * What the user can pick: the backend's category catalog — the roster plus the
 * GameBanana categories the daily sync saw, which is where a character newer
 * than this build lives — and the custom labels already in the library.
 */
function useCharacterSuggestions(): string[] {
  const mods = useModsStore((state) => state.result?.mods);
  const catalog = useCharacterCatalog();

  return useMemo(() => {
    const seen = new Set<string>();
    const names: string[] = [];
    const add = (value: string) => {
      const trimmed = value.trim();
      if (!trimmed || trimmed === "Uncategorized" || seen.has(trimmed)) return;
      seen.add(trimmed);
      names.push(trimmed);
    };

    for (const entry of catalog) {
      if (entry.kind !== "system") add(entry.name);
    }
    for (const mod of mods ?? []) add(mod.character);

    return names.sort(compareModCategories);
  }, [mods, catalog]);
}

/** The queue's head, wired to the mod store: one installed mod at a time. */
export function CharacterFixPrompt() {
  const queue = useCharacterFixStore((state) => state.queue);
  const resolve = useCharacterFixStore((state) => state.resolve);
  const clear = useCharacterFixStore((state) => state.clear);
  const setCharacter = useModsStore((state) => state.setCharacter);
  const suggestions = useCharacterSuggestions();
  const [busy, setBusy] = useState(false);

  const fix = queue[0] ?? null;
  if (!fix) return null;

  return (
    <CharacterFixDialog
      fix={fix}
      position={{ index: 1, total: queue.length }}
      suggestions={suggestions}
      busy={busy}
      onAssign={async (character) => {
        setBusy(true);
        const saved = await setCharacter(fix.folderName, character);
        setBusy(false);
        if (saved) resolve(fix.folderName);
      }}
      onSkip={() => resolve(fix.folderName)}
      onSkipAll={clear}
    />
  );
}
