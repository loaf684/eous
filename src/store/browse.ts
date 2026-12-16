import { create } from "zustand";

import { api } from "@/lib/api";
import { toUserMessage } from "@/lib/errors";
import { useModsStore } from "@/store/mods";
import type {
  BrowseShelf,
  BrowseSort,
  CategoryChip,
  CharacterMapStatus,
  ModDetail,
  ModSummary,
  NsfwFilter,
} from "@/types/gamebanana";

export type BrowseView = "grid" | "list";

const VIEW_STORAGE_KEY = "zzmm.browseView";
const NSFW_STORAGE_KEY = "zzmm.browseNsfw";

function readStoredView(): BrowseView {
  try {
    return localStorage.getItem(VIEW_STORAGE_KEY) === "list" ? "list" : "grid";
  } catch {
    return "grid";
  }
}

/** The content filter is a privacy preference, so it sticks like the view
 *  choice does. Default SFW: the browser is safe until the user asks for more. */
function readStoredNsfw(): NsfwFilter {
  try {
    const stored = localStorage.getItem(NSFW_STORAGE_KEY);
    return stored === "all" || stored === "nsfw" || stored === "sfw"
      ? stored
      : "sfw";
  } catch {
    return "sfw";
  }
}

export interface BrowseFilters {
  search: string;
  sort: BrowseSort;
  categoryId: number | null;
  character: string;
  nsfw: NsfwFilter;
}

interface BrowseStore {
  filters: BrowseFilters;
  view: BrowseView;
  categories: CategoryChip[];
  categoryError: string | null;

  /** Last loaded GameBanana -> roster mapping, and the in-flight guard. */
  characterMap: CharacterMapStatus | null;
  characterMapLoading: boolean;

  rails: BrowseShelf[];
  railsLoading: boolean;
  railsError: string | null;

  items: ModSummary[];
  cursor: number | null;
  hasMore: boolean;
  total: number;
  lastCached: boolean;
  isLoading: boolean;
  isLoadingMore: boolean;
  error: string | null;

  details: Record<number, ModDetail>;
  detailLoadingId: number | null;
  detailError: string | null;

  setSearch: (value: string) => void;
  setSort: (value: BrowseSort) => void;
  setCategory: (id: number | null) => void;
  setCharacter: (value: string) => void;
  setNsfw: (value: NsfwFilter) => void;
  setView: (view: BrowseView) => void;
  /**
   * Drop everything the previous game's catalogue produced. Called on a profile
   * switch: a GameBanana category id and a character name mean nothing in
   * another game's tree, so they go with the rows.
   */
  resetForGame: () => void;
  refresh: () => void;
  loadMore: () => void;
  loadCategories: () => Promise<void>;
  /** Load the character mapping and refresh it in the background when stale.
   *  Never awaited by the page's first render. */
  loadCharacterMap: (force?: boolean) => Promise<void>;
  loadDetail: (modId: number) => Promise<void>;
  /** The character `sort=trending` shelf, independent of the result feed. */
  loadRails: (force?: boolean) => Promise<void>;
  /** Featured hero detail (description, gallery, downloads); failures stay quiet. */
  loadSpotlightDetail: (modId: number) => Promise<void>;
}

/** Guards against out-of-order responses when filters change mid-request. */
let requestSeq = 0;
/** Same, for the storefront feed: a content-mode change must not let an older
 *  response publish shelves for the wrong mode. */
let railsSeq = 0;

function mergeUnique(existing: ModSummary[], incoming: ModSummary[]): ModSummary[] {
  const seen = new Set(existing.map((item) => item.id));
  return [...existing, ...incoming.filter((item) => !seen.has(item.id))];
}

