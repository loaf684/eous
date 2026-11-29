/**
 * Categories that are targets rather than characters. They belong below every
 * character entry in the sidebar, in the fixed order `UI`, `Bangboo`, then
 * `Uncategorized` absolute last. Anything not listed here is a character and
 * sorts alphabetically first.
 *
 * GameBanana's root category for Bangboo is "Bangboo Skins"; the bare "Bangboo"
 * spelling is kept for character labels typed as an override.
 */
const TRAILING_CATEGORY_RANK: Record<string, number> = {
  UI: 1,
  "Bangboo Skins": 2,
  Bangboo: 2,
  Uncategorized: 3,
};

const CHARACTER_RANK = 0;

function rankOf(category: string): number {
  return Object.prototype.hasOwnProperty.call(
    TRAILING_CATEGORY_RANK,
    category,
  )
    ? TRAILING_CATEGORY_RANK[category]
    : CHARACTER_RANK;
}

export function compareModCategories(a: string, b: string): number {
  return rankOf(a) - rankOf(b) || a.localeCompare(b);
}