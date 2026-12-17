import { describe, expect, it } from "vitest";

import { parseGameBananaModUrl } from "@/lib/gamebananaUrl";

describe("parseGameBananaModUrl", () => {
  it("extracts numeric mod IDs from canonical, www, mobile, and download URLs", () => {
    expect(parseGameBananaModUrl("https://gamebanana.com/mods/543210")).toBe(543210);
    expect(parseGameBananaModUrl("http://www.gamebanana.com/mods/12345/")).toBe(12345);
    expect(
      parseGameBananaModUrl("https://m.gamebanana.com/mods/download/987654#FileInfo_1"),
    ).toBe(987654);
    expect(
      parseGameBananaModUrl("  gamebanana.com/mods/42?utm_source=discord  "),
    ).toBe(42);
    expect(
      parseGameBananaModUrl("https://GAMEBANANA.COM/MODS/777777#Comments"),
    ).toBe(777777);
  });

  it("rejects non-mod URLs, other hosts, plain numbers, and empty text", () => {
    expect(parseGameBananaModUrl("")).toBeNull();
    expect(parseGameBananaModUrl("543210")).toBeNull();
    expect(parseGameBananaModUrl("https://gamebanana.com/games/19567")).toBeNull();
    expect(parseGameBananaModUrl("https://gamebanana.com/mods/abc")).toBeNull();
    expect(parseGameBananaModUrl("https://gamebanana.com/mods/0")).toBeNull();
    expect(parseGameBananaModUrl("https://evil-gamebanana.com/mods/12345")).toBeNull();
    expect(parseGameBananaModUrl("https://example.com/?url=https://gamebanana.com/mods/12345")).toBeNull();
    expect(parseGameBananaModUrl("Ellen Joe skin")).toBeNull();
  });
});
