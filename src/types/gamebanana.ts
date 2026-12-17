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
  /** The category the subcategory resolves to: a roster display name, or
   *  GameBanana's own name for a category the roster does not name. */
  character: string | null;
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

/** The dashboard's single category shelf (mirrors
 *  `src-tauri/src/api/gamebanana.rs`). Grouping and trimming happen in Rust. */
export interface BrowseShelf {
  categoryId: number;
  label: string;
  items: ModSummary[];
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

export interface ModUpdateEntry {
  title: string | null;
  version: string | null;
  date: number;
  changes: string[];
  text: string | null;
}

export interface ModDetail {
  id: number;
  name: string;
  author: string | null;
  /** The raw `_sText` GameBanana sent; render `descriptionSegments` instead. */
  description: string;
  /** `description` parsed into safe text/link segments by the backend. */
  descriptionSegments: GameBananaSegment[];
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
  updates?: ModUpdateEntry[];
  obsolete: boolean;
  cached: boolean;
  nsfw: NsfwLevel;
}

export interface CategoryChip {
  id: number;
  name: string;
  count: number;
}

/**
 * One run of a parsed GameBanana description (mirrors
 * `src-tauri/src/api/description.rs`). The backend parses `_sText` once, so the
 * UI only renders these segments.
 */
export type GameBananaSegment =
  | { type: "text"; text: string }
  | { type: "link"; text: string; href: string };

/** One GameBanana subcategory and the category it resolved to. */
export interface CategoryMapping {
  id: number;
  gameBananaName: string;
  character: string;
  /** True when the roster does not name this category, so it keeps the
   *  GameBanana name. Diagnostic only. */
  auto: boolean;
  /** True when GameBanana files only categories under this one, so it is not a
   *  character itself (its children are). Diagnostic only. */
  container: boolean;
}

/** One character's portrait from the Zenless Zone Zero Wiki, for the sidebar. */
export interface CharacterIcon {
  character: string;
  /** Where the image comes from: the Zenless Zone Zero Wiki file for a Zenless
   *  character it resolved one for, GameBanana's own category image otherwise. */
  url: string;
  /** Downloaded copy served over the asset protocol, when the sync cached it. */
  path: string | null;
}

/** Snapshot of the persisted GameBanana -> roster mapping, for one game. */
export interface CharacterMapStatus {
  /** Importer id this mapping belongs to. */
  game: string;
  version: number;
  categoryId: number;
  /** `baseline` (Zenless) | `disk` | `network` | `empty` (never synced). */
  source: string;
  /** Unix seconds of the last successful network sync; null for the baseline. */
  fetchedAt: number | null;
  stale: boolean;
  endpoint: string;
  /** Character categories: every subcategory, minus the containers. */
  subcategories: number;
  /** Subcategories whose category name the bundled Zenless roster supplies. */
  roster: number;
  /** Subcategories the roster does not name. They are ordinary categories
   *  under GameBanana's own name; this is diagnostic only. */
  auto: number;
  /** Subcategories that only hold further categories, so they are not
   *  characters themselves. */
  containers: number;
  autoNames: string[];
  /** Every character category's name, in display order: what a character field
   *  offers for this game. */
  characters: string[];
  /** The icon of every character category that has one, keyed by the name it
   *  resolves to. Empty until a sync has carried icons. */
  icons: CharacterIcon[];
  /** How many character categories carry the Zenless Zone Zero Wiki's own
   *  portrait (the bundled roster icons come from the same wiki files). */
  wikiIcons: number;
  /** Last refresh failure; the mapping itself is unchanged. */
  error: string | null;
  /** True when the last refresh replaced the mapping. */
  updated: boolean;
}

export interface UpdateInfo {
  folderName: string;
  modId: number;
  name: string;
  installedFileId: number | null;
  latestFileId: number | null;
  latestFileName: string | null;
  latestFileSize: number | null;
  latestFileDescription: string | null;
  latestChangelog: string | null;
  installedVersion: string | null;
  latestVersion: string | null;
  latestFileDate: number | null;
  thumbnailUrl: string | null;
  files: ModFile[];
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
