import { useEffect, useState } from "react";
import {
  ArrowRight,
  Download,
  Heart,
  ImageOff,
  Layers,
  RefreshCw,
  Sparkles,
} from "lucide-react";
import type { LucideIcon } from "lucide-react";

import { cn } from "@/lib/cn";
import { formatCount } from "@/lib/format";
import { usePrivacyStore } from "@/store/privacy";
import type {
  GameBananaSegment,
  ModDetail,
  ModSummary,
} from "@/types/gamebanana";

export interface BrowseStats {
  /** `null` until the library has been scanned on this visit. */
  installed: number | null;
  /** `null` until updates have been checked this session. */
  updates: number | null;
  /** GameBanana downloads in flight plus the local archive batch (0 or 1). */
  queue: number;
}

interface BrowseHeroProps {
  mod: ModSummary;
  /** Full record once loaded; the summary alone still renders the hero. */
  detail?: ModDetail;
  stats: BrowseStats;
  onOpen: () => void;
  onBrowseStore: () => void;
}

/** GameBanana descriptions are rich text; the hero only needs a short teaser. */
function teaserText(
  segments: GameBananaSegment[] | null | undefined,
  limit = 240,
): string {
  const text = (segments ?? [])
    .map((segment) => segment.text)
    .join(" ")
    .replace(/\s+/g, " ")
    .trim();

  if (text.length <= limit) return text;

  const cut = text.slice(0, limit);
  const lastSpace = cut.lastIndexOf(" ");
  return `${(lastSpace > 0 ? cut.slice(0, lastSpace) : cut).trimEnd()}...`;
}

function StatTile({
  icon: Icon,
  label,
  value,
  tone = "neutral",
}: {
  icon: LucideIcon;
  label: string;
  value: number | null;
  tone?: "neutral" | "hot";
}) {
  return (
    <div className="flex items-center gap-3 px-0 sm:px-5 sm:first:pl-0 sm:last:pr-0">
      <span
        className={cn(
          "flex h-9 w-9 shrink-0 items-center justify-center rounded-xl border",
          tone === "hot"
            ? "border-hot-500/30 bg-hot-500/10 text-hot-400"
            : "border-ink-800 bg-ink-900/90 text-zinc-400",
        )}
      >
        <Icon className="h-4 w-4" aria-hidden />
      </span>
      <div className="min-w-0">
        <dt className="font-mono text-[9px] uppercase tracking-[0.16em] text-zinc-500">
          {label}
        </dt>
        <dd
          className="font-display text-lg font-semibold leading-tight text-zinc-100"
          title={value === null ? "Not scanned yet" : undefined}
        >
          {value === null ? "—" : value.toLocaleString()}
        </dd>
      </div>
    </div>
  );
}

/** The dashboard spotlight: the top trending mod as a full-bleed banner with
 *  the library numbers and the catalog shortcut directly beneath it. */
