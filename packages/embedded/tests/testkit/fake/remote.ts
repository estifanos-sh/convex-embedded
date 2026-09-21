import type {
  RemoteDocPushWire,
  RemoteIdentity,
  RemoteScope,
  RemoteStartOptions,
  RemoteSurface,
  RemoteTick,
} from "../../../src/storage/types";

/** A tick that moved nothing: every counter zero and no change in any lane. */
export function emptyRemoteTick(): RemoteTick {
  return {
    changedResults: [],
    changedTables: [],
    pullAttempted: 0,
    pullChangesApplied: 0,
    pullDiagnostics: 0,
    pullSnapshots: 0,
    pushAccepted: 0,
    pushAttempted: 0,
    pushConflicts: 0,
    pushFailed: 0,
    pushRebases: 0,
    pushed: 0,
    received: 0,
    reconnected: false,
    retainedRevisions: [],
    settlements: [],
    rowsApplied: 0,
    sent: 0,
    storeJobs: 0,
    storeWaitMs: 0,
    turnMs: 0,
    pushHostedMsMax: 0,
    receiveMs: 0,
    settleMs: 0,
    dispatchMs: 0,
    planMs: 0,
    pageWriteMs: 0,
    hostedWaitMs: 0,
  };
}

/** A remote surface that starts, closes, and settles silently; pulls answer the queued ticks. */
export class FakeRemote implements RemoteSurface {
  readonly doc: RemoteSurface["doc"];
  readonly scope: RemoteSurface["scope"];
  start: RemoteSurface["start"];
  close: RemoteSurface["close"];
  pull: RemoteSurface["pull"];
  identity: RemoteSurface["identity"];

  constructor(drawn: Partial<RemoteSurface> = {}, ticks: RemoteTick[] = []) {
    this.start = drawn.start ?? (async (_options: RemoteStartOptions) => undefined);
    this.close = drawn.close ?? (async () => undefined);
    this.pull = drawn.pull ?? (async () => ticks.shift() ?? emptyRemoteTick());
    this.identity =
      drawn.identity ??
      (async (): Promise<RemoteIdentity> => ({ identity: null, contractId: "test" }));
    this.doc = drawn.doc ?? {
      push: async (): Promise<RemoteDocPushWire> => ({ state: "settled", tick: emptyRemoteTick() }),
    };
    this.scope = drawn.scope ?? { write: async (_scope: RemoteScope) => undefined };
  }
}
