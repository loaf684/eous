import type { ReactNode } from "react";
import { PanelLeftClose, PanelLeftOpen, Search, X } from "lucide-react";

import { IconButton } from "@/components/ui/IconButton";
import { cn } from "@/lib/cn";
import type {
  MeshPart,
  MeshPreview,
  PreviewToggle,
  PreviewToggleSave,
  PreviewToggleSync,
} from "@/types/preview";

/**
 * The option buttons for one preview toggle. Kept apart from the label so the
 * compact strip and the many-toggle grid can lay them out cleanly with organic
 * pill widths (never clipping multi-digit indices or On/Off text).
 */
export function ToggleOptions({
  toggle,
  selected,
  busy,
  onSelect,
  layout = "inline",
}: {
  toggle: PreviewToggle;
  selected: string;
  busy: boolean;
  onSelect: (value: string) => void;
  layout?: "inline" | "rail";
}) {
  // A plain 0/1 pair reads better as Off/On than as two bare numbers.
  const binary =
    toggle.options.length === 2 &&
    toggle.options[0] === "0" &&
    toggle.options[1] === "1";

  const renderOption = (option: string) => {
    const active = selected === option;
    const display = binary ? (option === "1" ? "On" : "Off") : option;

    return (
      <button
        key={option}
        type="button"
        disabled={busy}
        onClick={active ? undefined : () => onSelect(option)}
        aria-pressed={active}
        aria-label={`${toggle.label}: ${display}`}
        title={active ? "Selected" : `Switch ${toggle.label} to ${display}`}
        className={cn(
          "min-w-[24px] rounded-full px-1.5 py-0.5 text-center text-[10px] font-medium transition-colors disabled:opacity-40",
          active
            ? "cursor-default bg-acid-400/20 text-acid-300 shadow-[inset_0_0_0_1px_rgba(202,255,66,0.28)]"
            : "text-zinc-500 hover:bg-white/5 hover:text-zinc-200",
        )}
      >
        {display}
      </button>
    );
  };

  if (layout !== "rail") {
    return (
      <div className="inline-flex max-w-full flex-wrap items-center gap-0.5 rounded-full border border-ink-700 bg-ink-950/50 p-0.5">
        {toggle.options.map(renderOption)}
      </div>
    );
  }

  return (
    <div className="inline-flex max-w-full flex-wrap items-center justify-end gap-0.5 rounded-xl border border-ink-700/90 bg-ink-950/50 p-0.5">
      {toggle.options.map(renderOption)}
    </div>
  );
}

/**
 * Where a toggle change went, shown next to Save/Discard. When the game is
 * running, the backend re-applies only this mod's keys after 3DMigoto rewrites
 * `d3dx_user.ini`; the watcher reports when it repaired a rewrite or stopped.
 */
function ToggleSaveStatus({
  saved,
  sync,
}: {
  saved: PreviewToggleSave | null;
  sync: PreviewToggleSync | null;
}) {
  const refused = saved
    ? [
        saved.missing.length > 0
          ? `preview only: ${saved.missing.join(", ")}`
          : null,
        saved.ambiguous.length > 0
          ? `declared in several INIs: ${saved.ambiguous.join(", ")}`
          : null,
      ]
        .filter(Boolean)
        .join(" · ")
    : "";

  if (refused) {
    return (
      <span
        className="text-[9px] text-amber-400"
        title="These toggles stayed in the preview only; the game's file was not changed for them."
      >
        {refused}
      </span>
    );
  }

  if (sync?.state === "bound" || sync?.state === "locked") {
    return (
      <span className="text-[9px] text-amber-400" title={sync.message}>
        {sync.state === "bound"
          ? "Saved · game keeps rewriting it"
          : "Saved · file locked"}
      </span>
    );
  }

  if (sync?.state === "applied") {
    return (
      <span className="text-[9px] text-acid-300/80" title={sync.message}>
        Saved · kept while the game runs
      </span>
    );
  }

  return (
    <span
      className="text-[9px] text-zinc-600"
      title={
        saved?.gameRunning
          ? "3DMigoto rewrites d3dx_user.ini on F10 and exit; Eous re-applies only this mod's saved values after each rewrite."
          : "Saved in the app and in d3dx_user.ini."
      }
    >
      {saved?.gameRunning ? "Saved · kept while the game runs" : "Saved"}
    </span>
  );
}

