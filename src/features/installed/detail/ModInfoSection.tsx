import { useState } from "react";
import {
  CalendarDays,
  Check,
  ExternalLink,
  HardDrive,
  Loader2,
  Pencil,
  Plus,
  RefreshCw,
  Tag,
  User,
  X,
} from "lucide-react";

import { Button } from "@/components/ui/Button";
import { Notice } from "@/components/ui/Notice";
import { SuggestionInput } from "@/components/ui/SuggestionInput";
import { formatBytes, formatIsoDate } from "@/lib/format";
import type { InstalledMod, ModDetails } from "@/types/mods";
import { InfoItem, SectionHeading } from "./Primitives";

interface ModInfoSectionProps {
  mod: InstalledMod;
  details: ModDetails | undefined;
  detailLoading: boolean;
  detailError: string | null;
  dismissedDetailError: string | null;
  onDismissDetailError: (error: string) => void;
  onRetryDetails: () => void;
  editingCharacter: boolean;
  characterDraft: string;
  characterOptions: string[];
  savingCharacter: boolean;
  onStartEditCharacter: () => void;
  onCharacterDraftChange: (value: string) => void;
  onSubmitCharacter: () => void;
  onResetCharacter: () => void;
  onCancelCharacter: () => void;
  gameBananaId: number | null;
  availableTags: string[];
  onSaveTags: (tags: string[]) => Promise<boolean>;
}

export function ModInfoSection({
  mod,
  details,
  detailLoading,
  detailError,
  dismissedDetailError,
  onDismissDetailError,
  onRetryDetails,
  editingCharacter,
  characterDraft,
  characterOptions,
  savingCharacter,
  onStartEditCharacter,
  onCharacterDraftChange,
  onSubmitCharacter,
  onResetCharacter,
  onCancelCharacter,
  gameBananaId,
  availableTags,
  onSaveTags,
}: ModInfoSectionProps) {
  const [tagDraft, setTagDraft] = useState("");
  const [savingTags, setSavingTags] = useState(false);

  const handleAddTag = async (raw: string) => {
    const cleaned = raw.trim();
    if (!cleaned || savingTags) return;
    if (mod.tags.some((t) => t.toLowerCase() === cleaned.toLowerCase())) {
      setTagDraft("");
      return;
    }
    setSavingTags(true);
    const ok = await onSaveTags([...mod.tags, cleaned]);
    setSavingTags(false);
    if (ok) setTagDraft("");
  };

  const handleRemoveTag = async (target: string) => {
    if (savingTags) return;
    setSavingTags(true);
    await onSaveTags(mod.tags.filter((t) => t !== target));
    setSavingTags(false);
  };

  const tagSuggestions = availableTags.filter(
    (tag) => !mod.tags.some((existing) => existing.toLowerCase() === tag.toLowerCase()),
  );
  return (
    <section aria-label="Information">
      <SectionHeading
        title="Information"
        action={
          detailLoading ? (
            <Loader2 className="h-3.5 w-3.5 animate-spin text-acid-400" aria-hidden />
          ) : undefined
        }
      />

      {detailError && dismissedDetailError !== detailError ? (
        <Notice
          className="mt-2"
          message={detailError}
          onDismiss={() => onDismissDetailError(detailError)}
          action={
            <Button size="sm" variant="outline" onClick={onRetryDetails}>
              Try again
            </Button>
          }
        />
      ) : null}

      <dl className="mt-2 grid grid-cols-2 gap-x-6 gap-y-4 rounded-2xl border border-ink-800/70 bg-ink-900/45 px-4 py-4">
        <div className="min-w-0">
          <dt className="flex items-center gap-1 text-[9px] uppercase tracking-[0.14em] text-zinc-600">
            <User className="h-2.5 w-2.5" aria-hidden />
            Character
          </dt>
          <dd className="mt-1">
            {editingCharacter ? (
              <form
                className="flex items-center gap-1"
                onSubmit={(event) => {
                  event.preventDefault();
                  onSubmitCharacter();
                }}
              >
                <SuggestionInput
                  value={characterDraft}
                  onChange={onCharacterDraftChange}
                  suggestions={characterOptions}
                  maxLength={80}
                  placeholder="Character or category"
                  ariaLabel="Character or category"
                  autoFocus
                  className="min-w-0 flex-1"
                  inputClassName="h-7 rounded-lg border-ink-600 bg-ink-950 px-2 text-[11px]"
                />
                <button
                  type="submit"
                  disabled={savingCharacter}
                  aria-label="Save character"
                  className="rounded p-1 text-acid-300 transition-colors hover:text-acid-200 disabled:opacity-50"
                >
                  {savingCharacter ? (
                    <Loader2 className="h-3 w-3 animate-spin" aria-hidden />
                  ) : (
                    <Check className="h-3 w-3" aria-hidden />
                  )}
                </button>
                <button
                  type="button"
                  onClick={onResetCharacter}
                  disabled={savingCharacter}
                  aria-label="Reset to automatic detection"
                  title="Reset to automatic detection"
                  className="rounded p-1 text-zinc-500 transition-colors hover:text-acid-300 disabled:opacity-50"
                >
                  <RefreshCw className="h-3 w-3" aria-hidden />
                </button>
                <button
                  type="button"
                  onClick={onCancelCharacter}
                  aria-label="Cancel character edit"
                  className="rounded p-1 text-zinc-500 transition-colors hover:text-zinc-300"
                >
                  <X className="h-3 w-3" aria-hidden />
                </button>
              </form>
            ) : (
              <span className="inline-flex max-w-full items-center gap-1.5">
                <button
                  type="button"
                  onClick={onStartEditCharacter}
                  title="Change character or category"
                  className="group inline-flex min-w-0 items-center gap-1 text-[12px] text-zinc-300 transition-colors hover:text-acid-300"
                >
                  <span className="truncate">{mod.character || "Uncategorized"}</span>
                  <Pencil
                    className="h-2.5 w-2.5 shrink-0 opacity-0 transition-opacity group-hover:opacity-100"
                    aria-hidden
                  />
                </button>
                {mod.characterManual ? (
                  <span
                    title="Chosen by you; rescans keep this category"
                    className="shrink-0 rounded border border-ink-600 bg-ink-800/70 px-1 py-0.5 font-display text-[8px] uppercase tracking-[0.12em] text-zinc-500"
                  >
                    manual
                  </span>
                ) : null}
              </span>
            )}
          </dd>
        </div>
        <InfoItem icon={User} label="Author" value={mod.metadata?.author?.trim() || "—"} />
        <InfoItem icon={Tag} label="Version" value={mod.metadata?.version?.trim() || "—"} />
        <InfoItem
          icon={CalendarDays}
          label="Installed"
          value={formatIsoDate(details?.installedAt)}
        />
        <InfoItem
          icon={HardDrive}
          label="Folder size"
          value={details ? formatBytes(details.folderSize) : "…"}
        />
        <InfoItem
          icon={ExternalLink}
          label="Source"
          value={gameBananaId ? `GameBanana #${gameBananaId}` : "Local / unknown"}
        />
        <div className="col-span-2 min-w-0">
          <dt className="flex items-center gap-1 text-[9px] uppercase tracking-[0.14em] text-zinc-600">
            <Tag className="h-2.5 w-2.5" aria-hidden />
            Tags
          </dt>
          <dd className="mt-1.5 flex flex-wrap items-center gap-1.5">
            {mod.tags.map((tag) => (
              <span
                key={tag}
                className="inline-flex items-center gap-1 rounded-full border border-acid-400/30 bg-acid-400/10 px-2 py-0.5 text-[10px] font-medium text-acid-300"
              >
                {tag}
                <button
                  type="button"
                  disabled={savingTags}
                  onClick={() => void handleRemoveTag(tag)}
                  aria-label={`Remove tag ${tag}`}
                  className="rounded-full text-acid-300/70 transition-colors hover:text-zinc-50 disabled:opacity-40"
                >
                  <X className="h-2.5 w-2.5" aria-hidden />
                </button>
              </span>
            ))}
            <form
              className="inline-flex items-center gap-1"
              onSubmit={(event) => {
                event.preventDefault();
                void handleAddTag(tagDraft);
              }}
            >
              <SuggestionInput
                value={tagDraft}
                onChange={setTagDraft}
                suggestions={tagSuggestions}
                maxLength={32}
                placeholder={mod.tags.length === 0 ? "Add tag…" : "+ tag"}
                ariaLabel="Add custom tag"
                className="w-28"
                inputClassName="h-6 rounded-full border-ink-700 bg-ink-950/70 px-2.5 text-[10px]"
              />
              {tagDraft.trim() ? (
                <button
                  type="submit"
                  disabled={savingTags}
                  aria-label="Add tag"
                  className="inline-flex h-6 w-6 items-center justify-center rounded-full border border-acid-400/40 bg-acid-400/10 text-acid-300 transition-colors hover:bg-acid-400/20 disabled:opacity-40"
                >
                  <Plus className="h-3 w-3" aria-hidden />
                </button>
              ) : null}
            </form>
          </dd>
        </div>
        <div className="col-span-2 min-w-0">
          <dt className="text-[9px] uppercase tracking-[0.14em] text-zinc-600">Folder</dt>
          <dd
            className="mt-1 truncate font-mono text-[10px] text-zinc-500"
            title={mod.folderName}
          >
            {mod.folderName}
          </dd>
        </div>
      </dl>
    </section>
  );
}