export const useBrowseStore = create<BrowseStore>((set, get) => {
  const fetchPage = async (append: boolean) => {
    const { filters, cursor, categories } = get();
    const seq = ++requestSeq;

    set(
      append
        ? { isLoadingMore: true, error: null }
        : {
            isLoading: true,
            isLoadingMore: false,
            error: null,
          },
    );

    try {
      const page = await api.gamebanana.browse({
        cursor: append ? cursor : null,
        search: filters.search.trim() || null,
        sort: filters.sort,
        categoryId: filters.categoryId,
        categoryName: filters.categoryId
          ? (categories.find((category) => category.id === filters.categoryId)?.name ??
            null)
          : null,
        character: filters.character.trim() || null,
        nsfw: filters.nsfw,
      });

      // A newer request superseded this one.
      if (seq !== requestSeq) return;

      set((state) => ({
        items: append ? mergeUnique(state.items, page.items) : page.items,
        cursor: page.nextCursor,
        hasMore: page.hasMore,
        total: page.total,
        lastCached: page.cached,
        isLoading: false,
        isLoadingMore: false,
      }));
    } catch (error) {
      if (seq !== requestSeq) return;
      // A failed reset cannot keep the previous filter's rows: the page would
      // show mods the current filters exclude. An appended page keeps its base.
      set(
        append
          ? { isLoadingMore: false, error: toUserMessage(error) }
          : {
              isLoading: false,
              isLoadingMore: false,
              error: toUserMessage(error),
              items: [],
              cursor: null,
              hasMore: false,
            },
      );
    }
  };

  const applyFilters = (patch: Partial<BrowseFilters>) => {
    set((state) => ({ filters: { ...state.filters, ...patch } }));
    void fetchPage(false);
  };

  return {
    filters: { search: "", sort: "newest", categoryId: null, character: "", nsfw: readStoredNsfw() },
    view: readStoredView(),
    categories: [],
    categoryError: null,

    characterMap: null,
    characterMapLoading: false,

    rails: [],
    railsLoading: false,
    railsError: null,

    items: [],
    cursor: null,
    hasMore: true,
    total: 0,
    lastCached: false,
    isLoading: false,
    isLoadingMore: false,
    error: null,

    details: {},
    detailLoadingId: null,
    detailError: null,

    /**
     * Reset for a profile switch. Search text, sort, content mode and the view
     * choice are about the user rather than the game, so they stay; the category
     * and character filters name the other game's taxonomy and do not.
     */
    resetForGame: () => {
      // Responses already in flight must not repopulate the store for the game
      // that was just left.
      requestSeq++;
      railsSeq++;

      set((state) => ({
        filters: { ...state.filters, categoryId: null, character: "" },
        categories: [],
        categoryError: null,
        characterMap: null,
        characterMapLoading: false,
        rails: [],
        railsLoading: false,
        railsError: null,
        items: [],
        cursor: null,
        hasMore: true,
        total: 0,
        lastCached: false,
        isLoading: false,
        isLoadingMore: false,
        error: null,
        details: {},
        detailLoadingId: null,
        detailError: null,
      }));
    },

    setSearch: (value) => {
      if (get().filters.search === value) return;
      applyFilters({ search: value });
    },

    setSort: (value) => {
      if (get().filters.sort === value) return;
      applyFilters({ sort: value });
    },

    setCategory: (id) => {
      if (get().filters.categoryId === id) return;
      applyFilters({ categoryId: id });
    },

    setCharacter: (value) => {
      if (get().filters.character === value) return;
      applyFilters({ character: value });
    },

    setNsfw: (value) => {
      if (get().filters.nsfw === value) return;

      set((state) => ({ filters: { ...state.filters, nsfw: value } }));
      try {
        localStorage.setItem(NSFW_STORAGE_KEY, value);
      } catch {
        // A blocked localStorage only costs us the remembered preference.
      }

      // The mode is a privacy boundary, so drop the current rows and shelves
      // instead of leaving the previous mode's thumbnails on screen until the
      // new feed arrives.
      set({ items: [], cursor: null, hasMore: false, rails: [] });
      void fetchPage(false);
      // The storefront is its own trending feed; reload it under the new mode
      // so the hero and shelves never show excluded content.
      void get().loadRails(true);
    },

    setView: (view) => {
      if (get().view === view) return;
      set({ view });
      try {
        localStorage.setItem(VIEW_STORAGE_KEY, view);
      } catch {
        // A blocked localStorage only costs us the remembered preference.
      }
    },

    refresh: () => {
      void fetchPage(false);
      // The shelves are their own feed, so the header button refreshes them too.
      void get().loadRails(true);
    },

    loadMore: () => {
      const state = get();
      if (!state.hasMore || state.isLoading || state.isLoadingMore) return;
      void fetchPage(true);
    },

    loadCategories: async () => {
      if (get().categories.length > 0) return;

      try {
        const categories = await api.gamebanana.categories();
        set({ categories, categoryError: null });
      } catch (error) {
        set({ categoryError: toUserMessage(error) });
      }
    },

    loadCharacterMap: async (force = false) => {
      if (get().characterMapLoading) return;
      set({ characterMapLoading: true });

      try {
        const current = await api.gamebanana.characterMap();
        set({ characterMap: current });

        // A fresh mapping needs no network round trip; the sync command is
        // still the only place the file is refreshed, so the throttle lives
        // server-side too.
        if (!force && !current.stale) return;

        const synced = await api.gamebanana.syncCharacterMap(force);
        set({ characterMap: synced });

        // Browse rows and local mod detection both read the character map, so
        // a mapping that actually changed refreshes both.
        if (synced.updated) {
          void get().refresh();
          if (useModsStore.getState().result) {
            void useModsStore.getState().scan();
          }
        }
      } catch {
        // Browse still works from the last good mapping. The Settings
        // diagnostic reports a recorded sync failure; a status read failure
        // stays quiet rather than replacing the catalog with an error.
      } finally {
        set({ characterMapLoading: false });
      }
    },

    loadDetail: async (modId) => {
      if (get().details[modId]) return;

      set({ detailLoadingId: modId, detailError: null });

      try {
        const detail = await api.gamebanana.detail(modId);
        set((state) => ({
          details: { ...state.details, [detail.id]: detail },
          detailLoadingId: null,
        }));
      } catch (error) {
        set({ detailLoadingId: null, detailError: toUserMessage(error) });
      }
    },

    loadRails: async (force = false) => {
      const state = get();
      if (state.railsLoading && !force) return;
      if (state.rails.length > 0 && !force) return;

      // A forced reload (Refresh, or a content-mode change) supersedes any
      // in-flight one; the sequence check below drops the older response.
      const seq = ++railsSeq;
      const nsfw = state.filters.nsfw;
      set({ railsLoading: true, railsError: null });

      // Sorting, grouping and trimming are the backend's job; this only tracks
      // which response is still current.
      try {
        const shelves = await api.gamebanana.rails(nsfw);
        if (seq !== railsSeq) return;
        set({ rails: shelves, railsLoading: false, railsError: null });
      } catch (error) {
        if (seq !== railsSeq) return;
        set({
          rails: [],
          railsLoading: false,
          railsError: toUserMessage(error),
        });
      }
    },

    loadSpotlightDetail: async (modId) => {
      if (get().details[modId]) return;

      try {
        const detail = await api.gamebanana.detail(modId);
        set((state) => ({
          details: { ...state.details, [detail.id]: detail },
        }));
      } catch {
        // The summary alone still renders the hero; leave detailError alone.
      }
    },
  };
});