/** Save/Discard controls and persistence status for staged preview toggles. */
export function ToggleActions({
  staged,
  dirty,
  hasSaved,
  saved,
  sync,
  busy,
  onSave,
  onDiscard,
}: {
  staged: boolean;
  dirty: boolean;
  hasSaved: boolean;
  saved: PreviewToggleSave | null;
  sync: PreviewToggleSync | null;
  busy: boolean;
  onSave: () => void;
  onDiscard: () => void;
}) {
  if (!staged && !saved && !hasSaved) return null;

  return (
    <div className="ml-auto flex shrink-0 items-center gap-2">
      {dirty ? (
        <span
          className="text-[9px] uppercase tracking-[0.12em] text-amber-200/90"
          title="The preview shows these values. The game still loads the saved ones until you save."
        >
          Not saved
        </span>
      ) : (
        <ToggleSaveStatus saved={saved} sync={sync} />
      )}
      <button
        type="button"
        onClick={onSave}
        disabled={!dirty || busy}
        className={cn(
          "rounded-full border px-2 py-0.5 text-[9px] font-medium uppercase tracking-[0.12em] transition-colors disabled:cursor-default disabled:opacity-40",
          dirty
            ? "border-acid-400/40 bg-acid-400/10 text-acid-300 hover:bg-acid-400/20"
            : "border-transparent text-zinc-600",
        )}
        title={
          dirty
            ? "Write these values where the game reads them (the mod's d3dx_user.ini)"
            : "Nothing staged: the game already loads these values"
        }
      >
        Save
      </button>
      {dirty ? (
        <button
          type="button"
          onClick={onDiscard}
          disabled={busy}
          className="rounded-full px-2 py-0.5 text-[9px] font-medium uppercase tracking-[0.12em] text-zinc-300 transition-colors hover:text-zinc-50 disabled:opacity-40"
          title="Discard unsaved preview toggles and revert to saved values"
        >
          Discard
        </button>
      ) : null}
    </div>
  );
}

export interface PartChipsProps {
  parts: MeshPart[];
  hiddenParts: string[];
  onToggle: (name: string) => void;
  onSolo: (name: string) => void;
}

/** Part visibility chips: click to toggle, Alt+click to solo one part. */
export function PartChips({ parts, hiddenParts, onToggle, onSolo }: PartChipsProps) {
  return (
    <>
      {parts.map((part) => {
        const visible = !hiddenParts.includes(part.name);
        return (
          <button
            key={part.name}
            type="button"
            onClick={(event) => {
              if (event.altKey || event.shiftKey) onSolo(part.name);
              else onToggle(part.name);
            }}
            aria-pressed={visible}
            className={cn(
              "rounded-full border px-2 py-0.5 text-[10px] transition-colors",
              visible
                ? "border-acid-400/40 bg-acid-400/10 text-acid-300"
                : "border-ink-700 text-zinc-600 hover:text-zinc-400",
            )}
            title={`${part.triangleCount.toLocaleString()} triangles · Click to toggle · Alt+click to solo`}
          >
            {part.name}
          </button>
        );
      })}
    </>
  );
}

interface PreviewTogglePanelProps {
  preview: MeshPreview;
  stageExpanded: boolean;
  railCollapsed: boolean;
  onRailCollapsedChange: (collapsed: boolean) => void;
  toggleSearch: string;
  onToggleSearchChange: (search: string) => void;
  filteredToggles: PreviewToggle[];
  toggleValues: Record<string, string>;
  savedValues: Record<string, string>;
  initialValues: Record<string, string>;
  hiddenParts: string[];
  previewBusy: boolean;
  toggleActions: ReactNode;
  onSelectToggle: (name: string, value: string) => void;
  onTogglePart: (name: string) => void;
  onSoloPart: (name: string) => void;
  onShowAllParts: () => void;
}