interface RenameModDialogProps {
  open: boolean;
  draft: string;
  renaming: boolean;
  onDraftChange: (value: string) => void;
  onClose: () => void;
  onSubmit: () => void;
}

export function RenameModDialog({
  open,
  draft,
  renaming,
  onDraftChange,
  onClose,
  onSubmit,
}: RenameModDialogProps) {
  if (!open) return null;

  return (
    <div
      className="fixed inset-0 z-[80] flex items-center justify-center bg-ink-950/70 p-6 backdrop-blur-sm"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget && !renaming) {
          onClose();
        }
      }}
    >
      <form
        className="w-full max-w-md animate-fade-in rounded-2xl border border-ink-700 bg-ink-900 p-5 shadow-pop"
        onSubmit={(event) => {
          event.preventDefault();
          onSubmit();
        }}
      >
        <h3 className="font-display text-[15px] font-semibold text-zinc-100">
          Rename mod folder
        </h3>
        <p className="mt-1.5 text-[11px] leading-relaxed text-zinc-500">
          Only the folder name changes. The current enabled or disabled state is
          preserved.
        </p>
        <input
          value={draft}
          onChange={(event) => onDraftChange(event.target.value)}
          autoFocus
          disabled={renaming}
          aria-label="New mod folder name"
          className="mt-4 h-9 w-full rounded-lg border border-ink-700 bg-ink-950/60 px-3 text-[12px] text-zinc-200 focus:border-acid-400/60 focus:outline-none"
        />
        <div className="mt-4 flex justify-end gap-2">
          <Button variant="ghost" onClick={onClose} disabled={renaming}>
            Cancel
          </Button>
          <Button
            type="submit"
            variant="primary"
            loading={renaming}
            disabled={!draft.trim()}
          >
            Rename
          </Button>
        </div>
      </form>
    </div>
  );
}