export function BrowseHero({
  mod,
  detail,
  stats,
  onOpen,
  onBrowseStore,
}: BrowseHeroProps) {
  const blurPreviews = usePrivacyStore((state) => state.blurPreviews);
  const [failedSrc, setFailedSrc] = useState<string | null>(null);

  // The ~800px gallery image carries the banner; the 220px list thumbnail is
  // only ever an ambient backdrop, so the page's largest image is never a smear.
  const heroImage = detail?.gallery[0] ?? null;
  const label = mod.category ?? detail?.category ?? mod.subCategory ?? detail?.subCategory;
  const showHero = Boolean(heroImage) && failedSrc !== heroImage;
  const showBackdrop = Boolean(mod.thumbnailUrl) && failedSrc !== mod.thumbnailUrl;

  useEffect(() => {
    setFailedSrc(null);
  }, [mod.id]);

  const description = teaserText(detail?.descriptionSegments);

  return (
    <div className="relative mt-6 overflow-hidden rounded-2xl border border-ink-700/80 bg-ink-900 shadow-[0_24px_60px_-32px_rgba(0,0,0,0.95)] ring-1 ring-inset ring-white/[0.04]">
      {/* The section paints its own opaque background and keeps every artwork
          layer in one non-negative stacking layer. The card sits at a
          fractional x (`524.71px` at this width), so a promoted, clipped
          artwork layer used to leave the 1px column at the section's left edge
          unpainted — the webview's white base showed through and blinked as the
          layers were promoted and demoted. Nothing here transforms or animates
          the artwork, so there is no layer to promote and no seam to show. */}
      <section
        aria-labelledby={`featured-${mod.id}`}
        className="relative isolate flex min-h-[340px] flex-col justify-end overflow-hidden bg-ink-900 sm:min-h-[410px] lg:min-h-[440px]"
      >
        <div aria-hidden className="pointer-events-none absolute inset-0 z-0">
          {showBackdrop ? (
            <img
              src={mod.thumbnailUrl ?? ""}
              alt=""
              className="absolute -left-6 -top-6 h-[calc(100%+3rem)] w-[calc(100%+3rem)] object-cover blur-2xl"
              onError={() => setFailedSrc(mod.thumbnailUrl ?? null)}
            />
          ) : null}

          {showHero ? (
            <img
              src={heroImage ?? ""}
              alt=""
              className={cn(
                "absolute inset-0 h-full w-full object-cover transition-[filter] duration-200",
                blurPreviews && "scale-105 blur-2xl",
              )}
              onError={() => setFailedSrc(heroImage)}
            />
          ) : (
            <>
              <div className="absolute inset-0 bg-gradient-to-br from-ink-800 via-ink-850 to-ink-900" />
              {showBackdrop ? null : (
                <div className="absolute inset-0 flex items-center justify-center">
                  <ImageOff className="h-8 w-8 text-zinc-700" aria-hidden />
                </div>
              )}
            </>
          )}
          <div className="absolute inset-0 bg-gradient-to-t from-ink-950 via-ink-950/70 to-ink-950/15" />
          <div className="absolute inset-0 bg-gradient-to-r from-ink-950/90 via-ink-950/35 to-transparent" />
        </div>

        <div className="relative z-10 w-full p-6 sm:p-8 lg:p-10">
          <div className="flex flex-wrap items-center gap-2">
            <span className="inline-flex items-center gap-1.5 rounded-full border border-acid-400/35 bg-acid-400/15 px-3 py-1 font-display text-[10px] font-semibold uppercase tracking-[0.2em] text-acid-300 backdrop-blur">
              <Sparkles className="h-3 w-3" aria-hidden />
              Featured
            </span>
            {label ? (
              <span className="inline-flex items-center rounded-full border border-white/15 bg-ink-950/65 px-3 py-1 font-display text-[10px] uppercase tracking-[0.16em] text-zinc-200 backdrop-blur">
                {label}
              </span>
            ) : null}
            {mod.nsfw === "nsfw" ? (
              <span className="inline-flex items-center rounded-full border border-hot-500/40 bg-hot-500/20 px-2.5 py-1 font-display text-[9px] font-medium uppercase tracking-[0.16em] text-hot-300 backdrop-blur">
                NSFW
              </span>
            ) : null}
          </div>

          <h2
            id={`featured-${mod.id}`}
            className="mt-3.5 max-w-[22ch] font-display text-[32px] font-bold leading-[1.04] tracking-tight text-zinc-50 sm:text-[42px] lg:text-[48px]"
          >
            {mod.name}
          </h2>

          <p className="mt-2.5 text-[13px] text-zinc-300">
            By <span className="font-medium text-zinc-100">{mod.author ?? "unknown"}</span>
          </p>

          <p className="mt-2 min-h-[2.5rem] max-w-[62ch] text-[13px] leading-relaxed text-zinc-300/90 line-clamp-2">
            {description}
          </p>

          <div className="mt-5 flex flex-wrap items-center justify-between gap-x-6 gap-y-3">
            <div className="flex flex-wrap items-center gap-2">
              {detail && detail.downloads > 0 ? (
                <span className="inline-flex items-center gap-1.5 rounded-full border border-white/10 bg-ink-950/65 px-2.5 py-1 font-mono text-[11px] text-zinc-200 backdrop-blur">
                  <Download className="h-3 w-3 text-zinc-400" aria-hidden />
                  {formatCount(detail.downloads)}
                </span>
              ) : null}
              <span className="inline-flex items-center gap-1.5 rounded-full border border-white/10 bg-ink-950/65 px-2.5 py-1 font-mono text-[11px] text-zinc-200 backdrop-blur">
                <Heart className="h-3 w-3 text-hot-400" aria-hidden />
                {formatCount(mod.likes)}
              </span>
            </div>

            <button
              type="button"
              onClick={onOpen}
              className="inline-flex h-10 items-center gap-2 rounded-xl border border-acid-400/50 bg-acid-400 px-4 font-display text-[11px] font-semibold uppercase tracking-[0.16em] text-ink-950 shadow-[0_10px_28px_-14px_rgba(202,255,66,0.75)] transition-colors hover:bg-acid-300 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-acid-400/60"
            >
              View Mod
              <ArrowRight className="h-3.5 w-3.5" aria-hidden />
            </button>
          </div>
        </div>
      </section>

      <div className="flex flex-col gap-4 border-t border-white/[0.06] bg-ink-950/90 px-6 py-4 sm:flex-row sm:items-center sm:justify-between sm:px-8 lg:px-10">
        <dl className="flex flex-wrap items-center gap-y-3 sm:divide-x sm:divide-ink-800">
          <StatTile icon={Layers} label="Installed" value={stats.installed} />
          <StatTile
            icon={RefreshCw}
            label="Updates"
            value={stats.updates}
            tone={stats.updates !== null && stats.updates > 0 ? "hot" : "neutral"}
          />
          <StatTile icon={Download} label="In queue" value={stats.queue} />
        </dl>

        <button
          type="button"
          onClick={onBrowseStore}
          className="inline-flex h-9 shrink-0 items-center justify-center gap-2 rounded-xl border border-ink-700 bg-ink-900 px-4 font-display text-[10px] font-semibold uppercase tracking-[0.16em] text-zinc-200 transition-colors hover:border-ink-500 hover:bg-ink-800 hover:text-zinc-50"
        >
          Browse Store
          <ArrowRight className="h-3.5 w-3.5" aria-hidden />
        </button>
      </div>
    </div>
  );
}

export function BrowseHeroSkeleton() {
  return (
    <div
      aria-hidden
      className="mt-6 animate-pulse overflow-hidden rounded-2xl border border-ink-800 bg-ink-900/60"
    >
      <div className="min-h-[340px] bg-ink-850 sm:min-h-[410px] lg:min-h-[440px]" />
      <div className="flex flex-col gap-4 border-t border-ink-800/80 px-6 py-4 sm:flex-row sm:items-center sm:justify-between sm:px-8">
        <div className="flex gap-6">
          <div className="h-9 w-28 rounded-xl bg-ink-800" />
          <div className="h-9 w-28 rounded-xl bg-ink-800" />
          <div className="h-9 w-28 rounded-xl bg-ink-800" />
        </div>
        <div className="h-9 w-32 rounded-xl bg-ink-800" />
      </div>
    </div>
  );
}