/** Expanded sidebar rail or docked strip/grid for in-game model toggles & parts. */
export function PreviewTogglePanel({
  preview,
  stageExpanded,
  railCollapsed,
  onRailCollapsedChange,
  toggleSearch,
  onToggleSearchChange,
  filteredToggles,
  toggleValues,
  savedValues,
  initialValues,
  hiddenParts,
  previewBusy,
  toggleActions,
  onSelectToggle,
  onTogglePart,
  onSoloPart,
  onShowAllParts,
}: PreviewTogglePanelProps) {
  const toggleCount = preview.toggles.length;
  const compactToggles = toggleCount <= 8;

  if (toggleCount === 0 && !(stageExpanded && preview.parts.length > 1)) {
    return null;
  }

  if (stageExpanded) {
    if (railCollapsed) {
      return (
        <button
          type="button"
          onClick={() => onRailCollapsedChange(false)}
          className="absolute left-3 top-3 z-10 inline-flex items-center gap-1.5 rounded-full border border-white/10 bg-ink-950/80 px-3 py-1.5 text-[10px] font-medium uppercase tracking-[0.12em] text-zinc-300 shadow-pop backdrop-blur transition-colors hover:border-acid-400/40 hover:text-zinc-50"
          title="Show toggles & parts sidebar"
        >
          <PanelLeftOpen className="h-3.5 w-3.5 text-acid-300" aria-hidden />
          {toggleCount > 0 ? `Toggles (${toggleCount})` : "Parts"}
        </button>
      );
    }

    return (
      <aside className="absolute bottom-3 left-3 top-3 z-10 flex w-[276px] flex-col overflow-hidden rounded-xl border border-white/10 bg-ink-950/85 shadow-pop backdrop-blur">
        <div className="flex items-center justify-between gap-2 border-b border-white/5 px-3 py-2">
          <div className="flex items-center gap-2">
            <span className="text-[10px] font-medium uppercase tracking-[0.14em] text-zinc-400">
              {toggleCount > 0 ? "In-game toggles" : "Parts"}
            </span>
            <span className="font-mono text-[10px] text-zinc-600">
              {toggleCount > 0 ? toggleCount : preview.parts.length}
            </span>
          </div>
          <IconButton
            label="Collapse sidebar"
            onClick={() => onRailCollapsedChange(true)}
            className="h-6 w-6"
          >
            <PanelLeftClose className="h-3.5 w-3.5" aria-hidden />
          </IconButton>
        </div>
        {toggleCount > 8 ? (
          <div className="border-b border-white/5 px-3 py-1.5">
            <label className="flex h-7 items-center gap-1.5 rounded-lg border border-white/10 bg-ink-900/70 px-2">
              <Search className="h-3 w-3 shrink-0 text-zinc-500" aria-hidden />
              <input
                type="search"
                value={toggleSearch}
                onChange={(event) => onToggleSearchChange(event.target.value)}
                placeholder="Filter toggles…"
                aria-label="Filter in-game toggles"
                className="h-full w-full bg-transparent text-[11px] text-zinc-200 placeholder:text-zinc-600 focus:outline-none"
              />
              {toggleSearch ? (
                <button
                  type="button"
                  onClick={() => onToggleSearchChange("")}
                  aria-label="Clear toggle filter"
                  className="text-zinc-500 hover:text-zinc-200"
                >
                  <X className="h-3 w-3" aria-hidden />
                </button>
              ) : null}
            </label>
          </div>
        ) : null}
        {toggleCount > 0 ? (
          <div className="min-h-0 flex-1 overflow-y-auto px-3 py-1">
            {filteredToggles.map((toggle) => {
              const currentVal = toggleValues[toggle.name] ?? toggle.value;
              const baseline =
                savedValues[toggle.name] ?? initialValues[toggle.name] ?? toggle.value;
              const rowDirty =
                toggleValues[toggle.name] !== undefined &&
                toggleValues[toggle.name] !== baseline;
              return (
                <div
                  key={toggle.name}
                  className="flex flex-wrap items-center gap-x-2 gap-y-1.5 border-b border-white/5 py-1.5 last:border-b-0"
                  title={`$${toggle.name}`}
                >
                  <span className="flex min-w-0 grow items-center gap-1.5 break-words text-[10px] font-medium uppercase leading-snug tracking-[0.1em] text-zinc-300">
                    {rowDirty ? (
                      <span
                        aria-hidden
                        className="h-1.5 w-1.5 shrink-0 rounded-full bg-amber-300"
                        title="Modified (not saved)"
                      />
                    ) : null}
                    {toggle.label}
                  </span>
                  <div className="ml-auto flex min-w-0">
                    <ToggleOptions
                      toggle={toggle}
                      layout="rail"
                      selected={currentVal}
                      busy={previewBusy}
                      onSelect={(value) => onSelectToggle(toggle.name, value)}
                    />
                  </div>
                </div>
              );
            })}
            {filteredToggles.length === 0 ? (
              <p className="py-4 text-center text-[11px] text-zinc-500">
                No toggles match “{toggleSearch}”.
              </p>
            ) : null}
          </div>
        ) : null}
        {preview.parts.length > 1 ? (
          <div className={cn("px-3 py-2", toggleCount > 0 && "border-t border-white/5")}>
            <div className="mb-1.5 flex items-center justify-between gap-2">
              <span className="text-[10px] uppercase tracking-[0.14em] text-zinc-500">
                Parts
              </span>
              <div className="flex items-center gap-2">
                {hiddenParts.length > 0 ? (
                  <button
                    type="button"
                    onClick={onShowAllParts}
                    className="text-[9px] uppercase tracking-[0.1em] text-acid-300 hover:text-acid-200"
                  >
                    Show all
                  </button>
                ) : null}
                <span className="font-mono text-[10px] text-zinc-600">
                  {preview.parts.length}
                </span>
              </div>
            </div>
            <div className="flex max-h-28 flex-wrap gap-1.5 overflow-y-auto">
              <PartChips
                parts={preview.parts}
                hiddenParts={hiddenParts}
                onToggle={onTogglePart}
                onSolo={onSoloPart}
              />
            </div>
          </div>
        ) : null}
        {toggleActions ? (
          <div className="border-t border-white/5 px-3 py-2">{toggleActions}</div>
        ) : null}
      </aside>
    );
  }

  if (compactToggles) {
    return (
      <div className="flex flex-wrap items-center gap-x-4 gap-y-2 border-b border-ink-800/80 px-6 py-2.5">
        <span className="text-[10px] uppercase tracking-[0.14em] text-zinc-600">
          In-game toggles
        </span>
        <span className="font-mono text-[10px] text-zinc-600">{toggleCount}</span>
        {preview.toggles.map((toggle) => {
          const baseline =
            savedValues[toggle.name] ?? initialValues[toggle.name] ?? toggle.value;
          const rowDirty =
            toggleValues[toggle.name] !== undefined &&
            toggleValues[toggle.name] !== baseline;
          return (
            <div
              key={toggle.name}
              className="flex items-center gap-1.5"
              title={`$${toggle.name}`}
            >
              <span className="flex items-center gap-1 text-[10px] uppercase tracking-[0.12em] text-zinc-400">
                {rowDirty ? (
                  <span aria-hidden className="h-1.5 w-1.5 rounded-full bg-amber-300" />
                ) : null}
                {toggle.label}
              </span>
              <ToggleOptions
                toggle={toggle}
                selected={toggleValues[toggle.name] ?? toggle.value}
                busy={previewBusy}
                onSelect={(value) => onSelectToggle(toggle.name, value)}
              />
            </div>
          );
        })}
        {toggleActions}
      </div>
    );
  }

  return (
    <div className="border-b border-ink-800/80 px-6 py-2.5">
      <div className="flex flex-wrap items-center gap-2">
        <span className="text-[10px] uppercase tracking-[0.14em] text-zinc-600">
          In-game toggles
        </span>
        <span className="font-mono text-[10px] text-zinc-600">{toggleCount}</span>
        <label className="ml-1 flex h-6 w-36 items-center gap-1 rounded-md border border-ink-800 bg-ink-900/70 px-2">
          <Search className="h-2.5 w-2.5 shrink-0 text-zinc-600" aria-hidden />
          <input
            type="search"
            value={toggleSearch}
            onChange={(event) => onToggleSearchChange(event.target.value)}
            placeholder="Filter…"
            aria-label="Filter in-game toggles"
            className="h-full w-full bg-transparent text-[10px] text-zinc-300 placeholder:text-zinc-600 focus:outline-none"
          />
        </label>
        {toggleActions}
      </div>
      <div className="mt-2 grid max-h-48 grid-cols-1 gap-x-6 gap-y-1.5 overflow-y-auto pr-1 sm:grid-cols-2">
        {filteredToggles.map((toggle) => {
          const baseline =
            savedValues[toggle.name] ?? initialValues[toggle.name] ?? toggle.value;
          const rowDirty =
            toggleValues[toggle.name] !== undefined &&
            toggleValues[toggle.name] !== baseline;
          return (
            <div
              key={toggle.name}
              className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1"
              title={`$${toggle.name}`}
            >
              <span className="flex min-w-0 grow items-center gap-1.5 break-words text-[10px] uppercase leading-snug tracking-[0.1em] text-zinc-400">
                {rowDirty ? (
                  <span aria-hidden className="h-1.5 w-1.5 shrink-0 rounded-full bg-amber-300" />
                ) : null}
                {toggle.label}
              </span>
              <div className="ml-auto">
                <ToggleOptions
                  toggle={toggle}
                  selected={toggleValues[toggle.name] ?? toggle.value}
                  busy={previewBusy}
                  onSelect={(value) => onSelectToggle(toggle.name, value)}
                />
              </div>
            </div>
          );
        })}
        {filteredToggles.length === 0 ? (
          <p className="col-span-full py-2 text-[11px] text-zinc-500">
            No toggles match “{toggleSearch}”.
          </p>
        ) : null}
      </div>
    </div>
  );
}
