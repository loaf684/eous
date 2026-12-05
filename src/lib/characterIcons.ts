import { convertFileSrc } from "@tauri-apps/api/core";

// Character portraits are the "Agent … Circle Icon" files from the Zenless
// Zone Zero Wiki (https://zenless-zone-zero.fandom.com). They are bundled so
// the sidebar works offline; unknown or custom names fall back to an initial.

const FILES = import.meta.glob("../assets/characters/*.webp", {
  eager: true,
  query: "?url",
  import: "default",
}) as Record<string, string>;

const ICONS = new Map<string, string>();
for (const [path, url] of Object.entries(FILES)) {
  const slug = path.slice(path.lastIndexOf("/") + 1, path.lastIndexOf("."));
  ICONS.set(slug, url);
}

/** Alternate spellings and short forms that the roster can produce. */
const ALIASES: Record<string, string> = {
  "alexandrina-sebastiane": "rina",
  "anby-s0": "soldier-0-anby",
  "s0-anby": "soldier-0-anby",
  "soldier-0": "soldier-0-anby",
  s11: "soldier-11",
  ellen: "ellen-joe",
  zhuyuan: "zhu-yuan",
  nicole: "nicole-demara",
  anby: "anby-demara",
  billy: "billy-kid",
  corin: "corin-wickes",
  caesar: "caesar-king",
  burnice: "burnice-white",
  jane: "jane-doe",
  seth: "seth-lowell",
  grace: "grace-howard",
  lycaon: "von-lycaon",
  koleda: "koleda-belobog",
  ben: "ben-bigger",
  anton: "anton-ivanov",
  astra: "astra-yao",
  evelyn: "evelyn-chevalier",
  miyabi: "hoshimi-miyabi",
  harumasa: "asaba-harumasa",
  yanagi: "tsukishiro-yanagi",
  vivian: "vivian-banshee",
  hugo: "hugo-vlad",
  "yi-xuan": "yixuan",
  jufufu: "ju-fufu",
  alice: "alice-thymefield",
  pulchra: "pulchra-fellini",
  "orphie-magnusson": "orphie-magus",
  "orphie-magnusson-magus": "orphie-magus",
  "lucia-elowen": "lucia",
  "yidhari-murphy": "yidhari",
  "komano-manato": "manato",
  "pan-yinhu": "pan-yinhu",
  piper: "piper-wheel",
  "luciana-de-montefio": "lucy",
  "nekomiya-mana": "nekomata",
  "ukinami-yuzuha": "yuzuha",
  cissia: "cissia",
  "claret-flint": "claret",
  "nangong-yu": "nangong",
  "norma-hollowell": "norma",
  "phoenix-reffaella": "phoenix",
  "remielle-dan": "remielle",
  "roxy-ifrita-pryce": "roxi",
  roxy: "roxi",
  "sigrid-de-lazur": "sigrid",
  "velina-airgid": "velina",
  yeshunguang: "ye-shunguang",
  panyinhu: "pan-yinhu",
  // Canonical display names whose bundled file keeps the character's short
  // name; the roster now always produces the full name.
  "starlight-billy": "billy-kid",
  "yanagi-tsukishiro": "tsukishiro-yanagi",
  "yuzuha-ukinami": "yuzuha",
};

function normalize(value: string): string {
  return value
    .normalize("NFKD")
    .replace(/[\u0300-\u036f]/g, "")
    .toLowerCase()
    .replace(/['’`]/g, "")
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "");
}

/** Bundled circle icon for a character name, or null when none is known. */
export function characterIcon(character: string): string | null {
  const key = normalize(character);
  return ICONS.get(ALIASES[key] ?? key) ?? null;
}

/**
 * The Zenless Zone Zero Wiki's portrait for a character the bundled set does not
 * have, from the classification map the app syncs daily (`Agent <Name> Circle
 * Icon.png`, the same files the bundled icons were generated from). The bundled
 * icon wins when there is one, so a character the app ships keeps its offline
 * image; a character added upstream gets the same round icon without waiting
 * for a release.
 */
export function characterIconFrom(
  icons:
    | ReadonlyArray<{ character: string; url: string; path?: string | null }>
    | null
    | undefined,
  character: string,
): string | null {
  if (!icons || icons.length === 0) return null;
  const key = normalize(character);
  if (!key) return null;

  const match = icons.find((icon) => normalize(icon.character) === key);
  if (!match) return null;
  // The synced copy is local: the wiki's CDN answers a browser request with an
  // error, so the app downloads the file and the asset protocol serves it.
  return match.path ? convertFileSrc(match.path) : match.url;
}
