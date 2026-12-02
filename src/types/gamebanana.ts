/** Types mirroring `src-tauri/src/api/model.rs`. */

/** Server-side orders. `likes`/`views`/`downloads` map to GameBanana's own
 *  `Generic_Most*` index sorts; search results always use relevance order. */
export type BrowseSort =
  | "newest"
  | "trending"
  | "updated"
  | "oldest"
  | "likes"
  | "views"
  | "downloads"
  | "name"
  | "name-desc";

/** Mature-content classification, derived server-side from GameBanana's
 *  `_sInitialVisibility` (`show` / `warn` / `hide`) and content ratings.
 *  `unknown` means the payload carried neither signal and is never treated as
 *  safe. */
export type NsfwLevel = "safe" | "nsfw" | "unknown";

/** Content filter. The three modes partition the catalogue: `all` keeps every
 *  mod (including unclassified ones), `sfw` only safe mods and `nsfw` only
 *  adult ones. */
export type NsfwFilter = "all" | "sfw" | "nsfw";

export interface BrowseParams {
  cursor?: number | null;
  search?: string | null;
  categoryId?: number | null;
  categoryName?: string | null;
  /** Matched against GameBanana's subcategory name (e.g. "Ellen Joe"). */
  character?: string | null;
  sort?: BrowseSort;
  nsfw?: NsfwFilter | null;
}

export interface ModSummary {
  id: number;
  name: string;
  author: string | null;
  category: string | null;
  subCategory: string | null;
  /** Canonical roster name for the subcategory, or the GameBanana name kept
   *  visible while the category is unmapped. */
  character: string | null;
  /** True when a character subcategory has no roster match yet. */
  characterUnmapped: boolean;
  likes: number;
  views: number;
  version: string | null;
  /** Unix seconds. */
  dateAdded: number;
  dateUpdated: number;
  thumbnailUrl: string | null;
  profileUrl: string;
  hasFiles: boolean;
  nsfw: NsfwLevel;
}

export interface BrowsePage {
  items: ModSummary[];
  /** Opaque cursor for the next request; null when the list is exhausted. */
  nextCursor: number | null;
  total: number;
  hasMore: boolean;
  cached: boolean;
  source: string;
}

export interface ModFile {
  id: number;
  name: string;
  size: number;
  date: number;
  version: string | null;
  description: string | null;
  downloadUrl: string;
}

export interface ModDetail {
  id: number;
  name: string;
  author: string | null;
  /** GameBanana returns this as plain text, not HTML. */
  description: string;
  category: string | null;
  subCategory: string | null;
  /** GameBanana's root category ("Character Skins", "UI", "Bangboo Skins"). */
  superCategory: string | null;
  version: string | null;
  likes: number;
  views: number;
  downloads: number;
  dateAdded: number;
  dateUpdated: number;
  profileUrl: string;
  thumbnailUrl: string | null;
  gallery: string[];
  files: ModFile[];
  obsolete: boolean;
  cached: boolean;
  nsfw: NsfwLevel;
}

export interface CategoryChip {
  id: number;
  name: string;
  count: number;
}

/** One GameBanana subcategory and the roster name it resolved to. */
export interface CategoryMapping {
  id: number;
  gameBananaName: string;
  character: string | null;
}

/** Snapshot of the persisted GameBanana -> roster mapping. */
export interface CharacterMapStatus {
  version: number;
  categoryId: number;
  /** `baseline` | `disk` | `network`. */
  source: string;
  /** Unix seconds of the last successful network sync; null for the baseline. */
  fetchedAt: number | null;
  stale: boolean;
  endpoint: string;
  subcategories: number;
  mapped: number;
  unmapped: number;
  /** Last refresh failure; the mapping itself is unchanged. */
  error: string | null;
  /** GameBanana names with no roster match yet, kept visible as their own
   *  category and marked unmapped. */
  unmappedNames: string[];
  /** True when the last refresh replaced the mapping. */
  updated: boolean;
}

export interface UpdateInfo {
  folderName: string;
  modId: number;
  name: string;
  installedFileId: number | null;
  latestFileId: number | null;
  installedVersion: string | null;
  latestVersion: string | null;
  latestFileDate: number | null;
  thumbnailUrl: string | null;
  hasUpdate: boolean;
  error: string | null;
}

export interface UpdateCheckResult {
  checked: number;
  updates: UpdateInfo[];
}

export type DownloadStage = "downloading" | "installing" | "done" | "failed";

export interface DownloadProgress {
  modId: number;
  name: string;
  stage: DownloadStage;
  percent: number;
  received: number;
  total: number;
  message: string;
}

export interface DownloadOutcome {
  modId: number;
  modName: string;
  fileId: number;
  fileName: string;
  installed: string[];
  warnings: string[];
  replacedFolder: string | null;
}
