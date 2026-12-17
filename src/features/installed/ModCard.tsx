import { useEffect, useMemo, useState, type MouseEvent } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { Check, FolderOpen, Keyboard, Loader2, Star, Trash2 } from "lucide-react";

import { Badge } from "@/components/ui/Badge";
import { CharacterAvatar } from "@/components/ui/CharacterAvatar";
import { IconButton } from "@/components/ui/IconButton";
import { Switch } from "@/components/ui/Switch";
import { cn } from "@/lib/cn";
import { usePrivacyStore } from "@/store/privacy";
import type { InstalledMod } from "@/types/mods";

interface ModCardProps {
  mod: InstalledMod;
  busy: boolean;
  selected?: boolean;
  checked?: boolean;
  selectionActive?: boolean;
  onSelect: (event: MouseEvent<HTMLElement>) => void;
  onCheckToggle?: (event: MouseEvent<HTMLButtonElement>) => void;
  onToggleFavorite?: () => void;
  onToggle: (enabled: boolean) => void;
  onOpen: () => void;
  onDelete: () => void;
}

function cardKeyboardHandler(onSelect: (event: MouseEvent<HTMLElement>) => void) {
  return (event: React.KeyboardEvent<HTMLElement>) => {
    if (event.target !== event.currentTarget) return;
    if (event.key !== "Enter" && event.key !== " ") return;
    event.preventDefault();
    onSelect(event as unknown as MouseEvent<HTMLElement>);
  };
}

