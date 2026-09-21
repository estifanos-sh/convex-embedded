import { assertSameRuntimeIdentity, RuntimeIdentityMismatchError } from "../identity";
import { serializeError, type WorkerResponse } from "../protocol";
import { remoteConfigKey } from "../remote";
import type { Leader } from "./leader";
import type { BroadcastChannelLike, PeerMessage } from "./protocol";
import {
  AttachRejection,
  BrowserCoordinationContractId,
  PeerOp,
  RejectCode,
  workerChannelName,
} from "./protocol";
import { localRunnerKey } from "./state";

export interface FollowerHandle {
  channel: BroadcastChannelLike;
  runners: Set<string>;
  monitorStarted: boolean;
  workerId: string;
}

type Attach = Extract<PeerMessage, { op: typeof PeerOp.Attach }>;

/** The other tabs' workers attached to this leader, each reached over its own channel. */
export class Followers {
  private readonly handles = new Map<string, FollowerHandle>();

  constructor(private readonly leader: Leader) {}

  get(workerId: string): FollowerHandle | undefined {
    return this.handles.get(workerId);
  }

  attach(
    message: Attach,
    openChannel: (name: string) => BroadcastChannelLike,
    monitor: (follower: FollowerHandle) => void,
  ): void {
    const channel = openChannel(workerChannelName(message.scope, message.workerId));
    try {
      this.admit(message, channel, monitor);
    } catch (error) {
      channel.postMessage({
        code: error instanceof AttachRejection ? error.code : RejectCode.Internal,
        error: serializeError(error),
        leaderEpoch: this.leader.epoch,
        leaderFence: this.leader.fence,
        op: PeerOp.Rejected,
        coordinationId: BrowserCoordinationContractId,
      } satisfies PeerMessage);
      channel.close();
    }
    const follower = this.handles.get(message.workerId);
    follower?.channel.postMessage({
      leaderEpoch: this.leader.epoch,
      leaderFence: this.leader.fence,
      leaderId: this.leader.workerId,
      localConfigured: this.leader.runtime.runner.local.configured,
      op: PeerOp.Attached,
      coordinationId: BrowserCoordinationContractId,
    } satisfies PeerMessage);
    const runner = this.leader.runners.get(localRunnerKey(message.workerId, message.runnerId));
    if (runner) this.leader.snapshot(runner);
  }

  remove(workerId: string): void {
    const follower = this.handles.get(workerId);
    if (!follower) return;
    for (const id of Array.from(follower.runners)) {
      const runner = this.leader.runners.get(id);
      if (runner) this.leader.disconnect(runner);
    }
    follower.channel.close();
    this.handles.delete(workerId);
  }

  close(): void {
    for (const follower of this.handles.values()) follower.channel.close();
    this.handles.clear();
  }

  private admit(
    message: Attach,
    channel: BroadcastChannelLike,
    monitor: (follower: FollowerHandle) => void,
  ): void {
    const leader = this.leader;
    try {
      if (message.leaderFence !== leader.fence || message.leaderEpoch !== leader.epoch) {
        throw new AttachRejection(
          RejectCode.Internal,
          "ConvexEmbeddedClient attempted to attach through a stale browser leader term.",
        );
      }
      assertSameRuntimeIdentity(message.identity, leader.identity);
    } catch (error) {
      if (error instanceof RuntimeIdentityMismatchError) {
        throw new AttachRejection(RejectCode.DeploymentMismatch, error.message, error.name);
      }
      throw new AttachRejection(
        RejectCode.IdentityMismatch,
        error instanceof Error ? error.message : String(error),
      );
    }
    if (message.storagePath !== leader.storagePath) {
      throw new AttachRejection(
        RejectCode.StoragePathMismatch,
        "ConvexEmbeddedClient cannot attach to a runtime with a different storage path.",
      );
    }
    const remote = message.remote;
    if (remote !== undefined) {
      const key = remoteConfigKey(remote);
      if (leader.runtime.remote.key !== undefined && leader.runtime.remote.key !== key) {
        throw new AttachRejection(
          RejectCode.RemoteMismatch,
          "ConvexEmbeddedClient cannot attach to an existing browser runtime with a different remote configuration.",
        );
      }
      leader.runtime.remote.key ??= key;
    }
    const key = localRunnerKey(message.workerId, message.runnerId);
    const existingFollower = this.handles.get(message.workerId);
    const follower =
      existingFollower ??
      ({
        channel,
        runners: new Set(),
        monitorStarted: false,
        workerId: message.workerId,
      } satisfies FollowerHandle);
    if (existingFollower) {
      channel.close();
    } else {
      this.handles.set(message.workerId, follower);
    }
    const post = (response: WorkerResponse) =>
      follower.channel.postMessage({
        leaderEpoch: leader.epoch,
        leaderFence: leader.fence,
        op: PeerOp.Response,
        coordinationId: BrowserCoordinationContractId,
        response,
      } satisfies PeerMessage);
    follower.runners.add(key);
    const existing = leader.runners.get(key);
    if (existing) {
      existing.post = post;
      leader.configure(existing, remote !== undefined);
    } else {
      leader.runners.set(key, {
        activeMutations: 0,
        id: key,
        observed: false,
        post,
        remoteConfigured: remote !== undefined,
        watches: new Map(),
        workerId: message.workerId,
      });
    }
    if (!follower.monitorStarted) {
      follower.monitorStarted = true;
      monitor(follower);
    }
    if (remote !== undefined) leader.ensureRemote(remote, post);
  }
}
