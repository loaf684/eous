import { beforeEach, describe, expect, it, vi } from "vitest";

const { installMock, cancelInstallMock, scanMock } = vi.hoisted(() => ({
  installMock: vi.fn(),
  cancelInstallMock: vi.fn(),
  scanMock: vi.fn().mockResolvedValue(undefined),
}));

vi.mock("@/lib/api", () => ({
  api: {
    gamebanana: {
      install: installMock,
      cancelInstall: cancelInstallMock,
    },
  },
}));

vi.mock("@/store/mods", () => ({
  useModsStore: {
    getState: () => ({ scan: scanMock }),
  },
}));

vi.mock("@/store/characterFix", () => ({
  useCharacterFixStore: {
    getState: () => ({ offer: vi.fn() }),
  },
}));

import { useDownloadStore } from "@/store/download";

interface Deferred<T> {
  promise: Promise<T>;
  resolve: (value: T) => void;
  reject: (err: unknown) => void;
}

function deferred<T>(): Deferred<T> {
  let resolve!: (value: T) => void;
  let reject!: (err: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

describe("useDownloadStore queue", () => {
  beforeEach(() => {
    installMock.mockReset();
    cancelInstallMock.mockReset();
    scanMock.mockClear();
    useDownloadStore.setState({ jobs: {}, queue: [] });
  });

  it("caps concurrent installs at 2 and queues the 3rd until a slot opens", async () => {
    const d1 = deferred<unknown>();
    const d2 = deferred<unknown>();
    const d3 = deferred<unknown>();
    installMock
      .mockReturnValueOnce(d1.promise)
      .mockReturnValueOnce(d2.promise)
      .mockReturnValueOnce(d3.promise);

    const store = useDownloadStore.getState();
    const p1 = store.install({ modId: 101, name: "Mod One" });
    const p2 = store.install({ modId: 102, name: "Mod Two" });
    const p3 = store.install({ modId: 103, name: "Mod Three" });

    // Only 2 API installs started immediately; #103 waits in the queue.
    expect(installMock).toHaveBeenCalledTimes(2);
    const queuedItem = useDownloadStore
      .getState()
      .queue.find((item) => item.modId === 103);
    expect(queuedItem?.status).toBe("queued");

    // Duplicate enqueue of an active mod is ignored cleanly.
    expect(await store.install({ modId: 101, name: "Mod One" })).toBe(false);
    expect(installMock).toHaveBeenCalledTimes(2);

    // Finish #101 -> #103 starts automatically.
    d1.resolve({
      modId: 101,
      modName: "Mod One",
      fileId: 1,
      fileName: "one.zip",
      installed: ["ModOne"],
      warnings: [],
      replacedFolder: null,
    });
    expect(await p1).toBe(true);
    expect(installMock).toHaveBeenCalledTimes(3);
    expect(
      useDownloadStore.getState().queue.find((item) => item.modId === 103)?.status,
    ).toBe("downloading");

    d2.resolve({
      modId: 102,
      modName: "Mod Two",
      fileId: 2,
      fileName: "two.zip",
      installed: ["ModTwo"],
      warnings: [],
      replacedFolder: null,
    });
    d3.resolve({
      modId: 103,
      modName: "Mod Three",
      fileId: 3,
      fileName: "three.zip",
      installed: ["ModThree"],
      warnings: [],
      replacedFolder: null,
    });

    expect(await p2).toBe(true);
    expect(await p3).toBe(true);
    expect(Object.keys(useDownloadStore.getState().jobs)).toHaveLength(0);
    expect(useDownloadStore.getState().queue).toHaveLength(3);

    useDownloadStore.getState().clearFinished();
    expect(useDownloadStore.getState().queue).toHaveLength(0);
  });

  it("cancels a queued download immediately without calling cancelInstall IPC", async () => {
    const d1 = deferred<unknown>();
    const d2 = deferred<unknown>();
    installMock.mockReturnValueOnce(d1.promise).mockReturnValueOnce(d2.promise);

    const store = useDownloadStore.getState();
    const p1 = store.install({ modId: 201, name: "First" });
    const p2 = store.install({ modId: 202, name: "Second" });
    const p3 = store.install({ modId: 203, name: "Queued Third" });

    await store.cancel(203);
    expect(await p3).toBe(false);
    expect(cancelInstallMock).not.toHaveBeenCalled();

    const third = useDownloadStore
      .getState()
      .queue.find((item) => item.modId === 203);
    expect(third?.status).toBe("cancelled");

    // Dismiss removes settled items while preserving active ones.
    store.dismiss(203);
    store.dismiss(201);
    expect(useDownloadStore.getState().queue.map((item) => item.modId)).not.toContain(203);
    expect(useDownloadStore.getState().queue.map((item) => item.modId)).toContain(201);

    d1.resolve({
      modId: 201,
      modName: "First",
      fileId: 1,
      fileName: "a.zip",
      installed: ["First"],
      warnings: [],
      replacedFolder: null,
    });
    d2.resolve({
      modId: 202,
      modName: "Second",
      fileId: 2,
      fileName: "b.zip",
      installed: ["Second"],
      warnings: [],
      replacedFolder: null,
    });
    await Promise.all([p1, p2]);
  });
});