export function ModCard({
  mod,
  busy,
  selected = false,
  checked = false,
  selectionActive = false,
  onSelect,
  onCheckToggle,
  onToggleFavorite,
  onToggle,
  onOpen,
  onDelete,
}: ModCardProps) {
  const version = mod.metadata?.version?.trim();

  return (
    <article
      role="button"
      tabIndex={0}
      data-mod-item
      aria-label={collectionItemLabel(mod)}
      aria-expanded={selected}
      onClick={onSelect}
      onKeyDown={cardKeyboardHandler(onSelect)}
      className={cn(
        "group relative flex cursor-pointer flex-col overflow-hidden rounded-2xl border bg-ink-900/80 transition-[transform,border-color,box-shadow] duration-200 ease-smooth hover:-translate-y-0.5 hover:border-ink-500/80 hover:shadow-[0_14px_34px_-24px_rgba(0,0,0,0.95)] motion-reduce:hover:translate-y-0",
        mod.enabled ? "border-ink-800" : "border-ink-800/60",
        (selected || checked) && "border-acid-400/70 shadow-neon",
        mod.hasConflict && !checked && "border-hot-500/40 hover:border-hot-500/60",
        busy && "opacity-80",
      )}
    >
      <div className="relative aspect-[16/10] overflow-hidden bg-ink-850">
        <Thumbnail mod={mod} dimmed={!mod.enabled} />
        <div
          aria-hidden
          className="pointer-events-none absolute inset-0 bg-gradient-to-t from-ink-950/60 via-transparent to-ink-950/15"
        />

        <div className="absolute inset-x-0 top-0 flex items-start justify-between gap-1.5 p-2">
          <div className="flex flex-wrap items-center gap-1">
            {onCheckToggle ? (
              <button
                type="button"
                aria-label={
                  checked
                    ? `Deselect ${mod.displayName}`
                    : `Select ${mod.displayName}`
                }
                aria-pressed={checked}
                onClick={(event) => {
                  event.stopPropagation();
                  onCheckToggle(event);
                }}
                className={cn(
                  "flex h-5 w-5 items-center justify-center rounded-md border backdrop-blur transition-all",
                  checked
                    ? "border-acid-400 bg-acid-400 text-ink-950 opacity-100"
                    : selectionActive
                      ? "border-white/30 bg-ink-950/75 text-transparent opacity-100 hover:border-acid-400/70"
                      : "border-white/25 bg-ink-950/70 text-transparent opacity-0 hover:border-acid-400/70 group-focus-within:opacity-100 group-hover:opacity-100",
                )}
              >
                <Check className="h-3 w-3 stroke-[3]" aria-hidden />
              </button>
            ) : null}
            {!mod.linked ? <Badge tone="cyan">Unlinked</Badge> : null}
            {mod.hasConflict ? <Badge tone="hot">Conflict</Badge> : null}
          </div>

          {onToggleFavorite ? (
            <button
              type="button"
              aria-label={
                mod.favorite
                  ? `Unfavorite ${mod.displayName}`
                  : `Favorite ${mod.displayName}`
              }
              aria-pressed={mod.favorite}
              title={mod.favorite ? "Remove favorite" : "Pin as favorite"}
              onClick={(event) => {
                event.stopPropagation();
                onToggleFavorite();
              }}
              className={cn(
                "flex h-6 w-6 shrink-0 items-center justify-center rounded-full border backdrop-blur transition-all",
                mod.favorite
                  ? "border-amber-300/40 bg-ink-950/80 text-amber-300 opacity-100"
                  : "border-white/15 bg-ink-950/70 text-zinc-400 opacity-0 hover:text-amber-300 group-focus-within:opacity-100 group-hover:opacity-100",
              )}
            >
              <Star
                className={cn("h-3 w-3", mod.favorite && "fill-amber-300")}
                aria-hidden
              />
            </button>
          ) : null}
        </div>

        <div className="absolute inset-x-0 bottom-0 flex items-end justify-between gap-2 p-2">
          {mod.hotkeyCount > 0 ? (
            <span
              className="inline-flex items-center gap-1 rounded-full border border-white/10 bg-ink-950/75 px-2 py-0.5 font-mono text-[10px] leading-4 text-zinc-300 backdrop-blur"
              title={`${mod.hotkeyCount} hotkey${mod.hotkeyCount === 1 ? "" : "s"}`}
            >
              <Keyboard className="h-3 w-3 text-acid-300" aria-hidden />
              {mod.hotkeyCount}
            </span>
          ) : (
            <span />
          )}

          {version ? (
            <span className="rounded-full border border-white/10 bg-ink-950/70 px-2 py-0.5 font-mono text-[10px] leading-4 text-zinc-300 backdrop-blur">
              v{version}
            </span>
          ) : null}
        </div>
      </div>

      <div className="flex flex-1 flex-col px-3.5 pb-2.5 pt-2.5">
        <h3
          className="line-clamp-2 text-[13px] font-medium leading-snug text-zinc-100"
          title={mod.displayName}
        >
          {mod.displayName}
        </h3>
        <p
          className="mt-1 flex items-center gap-1.5 truncate text-[11px] text-zinc-500"
          title={mod.character.trim() || "Uncategorized"}
        >
          <CharacterAvatar
            character={mod.character.trim() || "Uncategorized"}
            active={mod.enabled}
            size="xs"
          />
          <span className="truncate">
            {mod.character.trim() || "Uncategorized"}
          </span>
          {mod.characterInferred ? (
            <span
              title="Character read from the mod's contents, not its name or hashes"
              className="shrink-0 rounded border border-ink-600 bg-ink-800/70 px-1 py-0.5 font-display text-[8px] uppercase tracking-[0.12em] text-zinc-500"
            >
              content
            </span>
          ) : null}
        </p>

        {mod.tags.length > 0 ? (
          <div className="mt-1.5 flex flex-wrap gap-1">
            {mod.tags.slice(0, 3).map((tag) => (
              <span
                key={tag}
                className="rounded-full border border-ink-700 bg-ink-850/90 px-1.5 py-0.5 text-[9px] text-zinc-400"
              >
                {tag}
              </span>
            ))}
            {mod.tags.length > 3 ? (
              <span className="rounded-full border border-ink-800 px-1.5 py-0.5 font-mono text-[9px] text-zinc-600">
                +{mod.tags.length - 3}
              </span>
            ) : null}
          </div>
        ) : null}

        <div className="mt-auto flex items-center justify-between gap-2 pt-3">
          <div
            className="flex items-center gap-0.5 opacity-0 transition-opacity duration-150 group-focus-within:opacity-100 group-hover:opacity-100"
            onClick={(event) => event.stopPropagation()}
          >
            {busy ? (
              <Loader2
                className="mr-1 h-3.5 w-3.5 animate-spin text-acid-400"
                aria-hidden
              />
            ) : (
              <>
                <IconButton label="Open folder" onClick={onOpen} disabled={busy}>
                  <FolderOpen className="h-3.5 w-3.5" aria-hidden />
                </IconButton>
                <IconButton
                  label="Delete mod"
                  onClick={onDelete}
                  disabled={busy}
                  tone="danger"
                >
                  <Trash2 className="h-3.5 w-3.5" aria-hidden />
                </IconButton>
              </>
            )}
          </div>

          <div
            className="flex items-center gap-2"
            onClick={(event) => event.stopPropagation()}
          >
            <span
              className={cn(
                "text-[10px] font-medium",
                mod.enabled ? "text-acid-300/80" : "text-zinc-600",
              )}
            >
              {mod.enabled ? "Enabled" : "Disabled"}
            </span>
            <Switch
              checked={mod.enabled}
              onCheckedChange={onToggle}
              disabled={busy}
              label={`${mod.enabled ? "Disable" : "Enable"} ${mod.displayName}`}
            />
          </div>
        </div>
      </div>
    </article>
  );
}

