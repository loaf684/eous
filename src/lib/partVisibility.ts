/**
 * Remembered per-part visibility in the 3D preview.
 *
 * Hiding a part is a viewing choice, not a mod setting: it lives in the browser
 * (like the dismissed-update flag) rather than in the app's config store, and it
 * outlives closing the mod's detail panel. The selection is keyed by the mod
 * folder with the `DISABLED_` prefix dropped, the same way the in-game toggle
 * store keys it, so disabling and re-enabling a mod keeps both.
 */

const STORAGE_KEY = "zzmm.hiddenParts";
/** Mods whose selection is remembered; oldest entries fall off the end. */
const MAX_REMEMBERED_MODS = 200;

interface RememberedParts {
  folder: string;
  names: string[];
}

function readAll(): RememberedParts[] {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return [];
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];

    return parsed.flatMap((entry) => {
      if (typeof entry !== "object" || entry === null) return [];
      const { folder, names } = entry as Partial<RememberedParts>;
      if (typeof folder !== "string" || !Array.isArray(names)) return [];
      return [{ folder, names: names.filter((name) => typeof name === "string") }];
    });
  } catch {
    // A blocked or corrupt store only costs the memory, never the preview.
    return [];
  }
}

function write(all: RememberedParts[]): void {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(all.slice(-MAX_REMEMBERED_MODS)));
  } catch {
    // Ignore: the selection then simply does not survive the session.
  }
}

/** Part names the user hid for this mod, empty when nothing is remembered. */
export function readHiddenParts(folderName: string): string[] {
  // `zzmm.hiddenParts` files a selection under the folder without the
  // `DISABLED_` prefix: disabling and re-enabling a mod keeps it.
  const folder = folderName.replace(/^DISABLED_/i, "");
  return readAll().find((entry) => entry.folder === folder)?.names ?? [];
}

/** Remember (or clear) one mod's hidden parts, most recent last. */
export function writeHiddenParts(folderName: string, names: string[]): void {
  const folder = folderName.replace(/^DISABLED_/i, "");
  const rest = readAll().filter((entry) => entry.folder !== folder);
  write(names.length > 0 ? [...rest, { folder, names }] : rest);
}
