import { useState } from "react";
import {
  ArchiveRestore,
  CheckSquare,
  Power,
  PowerOff,
  Tag,
  Trash2,
  User,
  X,
} from "lucide-react";

import { Button } from "@/components/ui/Button";
import { SuggestionInput } from "@/components/ui/SuggestionInput";

type ActivePopover = "character" | "tag" | "loadout" | null;

interface BulkActionBarProps {
  selectedCount: number;
  visibleCount: number;
  busy: boolean;
  characterOptions: string[];
  availableTags: string[];
  onSelectAllVisible: () => void;
  onClear: () => void;
  onEnable: () => void;
  onDisable: () => void;
  onAssignCharacter: (character: string | null) => Promise<void>;
  onAddTag: (tag: string) => Promise<void>;
  onSaveLoadout: (name: string) => Promise<void>;
  onDelete: () => void;
}

/** Floating multi-select toolbar for bulk mod operations in Installed. */
export function BulkActionBar({
  selectedCount,
  visibleCount,
  busy,
  characterOptions,
  availableTags,
  onSelectAllVisible,
  onClear,
  onEnable,
  onDisable,
  onAssignCharacter,
  onAddTag,
  onSaveLoadout,
  onDelete,
}: BulkActionBarProps) {
  const [popover, setPopover] = useState<ActivePopover>(null);
  const [characterDraft, setCharacterDraft] = useState("");
  const [tagDraft, setTagDraft] = useState("");
  const [loadoutDraft, setLoadoutDraft] = useState("");

  if (selectedCount === 0) return null;

  const togglePopover = (next: ActivePopover) => {
    setPopover((current) => (current === next ? null : next));
  };

  return (
    <div className="fixed bottom-5 left-1/2 z-40 w-max max-w-[calc(100vw-2rem)] -translate-x-1/2 animate-fade-in">
      {popover ? (
        <div className="mb-2 rounded-xl border border-ink-700 bg-ink-900/95 p-3 shadow-pop backdrop-blur">
          {popover === "character" ? (
            <form
              className="flex flex-wrap items-center gap-2"
              onSubmit={(event) => {
                event.preventDefault();
                void onAssignCharacter(characterDraft.trim() || null).then(() => {
                  setCharacterDraft("");
                  setPopover(null);
                });
              }}
            >
              <SuggestionInput
                value={characterDraft}
                onChange={setCharacterDraft}
                suggestions={characterOptions}
                maxLength={80}
                placeholder="Character or category (blank = auto)"
                ariaLabel="Assign character to selected mods"
                autoFocus
                className="w-60"
                inputClassName="h-8 rounded-lg border-ink-700 bg-ink-950 px-2.5 text-[11px]"
              />
              <Button size="sm" variant="primary" type="submit" disabled={busy}>
                Apply
              </Button>
              <Button
                size="sm"
                variant="ghost"
                type="button"
                disabled={busy}
                onClick={() =>
                  void onAssignCharacter(null).then(() => setPopover(null))
                }
              >
                Reset auto
              </Button>
            </form>
          ) : null}

          {popover === "tag" ? (
            <form
              className="flex flex-wrap items-center gap-2"
              onSubmit={(event) => {
                event.preventDefault();
                if (!tagDraft.trim()) return;
                void onAddTag(tagDraft.trim()).then(() => {
                  setTagDraft("");
                  setPopover(null);
                });
              }}
            >
              <SuggestionInput
                value={tagDraft}
                onChange={setTagDraft}
                suggestions={availableTags}
                maxLength={32}
                placeholder="Tag name (e.g. Favorite, Alt, NSFW)"
                ariaLabel="Add tag to selected mods"
                autoFocus
                className="w-60"
                inputClassName="h-8 rounded-lg border-ink-700 bg-ink-950 px-2.5 text-[11px]"
              />
              <Button
                size="sm"
                variant="primary"
                type="submit"
                disabled={busy || !tagDraft.trim()}
              >
                Add tag
              </Button>
            </form>
          ) : null}

          {popover === "loadout" ? (
            <form
              className="flex flex-wrap items-center gap-2"
              onSubmit={(event) => {
                event.preventDefault();
                if (!loadoutDraft.trim()) return;
                void onSaveLoadout(loadoutDraft.trim()).then(() => {
                  setLoadoutDraft("");
                  setPopover(null);
                });
              }}
            >
              <input
                value={loadoutDraft}
                onChange={(event) => setLoadoutDraft(event.target.value)}
                maxLength={80}
                autoFocus
                placeholder="Loadout name (enables selected only)"
                aria-label="Loadout name"
                className="h-8 w-64 rounded-lg border border-ink-700 bg-ink-950 px-2.5 text-[11px] text-zinc-200 placeholder:text-zinc-600 focus:border-acid-400/60 focus:outline-none"
              />
              <Button
                size="sm"
                variant="primary"
                type="submit"
                disabled={busy || !loadoutDraft.trim()}
              >
                Save loadout
              </Button>
            </form>
          ) : null}
        </div>
      ) : null}

      <div className="flex flex-wrap items-center gap-1.5 rounded-2xl border border-acid-400/35 bg-ink-950/95 px-3 py-2 shadow-pop backdrop-blur">
        <span className="inline-flex items-center gap-1.5 px-1.5 font-mono text-[11px] font-semibold text-acid-300">
          <CheckSquare className="h-3.5 w-3.5" aria-hidden />
          {selectedCount} selected
        </span>

        {selectedCount < visibleCount ? (
          <button
            type="button"
            onClick={onSelectAllVisible}
            className="rounded-lg px-2 py-1 text-[10px] text-zinc-400 transition-colors hover:bg-ink-800 hover:text-zinc-100"
          >
            All ({visibleCount})
          </button>
        ) : null}

        <span aria-hidden className="mx-0.5 h-4 w-px bg-ink-800" />

        <Button size="sm" variant="primary" disabled={busy} onClick={onEnable}>
          <Power className="h-3.5 w-3.5" aria-hidden />
          Enable
        </Button>
        <Button size="sm" variant="outline" disabled={busy} onClick={onDisable}>
          <PowerOff className="h-3.5 w-3.5" aria-hidden />
          Disable
        </Button>
        <Button
          size="sm"
          variant={popover === "character" ? "primary" : "ghost"}
          disabled={busy}
          onClick={() => togglePopover("character")}
        >
          <User className="h-3.5 w-3.5" aria-hidden />
          Character
        </Button>
        <Button
          size="sm"
          variant={popover === "tag" ? "primary" : "ghost"}
          disabled={busy}
          onClick={() => togglePopover("tag")}
        >
          <Tag className="h-3.5 w-3.5" aria-hidden />
          Tag
        </Button>
        <Button
          size="sm"
          variant={popover === "loadout" ? "primary" : "ghost"}
          disabled={busy}
          onClick={() => togglePopover("loadout")}
        >
          <ArchiveRestore className="h-3.5 w-3.5" aria-hidden />
          Loadout
        </Button>
        <Button size="sm" variant="danger" disabled={busy} onClick={onDelete}>
          <Trash2 className="h-3.5 w-3.5" aria-hidden />
          Delete
        </Button>

        <button
          type="button"
          onClick={() => {
            setPopover(null);
            onClear();
          }}
          aria-label="Clear selection"
          title="Clear selection (Esc)"
          className="ml-1 rounded-lg p-1 text-zinc-500 transition-colors hover:bg-ink-800 hover:text-zinc-200"
        >
          <X className="h-3.5 w-3.5" aria-hidden />
        </button>
      </div>
    </div>
  );
}
