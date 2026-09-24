import { withRemote, workerPage } from "../testkit/runtime";
import { describe, expect, test } from "vitest";

import type { WorkerRemote } from "../../src/browser/remote";
import type { Worker } from "../../src/browser/runtime";
import type { ConnectionFrame } from "../../src/runtime/connection";
import type { Span } from "../../src/runtime/trace";
import type { RemoteTick } from "../../src/storage/types";
import { emptyRemoteTick } from "../testkit/fake/remote";
import { forged } from "../testkit/value";

function remoteTick(overrides: Partial<RemoteTick>): RemoteTick {
  return { ...emptyRemoteTick(), pullAttempted: 1, ...overrides };
}

function offlineWorker(
  record: { frames: ConnectionFrame[]; spans: Span[] },
  socket: WorkerRemote["socket"],
): Worker {
  return withRemote(
    {
      page: workerPage(record),
      runner: { local: { configured: false }, invalidate: () => undefined, rerun: () => undefined },
      store: { remote: {} },
    },
    { networkOnline: false, socket },
  );
}

function recorder(): { frames: ConnectionFrame[]; spans: Span[] } {
  return { frames: [], spans: [] };
}

describe("a browser remote status the network fence refuses", () => {
  /**
   * A status claim expires with the transport state it describes; the counters beside it record a
   * turn that already ran and stay true. Discarding both together is how a burst that settled
   * eight envelopes reads as one, so the refusal has to be narrowed to the claim.
   */
  test("still reports the counters that arrived with it", () => {
    const record = recorder();
    const state = offlineWorker(record, { kind: "open", socket: forged({}) });

    state.remote.observe(remoteTick({ pushAccepted: 8, rowsApplied: 41 }), 0);

    expect(record.frames).toEqual([{ replication: { status: "offline" } }]);
    expect(record.spans.filter((span) => span.end !== undefined)).toEqual([
      expect.objectContaining({
        attributes: expect.objectContaining({
          "push.accepted": 8,
          rows_applied: 41,
        }),
        name: "remote.tick",
      }),
    ]);
  });

  /**
   * `starting` is a claim about the transport too. A tick observed while the socket is down reads
   * as `starting` from the worker's own status function, which never consults the network hint, so
   * an offline device would report itself as reconnecting for the whole offline window and
   * `connectionState().replication` would never rest at `offline`.
   */
  test("reports a disconnected tick as offline rather than starting", () => {
    const record = recorder();
    const state = offlineWorker(record, { kind: "idle" });

    state.remote.observe(remoteTick({ rowsApplied: 1 }), 0);

    expect(record.frames).toEqual([{ replication: { status: "offline" } }]);
    expect(record.spans.at(-1)).toMatchObject({
      attributes: expect.objectContaining({ rows_applied: 1 }),
      name: "remote.tick",
    });
  });
});