/** Dense horizontal variant used by the list view. */
export function ModRow({
  mod,
  busy,
  selected = false,
  checked = false,
  selectionActive = false,
  onSelect,
  onCheckToggle,
  onToggleFavorite,
  onToggle,
  onOpen,
  onDelete,
}: ModCardProps) {
  const version = mod.metadata?.version?.trim();

  return (
    <article
      role="button"
      tabIndex={0}
      data-mod-item
      aria-label={collectionItemLabel(mod)}
      aria-expanded={selected}
      onClick={onSelect}
      onKeyDown={cardKeyboardHandler(onSelect)}
      className={cn(
        "group flex cursor-pointer items-center gap-3 rounded-xl border bg-ink-900/60 px-2.5 py-2 transition-colors duration-150 ease-smooth hover:border-ink-500/80 hover:bg-ink-900",
        mod.enabled ? "border-ink-800" : "border-ink-800/60",
        (selected || checked) && "border-acid-400/70 shadow-neon",
        mod.hasConflict && !checked && "border-hot-500/40",
        busy && "opacity-80",
      )}
    >
      {onCheckToggle ? (
        <button
          type="button"
          aria-label={
            checked
              ? `Deselect ${mod.displayName}`
              : `Select ${mod.displayName}`
          }
          aria-pressed={checked}
          onClick={(event) => {
            event.stopPropagation();
            onCheckToggle(event);
          }}
          className={cn(
            "flex h-4 w-4 shrink-0 items-center justify-center rounded border transition-all",
            checked
              ? "border-acid-400 bg-acid-400 text-ink-950"
              : selectionActive
                ? "border-ink-500 bg-ink-950 text-transparent hover:border-acid-400/70"
                : "border-ink-700 bg-ink-950/70 text-transparent opacity-60 hover:border-acid-400/70 group-hover:opacity-100",
          )}
        >
          <Check className="h-2.5 w-2.5 stroke-[3]" aria-hidden />
        </button>
      ) : null}

      <div className="relative h-11 w-[4.5rem] shrink-0 overflow-hidden rounded-lg bg-ink-850">
        <Thumbnail mod={mod} dimmed={!mod.enabled} compact />
      </div>

      <div className="min-w-0 flex-1">
        <div className="flex min-w-0 items-center gap-2">
          {onToggleFavorite ? (
            <button
              type="button"
              aria-label={
                mod.favorite
                  ? `Unfavorite ${mod.displayName}`
                  : `Favorite ${mod.displayName}`
              }
              onClick={(event) => {
                event.stopPropagation();
                onToggleFavorite();
              }}
              className={cn(
                "shrink-0 transition-colors",
                mod.favorite
                  ? "text-amber-300"
                  : "text-zinc-700 opacity-0 hover:text-amber-300 group-hover:opacity-100",
              )}
            >
              <Star
                className={cn("h-3 w-3", mod.favorite && "fill-amber-300")}
                aria-hidden
              />
            </button>
          ) : null}
          <h3 className="truncate text-[12.5px] font-medium text-zinc-100">
            {mod.displayName}
          </h3>
          {!mod.linked ? <Badge tone="cyan">Unlinked</Badge> : null}
          {mod.hasConflict ? <Badge tone="hot">Conflict</Badge> : null}
          {mod.tags.slice(0, 2).map((tag) => (
            <span
              key={tag}
              className="hidden shrink-0 rounded-full border border-ink-700 bg-ink-850 px-1.5 py-0.5 text-[9px] text-zinc-400 sm:inline"
            >
              {tag}
            </span>
          ))}
        </div>
        <p className="mt-0.5 flex min-w-0 items-center gap-1.5 truncate text-[11px] text-zinc-500">
          <CharacterAvatar
            character={mod.character.trim() || "Uncategorized"}
            active={mod.enabled}
            size="xs"
          />
          <span className="truncate">{mod.character.trim() || "Uncategorized"}</span>
          {mod.characterInferred ? (
            <span
              title="Character read from the mod's contents, not its name or hashes"
              className="shrink-0 rounded border border-ink-600 bg-ink-800/70 px-1 py-0.5 font-display text-[8px] uppercase tracking-[0.12em] text-zinc-500"
            >
              content
            </span>
          ) : null}
          <span className="text-zinc-700">·</span>
          <span className="truncate font-mono text-[10px]">{mod.folderName}</span>
          {version ? (
            <>
              <span className="text-zinc-700">·</span>
              <span className="font-mono text-[10px]">v{version}</span>
            </>
          ) : null}
          {mod.hotkeyCount > 0 ? (
            <>
              <span className="text-zinc-700">·</span>
              <span
                className="inline-flex shrink-0 items-center gap-1 font-mono text-[10px] text-zinc-400"
                title={`${mod.hotkeyCount} hotkey${mod.hotkeyCount === 1 ? "" : "s"}`}
              >
                <Keyboard className="h-3 w-3 text-acid-300" aria-hidden />
                {mod.hotkeyCount}
              </span>
            </>
          ) : null}
        </p>
      </div>

      <div
        className="flex shrink-0 items-center gap-1 opacity-0 transition-opacity duration-150 group-focus-within:opacity-100 group-hover:opacity-100"
        onClick={(event) => event.stopPropagation()}
      >
        {busy ? (
          <Loader2 className="h-3.5 w-3.5 animate-spin text-acid-400" aria-hidden />
        ) : (
          <>
            <IconButton label="Open folder" onClick={onOpen} disabled={busy}>
              <FolderOpen className="h-3.5 w-3.5" aria-hidden />
            </IconButton>
            <IconButton
              label="Delete mod"
              onClick={onDelete}
              disabled={busy}
              tone="danger"
            >
              <Trash2 className="h-3.5 w-3.5" aria-hidden />
            </IconButton>
          </>
        )}
      </div>

      <div
        className="flex shrink-0 items-center gap-2"
        onClick={(event) => event.stopPropagation()}
      >
        <span
          className={cn(
            "hidden text-[10px] font-medium sm:inline",
            mod.enabled ? "text-acid-300/80" : "text-zinc-600",
          )}
        >
          {mod.enabled ? "Enabled" : "Disabled"}
        </span>
        <Switch
          checked={mod.enabled}
          onCheckedChange={onToggle}
          disabled={busy}
          label={`${mod.enabled ? "Disable" : "Enable"} ${mod.displayName}`}
        />
      </div>
    </article>
  );
}

