import { describe, expect, test } from "vitest";

import {
  OpfsDirectory,
  registerTursoFiles,
  resetBrowserTursoFiles,
  resetTursoFiles,
} from "../../src/browser/opfs";
import { isUnavailableOpfsError } from "../../src/browser/runtime";

describe("OPFS ownership", () => {
  test("falls back only for unavailable storage, never live-owner contention", () => {
    expect(isUnavailableOpfsError(new DOMException("denied", "SecurityError"))).toBe(true);
    expect(isUnavailableOpfsError(new DOMException("invalid context", "InvalidStateError"))).toBe(
      true,
    );
    expect(
      isUnavailableOpfsError(new DOMException("transient storage failure", "UnknownError")),
    ).toBe(true);
    expect(isUnavailableOpfsError(new DOMException("full", "QuotaExceededError"))).toBe(true);
    expect(
      isUnavailableOpfsError(
        new Error("ConvexEmbeddedClient browser storage requires navigator.storage.getDirectory."),
      ),
    ).toBe(true);
    expect(
      isUnavailableOpfsError(
        new Error(
          "ConvexEmbeddedClient browser storage could not acquire OPFS. Close other contexts.",
        ),
      ),
    ).toBe(false);
    expect(isUnavailableOpfsError(new DOMException("locked", "NoModificationAllowedError"))).toBe(
      false,
    );
  });

  test("fails closed when sync access handles are unsupported", async () => {
    const opfs = new OpfsDirectory(undefined, async () => ({
      getFileHandle: async () => ({}) as never,
    }));

    await expect(opfs.registerFile("documents.db")).rejects.toThrow(
      /requires OPFS createSyncAccessHandle support/,
    );
    expect(opfs.getFileHandle("documents.db")).toBeNull();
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

    await expect(registerTursoFiles(opfs, "documents.db")).rejects.toBe(quota);
    expect(database.closeCalls).toBe(1);
    expect(database.truncateCalls).toBe(0);
    expect(opfs.getFileHandle("documents.db")).toBeNull();
  });

  test("resets only the database, WAL, and shared-memory files after closing prior handles", async () => {
    const paths: string[] = [];
    const original = [accessHandle(), accessHandle(), accessHandle()];
    const fresh = [accessHandle(), accessHandle(), accessHandle()];
    let opens = 0;
    const opfs = new OpfsDirectory(undefined, async () => ({
      getFileHandle: async (path) => {
        paths.push(path);
        const handle = (opens < 3 ? original : fresh)[opens % 3]!;
        opens += 1;
        return { createSyncAccessHandle: async () => handle.handle };
      },
    }));

    await registerTursoFiles(opfs, "documents.db");
    await resetTursoFiles(opfs, "documents.db");

    expect(paths).toEqual([
      "documents.db",
      "documents.db-wal",
      "documents.db-shm",
      "documents.db",
      "documents.db-wal",
      "documents.db-shm",
    ]);
    expect(original.map((entry) => entry.closeCalls)).toEqual([1, 1, 1]);
    expect(fresh.map((entry) => entry.truncateCalls)).toEqual([1, 1, 1]);
  });

  test("resets browser files without opening sync access handles on the page", async () => {
    const removed: string[] = [];
    await resetBrowserTursoFiles("documents.db", async () => ({
      getFileHandle: async () => {
        throw new Error("page reset must not open a file handle");
      },
      removeEntry: async (path) => {
        removed.push(path);
      },
    }));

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

      await opfs.registerFile("documents.db");

      expect(attempts).toBe(expectedAttempts);
      expect(phases).toEqual(expectedPhases);
      opfs.closeAll();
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

    await expect(opfs.registerFile("documents.db")).rejects.toBe(quota);
    // The second call is the compatibility fallback without the readwrite option, not a retry.
    expect(attempts).toBe(2);
  });
});

function directory(
  files: Record<string, () => Promise<ReturnType<typeof accessHandle>["handle"]>>,
  debug?: (phase: string) => void,
): OpfsDirectory {
  return new OpfsDirectory(debug, async () => ({
    getFileHandle: async (path) => ({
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
