import { useCallback, useEffect, useRef, useState } from "react";
import {
  ChevronLeft,
  ChevronRight,
  Eye,
  Heart,
  ImageOff,
  TrendingUp,
} from "lucide-react";

import { IconButton } from "@/components/ui/IconButton";
import { cn } from "@/lib/cn";
import { formatCount } from "@/lib/format";
import { usePrivacyStore } from "@/store/privacy";
import type { ModSummary } from "@/types/gamebanana";

interface RailCardProps {
  mod: ModSummary;
  onOpen: () => void;
}

function RailCard({ mod, onOpen }: RailCardProps) {
  const blurPreviews = usePrivacyStore((state) => state.blurPreviews);
  const [imageFailed, setImageFailed] = useState(false);

  useEffect(() => {
    setImageFailed(false);
  }, [mod.id, mod.thumbnailUrl]);

  const showImage = Boolean(mod.thumbnailUrl) && !imageFailed;
  const label = mod.character ?? mod.subCategory ?? mod.category;

  return (
    <button
      type="button"
      onClick={onOpen}
      className="group w-[264px] shrink-0 snap-start overflow-hidden rounded-2xl border border-ink-800/90 bg-ink-900/80 text-left transition-[transform,border-color,box-shadow] duration-200 ease-smooth hover:-translate-y-0.5 hover:border-acid-400/50 hover:bg-ink-900 hover:shadow-[0_16px_36px_-24px_rgba(0,0,0,0.95)] motion-reduce:hover:translate-y-0"
    >
      <div className="relative aspect-[16/10] overflow-hidden bg-ink-850">
        {showImage ? (
          <img
            src={mod.thumbnailUrl ?? ""}
            alt=""
            loading="lazy"
            decoding="async"
            className={cn(
              "h-full w-full object-cover transition-[transform,filter] duration-300 ease-smooth group-hover:scale-[1.04]",
              blurPreviews && "scale-110 blur-xl",
            )}
            onError={() => setImageFailed(true)}
          />
        ) : (
          <div className="flex h-full w-full items-center justify-center bg-gradient-to-br from-ink-800 via-ink-850 to-ink-900">
            <ImageOff className="h-5 w-5 text-zinc-700" aria-hidden />
          </div>
        )}

        <div
          aria-hidden
          className="pointer-events-none absolute inset-0 bg-gradient-to-t from-ink-950/80 via-ink-950/10 to-transparent"
        />

        {label ? (
          <span className="absolute left-2 top-2 max-w-[65%] truncate rounded-full border border-white/15 bg-ink-950/75 px-2.5 py-0.5 font-display text-[8.5px] uppercase tracking-[0.14em] text-zinc-200 backdrop-blur">
            {label}
          </span>
        ) : null}

        {mod.version ? (
          <span className="absolute right-2 top-2 rounded-full border border-white/15 bg-ink-950/75 px-2 py-0.5 font-mono text-[9px] text-zinc-200 backdrop-blur">
            {mod.version}
          </span>
        ) : null}

        <div className="absolute inset-x-0 bottom-0 flex items-center justify-between gap-2 p-2.5">
          <div className="flex items-center gap-1.5">
            <span className="inline-flex items-center gap-1 rounded-full border border-white/10 bg-ink-950/75 px-2 py-0.5 font-mono text-[9.5px] text-zinc-200 backdrop-blur">
              <Heart className="h-2.5 w-2.5 text-hot-400" aria-hidden />
              {formatCount(mod.likes)}
            </span>
            <span className="inline-flex items-center gap-1 rounded-full border border-white/10 bg-ink-950/75 px-2 py-0.5 font-mono text-[9.5px] text-zinc-400 backdrop-blur">
              <Eye className="h-2.5 w-2.5" aria-hidden />
              {formatCount(mod.views)}
            </span>
          </div>
          {mod.nsfw === "nsfw" ? (
            <span className="shrink-0 rounded-full border border-hot-500/40 bg-hot-500/20 px-2 py-0.5 font-display text-[8px] font-medium uppercase tracking-[0.12em] text-hot-300 backdrop-blur">
              NSFW
            </span>
          ) : null}
        </div>
      </div>
      <div className="px-3.5 py-3">
        <h3
          className="truncate font-display text-[13px] font-semibold tracking-wide text-zinc-100"
          title={mod.name}
        >
          {mod.name}
        </h3>
        <p className="mt-1 truncate text-[11px] text-zinc-500">
          by {mod.author ?? "unknown"}
        </p>
      </div>
    </button>
  );
}

interface BrowseRailProps {
  /** Category name used in the shelf heading. */
  label: string;
  items: ModSummary[];
  onOpen: (modId: number) => void;
  /** Widens the catalog to this shelf's category. */
  onSeeAll: () => void;
}

/** One horizontal shelf of real trending mods, scoped to a category when the
 *  shelf has one; the category word is the only accent so rails can sit
 *  together without competing. The native scrollbar is hidden and replaced by
 *  compact prev/next buttons; the track itself still scrolls by touch, wheel and
 *  arrow keys. */
