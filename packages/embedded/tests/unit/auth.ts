import type { UserIdentity } from "convex/server";
import { makeFunctionReference } from "convex/server";
import { describe, expect, test } from "vitest";

import { EmbeddedAuthState } from "../../src/runtime/client";
import { FakeRunner } from "../testkit/fake/runner";
import { prebuiltClient } from "../testkit/runtime";
import {
  CURRENT_WIRE_CONTRACT_ID,
  EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
} from "../../src/contract/wire";
import type { Runner, RunOptions } from "../../src/runtime/runner";
import { Trace } from "../../src/runtime/trace";

const read = makeFunctionReference<"query", Record<string, never>, string>("auth:read");

describe("embedded auth partitions", () => {
  test("offline reopen hydrates the cached accepted identity before local execution", async () => {
    const accepted = identity("cached");
    let observedAuth: UserIdentity | null | undefined;
    const runner = fakeRunner({
      cachedRead: async () => ({ identity: accepted, identityKey: "cached-key" }),
      query: (options) => {
        observedAuth = options.auth;
        return "ready";
      },
    });
    const client = prebuiltClient({ runner });

    await expect(client.query(read, {})).resolves.toBe("ready");
    expect(observedAuth).toEqual(accepted);
    await client.close();
  });

  test("clearAuth switches storage before unauthenticated local execution", async () => {
    const switched = deferred<void>();
    const writes: string[] = [];
    const auth = new EmbeddedAuthState();
    auth.identity = identity("old");
    let observedAuth: UserIdentity | null | undefined;
    const runner = fakeRunner({
      query: (options) => {
        observedAuth = options.auth;
        return "ready";
      },
      write: async (identityKey) => {
        writes.push(identityKey);
        await switched.promise;
      },
    });
    const client = prebuiltClient({ runner }, { authState: auth });

    client.auth.clear();
    const result = client.query(read, {});
    await Promise.resolve();
    expect(observedAuth).toBeUndefined();

    switched.resolve(undefined);
    await expect(result).resolves.toBe("ready");
    expect(writes).toEqual([EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY]);
    expect(observedAuth).toBeNull();
    await client.close();
  });

  test("failed identity refresh retains the last server-accepted identity", async () => {
    const accepted = identity("accepted");
    const auth = new EmbeddedAuthState();
    auth.identity = accepted;
    let observedAuth: UserIdentity | null | undefined;
    const runner = fakeRunner({
      remoteRead: async () => {
        throw new Error("offline");
      },
      query: (options) => {
        observedAuth = options.auth;
        return "ready";
      },
    });
    const client = prebuiltClient({ runner }, { authState: auth });

    client.auth.set(async () => "token");
    await expect(client.query(read, {})).resolves.toBe("ready");
    expect(observedAuth).toEqual(accepted);
    await client.close();
  });

  test("accepted refresh changes auth only after the runtime changes partitions", async () => {
    const accepted = identity("next");
    const order: string[] = [];
    let observedAuth: UserIdentity | null | undefined;
    const runner = fakeRunner({
      remoteRead: async () => {
        order.push("partition");
        return {
          identity: accepted,
          identityKey: "next-key",
          contractId: CURRENT_WIRE_CONTRACT_ID,
        };
      },
      query: (options) => {
        order.push("query");
        observedAuth = options.auth;
        return "ready";
      },
    });
    const client = prebuiltClient({ runner });
    const changed = deferred<void>();

    client.auth.set(
      async () => "token",
      (authenticated) => {
        if (authenticated) changed.resolve(undefined);
      },
    );
    await changed.promise;
    await expect(client.query(read, {})).resolves.toBe("ready");
    expect(order).toEqual(["partition", "query"]);
    expect(observedAuth).toEqual(accepted);
    await client.close();
  });

  test("unauthenticated identity key equals crates/remote/src/config.rs", () => {
    expect(EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY).toBe("unauthenticated");
  });
});

function fakeRunner(options: {
  cachedRead?: Runner["identity"]["read"];
  remoteRead?: NonNullable<Runner["remote"]>["identity"]["read"];
  query?: (options: RunOptions) => unknown;
  write?: Runner["identity"]["write"];
}): Runner {
  return new FakeRunner({
    identity: {
      read: options.cachedRead ?? (async () => undefined),
      write: options.write ?? (async () => undefined),
    },
    local: { configured: false },
    route: async () => ({ execution: "local", placement: "replicated" }),
    query: async (_ref, _args, runOptions = {}) => options.query?.(runOptions),
    mutation: async () => undefined,
    action: async () => undefined,
    upload: async () => ({ storageId: "unused" }),
    invalidate: () => undefined,
    rerun: () => undefined,
    remote: {
      identity: { read: options.remoteRead ?? (async () => undefined) },
      scope: { write: async () => undefined },
    },
    trace: new Trace("test"),
    changes: { subscribe: () => () => undefined },
    watch: () => () => undefined,
  });
}

function identity(subject: string): UserIdentity {
  return {
    issuer: "https://issuer.example",
    subject,
    tokenIdentifier: `issuer|${subject}`,
  };
}

function deferred<T>() {
  let resolve!: (value: T | PromiseLike<T>) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((resolvePromise, rejectPromise) => {
    resolve = resolvePromise;
    reject = rejectPromise;
  });
  return { promise, reject, resolve };
}
