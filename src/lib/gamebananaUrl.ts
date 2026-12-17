const GB_MOD_URL_RE =
  /^(?:https?:\/\/)?(?:www\.|m\.)?gamebanana\.com\/mods\/(?:download\/)?(\d+)(?:[/?#].*)?$/i;

/**
 * Extract a numeric GameBanana mod ID from a pasted mod URL, e.g.:
 * - `https://gamebanana.com/mods/543210`
 * - `https://www.gamebanana.com/mods/download/543210#FileInfo_1`
 * - `gamebanana.com/mods/543210`
 */
export function parseGameBananaModUrl(raw: string): number | null {
  const trimmed = raw.trim();
  if (!trimmed || trimmed.length > 512) return null;
  const match = GB_MOD_URL_RE.exec(trimmed);
  if (!match) return null;
  const id = Number.parseInt(match[1], 10);
  return Number.isSafeInteger(id) && id > 0 ? id : null;
}
