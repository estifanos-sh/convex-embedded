import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { describe, expect, test, vi } from "vitest";

import { Opfs, type DirectoryHandle, type OpfsDebug } from "../../src/browser/opfs";
import { storageCheck, storageFault } from "../../src/browser/runtime";
import { EmbeddedError, StorageUnavailableError } from "../../src/lib/error";
import { settings } from "../testkit/merge/history";
import { forged } from "../testkit/value";

describe("OPFS ownership", () => {
  test("falls back only for unavailable storage, never live-owner contention", () => {
    expect(storageFault(new DOMException("denied", "SecurityError"))).toBe("unavailable");
    expect(storageFault(new DOMException("invalid context", "InvalidStateError"))).toBe(
      "unavailable",
    );
    expect(storageFault(new DOMException("transient storage failure", "UnknownError"))).toBe(
      "unavailable",
    );
    expect(storageFault(new DOMException("full", "QuotaExceededError"))).toBe("unavailable");
    expect(storageFault(new StorageUnavailableError("opfs-missing", "no OPFS"))).toBe(
      "unavailable",
    );
    // An application's error naming the same words is not the storage's.
    expect(
      storageFault(
        new Error("ConvexEmbeddedClient browser storage requires navigator.storage.getDirectory."),
      ),
    ).toBeUndefined();
    expect(storageFault(new EmbeddedError("EMBEDDED_STORE_INCOMPATIBLE", "other layout"))).toBe(
      "corrupt",
    );
    expect(storageFault(new Error("File is not a database"))).toBeUndefined();
    for (const check of ["opfs-missing", "opfs-refused", "sync-access-missing"] as const) {
      expect(storageCheck(new StorageUnavailableError(check, "no OPFS"))).toBe(check);
    }
    expect(storageCheck(new DOMException("denied", "SecurityError"))).toBe("SecurityError");
    expect(storageCheck({})).toBe("unknown");
    expect(
      storageFault(
        new Error(
          "ConvexEmbeddedClient browser storage could not acquire OPFS. Close other contexts.",
        ),
      ),
    ).toBeUndefined();
    expect(storageFault(new DOMException("locked", "NoModificationAllowedError"))).toBeUndefined();
  });

  test("fails closed when sync access handles are unsupported", async () => {
    const unsupported: DirectoryHandle = { getFileHandle: async () => forged({}) };
    const opfs = new Opfs(undefined, async () => unsupported);

    await expect(opfs.open("documents.db")).rejects.toThrow(
      expect.objectContaining({ code: "EMBEDDED_STORAGE" }),
    );
    expect(opfs.file("documents.db")).toBeUndefined();
  });

  test("closes a partially acquired file set when a later file fails", async () => {
    const database = accessHandle();
    const quota = new DOMException("Storage quota exhausted.", "QuotaExceededError");
    const opfs = directory({
      "documents.db": async () => database.handle,
      "documents.db-1": async () => {
        throw quota;
      },
    });

    await expect(opfs.database("documents.db", ["", "-1"])).rejects.toBe(quota);
    expect(database.closeCalls).toBe(1);
    expect(database.truncateCalls).toBe(0);
    expect(opfs.file("documents.db")).toBeUndefined();
  });

  test("opens each file of the store's set once and closes them together", async () => {
    const paths: string[] = [];
    const handles = [accessHandle(), accessHandle(), accessHandle()];
    let opens = 0;
    const opfs = new Opfs(undefined, async () => ({
      getFileHandle: async (path: string) => {
        paths.push(path);
        const handle = handles[opens % 3];
        if (handle === undefined) throw new Error("unreachable");
        opens += 1;
        return { createSyncAccessHandle: async () => handle.handle };
      },
    }));

    await opfs.database("documents.db", ["", "-1", "-2"]);
    await opfs.database("documents.db", ["", "-1", "-2"]);
    opfs.close();

    expect(paths).toEqual(["documents.db", "documents.db-1", "documents.db-2"]);
    expect(handles.map((entry) => entry.closeCalls)).toEqual([1, 1, 1]);
    expect(opfs.file("documents.db")).toBeUndefined();
  });

  test("acquires a store's files at once and numbers them in set order", async () => {
    const suffixes = ["", "-1", "-2", "-3"];
    const waiting: (() => void)[] = [];
    let inFlight = 0;
    let widest = 0;
    const opfs = new Opfs(undefined, async () => ({
      getFileHandle: async () => ({
        createSyncAccessHandle: async () => {
          inFlight += 1;
          widest = Math.max(widest, inFlight);
          await new Promise<void>((resolve) => waiting.push(resolve));
          inFlight -= 1;
          return accessHandle().handle;
        },
      }),
    }));

    const opened = opfs.database("documents.db", suffixes);
    while (inFlight > 0 || widest === 0) {
      await new Promise((resolve) => setTimeout(resolve, 0));
      for (const release of waiting.splice(0).reverse()) release();
    }
    await opened;

    expect(widest).toBe(suffixes.length);
    const encoder = new TextEncoder();
    const handles = suffixes.map((suffix) => {
      const bytes = encoder.encode(`documents.db${suffix}`);
      const get = opfs.imports({ buffer: bytes.buffer }).opfs_get_file as (
        ptr: number,
        len: number,
      ) => number;
      return get(0, bytes.length);
    });
    expect(handles).toEqual([1, 2, 3, 4]);
    opfs.close();
  });

  test("deletes browser files without opening sync access handles on the page", async () => {
    const removed: string[] = [];
    const opfs = new Opfs(undefined, async () => ({
      getFileHandle: async () => {
        throw new Error("page reset must not open a file handle");
      },
      removeEntry: async (path: string) => {
        removed.push(path);
      },
    }));
    await opfs.delete("documents.db");

    expect(removed).toEqual([
      "documents.db",
      "documents.db-wal",
      "documents.db-shm",
      ...Array.from({ length: 47 }, (_, at) => `documents.db-${at + 1}`),
    ]);
  });

  test.each([
    {
      attempts: 2,
      failures: 1,
      message: "Predecessor still owns the handle.",
      name: "retries a named exclusive-handle reclaim race",
      phases: ["opfs-acquire-retry", "opfs-acquire-reclaimed"],
      type: "NoModificationAllowedError",
    },
    {
      attempts: 3,
      failures: 2,
      message: "The operation failed for an unknown transient reason (e.g. out of memory).",
      name: "retries a generic transient storage error",
      phases: ["opfs-acquire-retry", "opfs-acquire-retry", "opfs-acquire-reclaimed"],
      type: "UnknownError",
    },
    {
      attempts: 2,
      failures: 1,
      message: "The object is in an invalid state.",
      name: "retries an access handle refused while the file is reclaimed",
      phases: ["opfs-acquire-retry", "opfs-acquire-reclaimed"],
      type: "InvalidStateError",
    },
  ])(
    "$name",
    async ({ attempts: expectedAttempts, failures, message, phases: expectedPhases, type }) => {
      const phases: string[] = [];
      const database = accessHandle();
      let attempts = 0;
      const opfs = directory(
        {
          "documents.db": async () => {
            attempts += 1;
            if (attempts <= failures) throw new DOMException(message, type);
            return database.handle;
          },
        },
        (phase, attributes) => phases.push(phase === "degraded" ? String(attributes?.kind) : phase),
      );

      await opfs.open("documents.db");

      expect(attempts).toBe(expectedAttempts);
      expect(phases).toEqual(expectedPhases);
      opfs.close();
      expect(database.closeCalls).toBe(1);
    },
  );

  test("retries a transient failure to reach the store file itself", async () => {
    const database = accessHandle();
    let lookups = 0;
    const opfs = new Opfs(undefined, async () => ({
      getFileHandle: async () => {
        lookups += 1;
        if (lookups === 1) {
          throw new DOMException(
            "The operation failed for an unknown transient reason (e.g. out of memory).",
            "UnknownError",
          );
        }
        return { createSyncAccessHandle: async () => database.handle };
      },
    }));

    await opfs.database("documents.db", [""]);

    expect(lookups).toBe(2);
    expect(opfs.file("documents.db")).toBe(database.handle);
    opfs.close();
  });

  /**
   * Law: an access handle another context holds, or one being reclaimed, is waited for until it
   * is granted, however many refusals and however long that takes: the holder letting go ends the
   * wait, and elapsed time never fails the open.
   */
  test("a refused access handle is waited for until it is granted, however long that takes", async () => {
    await hegel.testAsync(async (tc) => {
      const refusals = tc.draw(gs.integers({ minValue: 0, maxValue: 120 }));
      const type = tc.draw(
        gs.sampledFrom(["NoModificationAllowedError", "InvalidStateError", "UnknownError"]),
      );
      vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "performance"] });
      try {
        const database = accessHandle();
        let attempts = 0;
        const opfs = directory({
          "documents.db": async () => {
            attempts += 1;
            if (attempts <= refusals) throw new DOMException("held", type);
            return database.handle;
          },
        });
        let outcome: unknown = "pending";
        void opfs.open("documents.db").then(
          () => (outcome = "opened"),
          (error: unknown) => (outcome = error),
        );
        while (outcome === "pending") await vi.advanceTimersToNextTimerAsync();
        expect(outcome).toBe("opened");
        expect(attempts).toBe(refusals + 1);
        opfs.close();
      } finally {
        vi.useRealTimers();
      }
    }, settings(30));
  });

  test("does not retry a deterministic quota failure", async () => {
    let attempts = 0;
    const quota = new DOMException("Storage quota exhausted.", "QuotaExceededError");
    const opfs = directory({
      "documents.db": async () => {
        attempts += 1;
        throw quota;
      },
    });

    await expect(opfs.open("documents.db")).rejects.toBe(quota);
    // The second call is the compatibility fallback without the readwrite option, not a retry.
    expect(attempts).toBe(2);
  });

  test.each([
    { name: "short", result: 2 },
    { name: "failed", result: -1 },
  ])("reports a $name synchronous write without retrying it", async ({ result }) => {
    const writes: { bytes: number[]; offset: number }[] = [];
    const handle = accessHandle();
    const opfs = new Opfs(undefined, async () => ({
      getFileHandle: async () => ({
        createSyncAccessHandle: async () => ({
          ...handle.handle,
          write: (bytes: Uint8Array, { at }: { at: number }) => {
            writes.push({ bytes: [...bytes], offset: at });
            if (result < 0) throw new Error("OPFS write failed");
            return result;
          },
        }),
      }),
    }));
    await opfs.open("documents.db");
    const memory = { buffer: Uint8Array.from([7, 8, 9, 10]).buffer };
    const write = opfs.imports(memory).opfs_write as (
      handle: number,
      ptr: number,
      len: number,
      offset: number,
    ) => number;

    expect(write(1, 0, 4, 4096)).toBe(result);
    expect(writes).toEqual([{ bytes: [7, 8, 9, 10], offset: 4096 }]);
    opfs.close();
  });
});

function directory(
  files: Record<string, () => Promise<ReturnType<typeof accessHandle>["handle"]>>,
  debug?: OpfsDebug,
): Opfs {
  return new Opfs(debug, async () => ({
    getFileHandle: async (path: string) => ({
      createSyncAccessHandle: files[path] ?? (async () => accessHandle().handle),
    }),
  }));
}

function accessHandle() {
  let closeCalls = 0;
  let truncateCalls = 0;
  return {
    get closeCalls() {
      return closeCalls;
    },
    handle: {
      close: () => {
        closeCalls += 1;
      },
      flush: () => undefined,
      getSize: () => 0,
      read: () => 0,
      truncate: () => {
        truncateCalls += 1;
      },
      write: () => 0,
    },
    get truncateCalls() {
      return truncateCalls;
    },
  };
}
