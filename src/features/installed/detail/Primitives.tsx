import { useCallback, type ReactNode } from "react";
import { ChevronLeft, ChevronRight, type LucideIcon } from "lucide-react";

import { cn } from "@/lib/cn";

/**
 * `inert` takes a subtree out of the tab order and the accessibility tree.
 * React 18 has no typed prop for the attribute, so the callback ref writes it
 * onto the node. A callback ref also runs when the node mounts, which matters
 * for the footer: it only exists while hotkey edits are pending, and an effect
 * keyed on `active` alone would leave it focusable. Chromium 102+ implements
 * the attribute; the app's WebView2 floor is 105.
 */
export function useInertRef(active: boolean) {
  return useCallback(
    (node: HTMLElement | null) => {
      if (!node) return;
      if (active) node.setAttribute("inert", "");
      else node.removeAttribute("inert");
    },
    [active],
  );
}

export function ViewerTab({
  active,
  onClick,
  children,
}: {
  active: boolean;
  onClick: () => void;
  children: ReactNode;
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      aria-pressed={active}
      className={cn(
        "inline-flex h-7 items-center gap-1.5 rounded-full px-2.5 text-[10px] font-medium transition-colors",
        active
          ? "bg-zinc-100 text-ink-950"
          : "text-zinc-400 hover:text-zinc-100",
      )}
    >
      {children}
    </button>
  );
}

export function StageToggle({
  active,
  label,
  title,
  onClick,
}: {
  active: boolean;
  label: string;
  title: string;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      aria-pressed={active}
      title={title}
      className={cn(
        "rounded-full px-2 py-1 text-[9px] font-medium uppercase tracking-[0.12em] transition-colors",
        active
          ? "bg-acid-400/15 text-acid-300"
          : "text-zinc-500 hover:text-zinc-200",
      )}
    >
      {label}
    </button>
  );
}

export function SectionHeading({
  title,
  action,
}: {
  title: ReactNode;
  action?: ReactNode;
}) {
  return (
    <div className="flex items-center justify-between gap-2">
      <h3 className="flex items-center gap-2 text-[11px] font-medium uppercase tracking-[0.14em] text-zinc-500">
        {title}
      </h3>
      {action}
    </div>
  );
}

export function InfoItem({
  icon: Icon,
  label,
  value,
}: {
  icon: LucideIcon;
  label: string;
  value: string;
}) {
  return (
    <div className="min-w-0">
      <dt className="flex items-center gap-1 text-[9px] uppercase tracking-[0.14em] text-zinc-600">
        <Icon className="h-2.5 w-2.5" aria-hidden />
        {label}
      </dt>
      <dd className="mt-1 truncate text-[12px] text-zinc-300" title={value}>
        {value}
      </dd>
    </div>
  );
}

export function CarouselButton({
  side,
  label,
  onClick,
}: {
  side: "left" | "right";
  label: string;
  onClick: () => void;
}) {
  const Icon = side === "left" ? ChevronLeft : ChevronRight;

  return (
    <button
      type="button"
      onClick={onClick}
      aria-label={label}
      className={cn(
        "absolute top-1/2 flex h-8 w-8 -translate-y-1/2 items-center justify-center rounded-full border border-white/10 bg-ink-950/70 text-zinc-200 backdrop-blur transition-colors hover:bg-ink-900",
        side === "left" ? "left-2" : "right-2",
      )}
    >
      <Icon className="h-4 w-4" aria-hidden />
    </button>
  );
}