function Thumbnail({
  mod,
  dimmed,
  compact = false,
}: {
  mod: InstalledMod;
  dimmed: boolean;
  compact?: boolean;
}) {
  const blurPreviews = usePrivacyStore((state) => state.blurPreviews);
  const [localFailed, setLocalFailed] = useState(false);
  const [remoteFailed, setRemoteFailed] = useState(false);

  useEffect(() => {
    setLocalFailed(false);
    setRemoteFailed(false);
  }, [mod.folderName, mod.thumbnailPath]);

  // Rust only reports a root image whose name contains "preview", so a
  // texture can never take this slot. Chain: local preview, GameBanana remote
  // thumbnail, then the initials placeholder below.
  const localSrc = useMemo(() => {
    if (!mod.thumbnailPath || localFailed) return null;
    return convertFileSrc(mod.thumbnailPath);
  }, [mod.thumbnailPath, localFailed]);

  const remoteSrc =
    !remoteFailed && mod.metadata?.thumbnailUrl ? mod.metadata.thumbnailUrl : null;

  const src = localSrc ?? remoteSrc;

  if (!src) {
    return (
      <div className="relative flex h-full w-full flex-col items-center justify-center gap-1 overflow-hidden bg-gradient-to-br from-ink-800 via-ink-850 to-ink-900">
        <span
          aria-hidden
          className="absolute inset-0 opacity-[0.04]"
          style={{
            backgroundImage:
              "repeating-linear-gradient(135deg, #ffffff 0 1px, transparent 1px 12px)",
          }}
        />
        <span
          className={cn(
            "relative flex items-center justify-center rounded-full border font-display font-semibold",
            compact ? "h-6 w-6 text-[11px]" : "h-10 w-10 text-base",
            dimmed
              ? "border-ink-600/60 bg-ink-800/60 text-zinc-600"
              : "border-acid-400/25 bg-acid-400/[0.07] text-acid-300/80",
          )}
        >
          {initials(mod)}
        </span>
        {compact ? null : (
          <span className="relative text-[8px] uppercase tracking-[0.18em] text-zinc-600">
            No preview
          </span>
        )}
      </div>
    );
  }

  return (
    <img
      src={src}
      alt=""
      loading="lazy"
      decoding="async"
      className={cn(
        "h-full w-full object-cover transition-[transform,filter] duration-300 ease-smooth group-hover:scale-[1.03] motion-reduce:transform-none",
        dimmed && "grayscale",
        blurPreviews && (compact ? "scale-110 blur-md" : "scale-110 blur-xl"),
      )}
      onError={() => {
        if (localSrc) setLocalFailed(true);
        else setRemoteFailed(true);
      }}
    />
  );
}

function initials(mod: InstalledMod): string {
  const source = mod.displayName.trim() || mod.baseName;
  return source.slice(0, 1).toUpperCase();
}

/**
 * Screen-reader label for one library card. Spelling out the character, state
 * and conflict keeps the grid usable without opening every detail panel.
 */
function collectionItemLabel(mod: InstalledMod): string {
  const state = [
    mod.character.trim() || "Uncategorized",
    mod.enabled ? null : "disabled",
    mod.hasConflict ? "conflicting hashes" : null,
  ]
    .filter(Boolean)
    .join(", ");

  return `Open details for ${mod.displayName} (${state})`;
}
