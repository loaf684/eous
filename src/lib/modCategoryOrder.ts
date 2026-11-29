const CATEGORY_PRIORITY = new Map([
  ["Bangboo", 0],
  ["UI", 1],
  ["Uncategorized", 3],
]);

export function compareModCategories(a: string, b: string): number {
  const priorityDifference =
    (CATEGORY_PRIORITY.get(a) ?? 2) - (CATEGORY_PRIORITY.get(b) ?? 2);

  return priorityDifference || a.localeCompare(b);
}
