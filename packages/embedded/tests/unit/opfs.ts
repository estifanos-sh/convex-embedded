import { describe, expect, test } from "vitest";

import { Opfs, type DirectoryHandle } from "../../src/browser/opfs";
import { storageFault } from "../../src/browser/instance";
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
    expect(
      storageFault(
        new Error("ConvexEmbeddedClient browser storage requires navigator.storage.getDirectory."),
      ),
    ).toBe("unavailable");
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

    await expect(opfs.directory.open("documents.db")).rejects.toThrow(
      /requires OPFS createSyncAccessHandle support/,
    );
    expect(opfs.directory.file("documents.db")).toBeUndefined();
  });

  test("closes a partially acquired file set when WAL acquisition fails", async () => {
    const database = accessHandle();
    const quota = new DOMException("Storage quota exhausted.", "QuotaExceededError");
    const opfs = directory({
      "documents.db": async () => database.handle,
      "documents.db-wal": async () => {
        throw quota;
      },
    });

    await expect(opfs.directory.database("documents.db")).rejects.toBe(quota);
    expect(database.closeCalls).toBe(1);
    expect(database.truncateCalls).toBe(0);
    expect(opfs.directory.file("documents.db")).toBeUndefined();
  });

  test("opens the database, WAL, and shared-memory files once each and closes them together", async () => {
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

    await opfs.directory.database("documents.db");
    await opfs.directory.database("documents.db");
    opfs.close();

    expect(paths).toEqual(["documents.db", "documents.db-wal", "documents.db-shm"]);
    expect(handles.map((entry) => entry.closeCalls)).toEqual([1, 1, 1]);
    expect(opfs.directory.file("documents.db")).toBeUndefined();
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

    expect(removed).toEqual(["documents.db", "documents.db-wal", "documents.db-shm"]);
  });

  test.each([
    {
      attempts: 2,
      failures: 1,
      message: "Predecessor still owns the handle.",
      name: "retries a named exclusive-handle reclaim race",
      phases: ["worker:opfs:acquire:retry", "worker:opfs:acquire:reclaimed"],
      type: "NoModificationAllowedError",
    },
    {
      attempts: 3,
      failures: 2,
      message: "The operation failed for an unknown transient reason (e.g. out of memory).",
      name: "retries a generic transient storage error",
      phases: [
        "worker:opfs:acquire:retry",
        "worker:opfs:acquire:retry",
        "worker:opfs:acquire:reclaimed",
      ],
      type: "UnknownError",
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
        (phase) => phases.push(phase),
      );

      await opfs.directory.open("documents.db");

      expect(attempts).toBe(expectedAttempts);
      expect(phases).toEqual(expectedPhases);
      opfs.close();
      expect(database.closeCalls).toBe(1);
    },
  );

  test("does not retry a deterministic quota failure", async () => {
    let attempts = 0;
    const quota = new DOMException("Storage quota exhausted.", "QuotaExceededError");
    const opfs = directory({
      "documents.db": async () => {
        attempts += 1;
        throw quota;
      },
    });

    await expect(opfs.directory.open("documents.db")).rejects.toBe(quota);
    // The second call is the compatibility fallback without the readwrite option, not a retry.
    expect(attempts).toBe(2);
  });
});

function directory(
  files: Record<string, () => Promise<ReturnType<typeof accessHandle>["handle"]>>,
  debug?: (phase: string) => void,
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