export function BrowseRail({ label, items, onOpen, onSeeAll }: BrowseRailProps) {
  const scrollerRef = useRef<HTMLDivElement | null>(null);
  const [edges, setEdges] = useState({ start: true, end: true });

  const heading = `mods in ${label}`;

  const updateEdges = useCallback(() => {
    const node = scrollerRef.current;
    if (!node) return;

    const max = node.scrollWidth - node.clientWidth;
    setEdges({
      start: node.scrollLeft <= 1,
      end: max <= 1 || node.scrollLeft >= max - 1,
    });
  }, []);

  useEffect(() => {
    updateEdges();

    const node = scrollerRef.current;
    if (!node) return;

    node.addEventListener("scroll", updateEdges, { passive: true });
    const observer =
      typeof ResizeObserver === "undefined" ? null : new ResizeObserver(updateEdges);
    observer?.observe(node);
    window.addEventListener("resize", updateEdges);

    return () => {
      node.removeEventListener("scroll", updateEdges);
      observer?.disconnect();
      window.removeEventListener("resize", updateEdges);
    };
  }, [items.length, updateEdges]);

  const scrollByPage = (direction: -1 | 1) => {
    const node = scrollerRef.current;
    if (!node) return;

    const amount = Math.max(264, Math.round(node.clientWidth * 0.9));
    const reducedMotion = window.matchMedia(
      "(prefers-reduced-motion: reduce)",
    ).matches;
    node.scrollBy({
      left: direction * amount,
      behavior: reducedMotion ? "auto" : "smooth",
    });
  };

  return (
    <section
      className="mt-8"
      aria-label={`Trending in ${label}`}
    >
      <div className="flex items-end justify-between gap-3">
        <h2 className="flex items-center gap-2 font-display text-[15px] uppercase tracking-[0.16em] text-zinc-300">
          <TrendingUp className="h-3.5 w-3.5 text-acid-400" aria-hidden />
          Trending in <span className="text-acid-400">{label}</span>
        </h2>
        <div className="flex items-center gap-2">
          <button
            type="button"
            onClick={onSeeAll}
            className="inline-flex h-8 items-center gap-1 rounded-full px-2.5 font-mono text-[9.5px] uppercase tracking-[0.16em] text-zinc-400 transition-colors hover:bg-ink-800/80 hover:text-acid-300"
          >
            See all
            <ChevronRight className="h-3 w-3" aria-hidden />
          </button>
          <div
            role="group"
            aria-label={`Scroll ${heading}`}
            className="flex items-center gap-0.5 rounded-xl border border-ink-800 bg-ink-900/80 p-0.5"
          >
            <IconButton
              label={`Previous ${heading}`}
              onClick={() => scrollByPage(-1)}
              disabled={edges.start}
              className="h-6 w-6"
            >
              <ChevronLeft className="h-3.5 w-3.5" aria-hidden />
            </IconButton>
            <IconButton
              label={`Next ${heading}`}
              onClick={() => scrollByPage(1)}
              disabled={edges.end}
              className="h-6 w-6"
            >
              <ChevronRight className="h-3.5 w-3.5" aria-hidden />
            </IconButton>
          </div>
        </div>
      </div>
      <div
        ref={scrollerRef}
        tabIndex={0}
        role="region"
        aria-label={`Trending in ${label} shelf`}
        onKeyDown={(event) => {
          if (event.key === "ArrowLeft" || event.key === "ArrowRight") {
            event.preventDefault();
            scrollByPage(event.key === "ArrowRight" ? 1 : -1);
          } else if (event.key === "Home" || event.key === "End") {
            event.preventDefault();
            const node = scrollerRef.current;
            if (!node) return;
            node.scrollTo({
              left: event.key === "Home" ? 0 : node.scrollWidth,
              behavior: "smooth",
            });
          }
        }}
        className="-mx-1 mt-3 flex snap-x scroll-px-1 gap-3 overflow-x-auto overscroll-x-contain px-1 pb-2 [scrollbar-width:none] [-ms-overflow-style:none] [&::-webkit-scrollbar]:hidden"
      >
        {items.map((mod) => (
          <RailCard key={mod.id} mod={mod} onOpen={() => onOpen(mod.id)} />
        ))}
      </div>
    </section>
  );
}

export function BrowseRailSkeleton() {
  return (
    <div aria-hidden className="mt-8 animate-pulse">
      <div className="h-4 w-52 rounded-full bg-ink-800" />
      <div className="mt-3 flex gap-3 overflow-hidden">
        {Array.from({ length: 5 }).map((_, index) => (
          <div
            key={index}
            className="w-[264px] shrink-0 overflow-hidden rounded-2xl border border-ink-800 bg-ink-900/60"
          >
            <div className="aspect-[16/10] bg-ink-850" />
            <div className="space-y-2 px-3.5 py-3">
              <div className="h-3 w-4/5 rounded-full bg-ink-800" />
              <div className="h-2.5 w-2/5 rounded-full bg-ink-800" />
            </div>
          </div>
        ))}
      </div>
    </div>
  );
}