import { EmbeddedClosedError, EmbeddedInvariantError } from "../lib/error";
import {
  CallBinding,
  HostCalls,
  type NativeClock,
  type NativeRemote,
  type RemoteOptions,
  type Scope,
  type Transport,
} from "../storage/call";
import type { Host } from "../storage/host";
import { Writer } from "../lib/writer";
import type { NativeReply, NativeStoreObject } from "./runtime";

/** The mobile bridge as a call transport: one encoded call in, its encoded reply out. */
class ExpoTransport implements Transport {
  private closed = false;

  constructor(private readonly native: NativeStoreObject) {}

  call(request: Uint8Array, tail?: Uint8Array): Promise<Uint8Array> {
    this.open();
    return this.native.call(Writer.join(request, tail)).then(reply);
  }

  callSync(request: Uint8Array, tail?: Uint8Array): Uint8Array {
    this.open();
    return reply(this.native.callSync(Writer.join(request, tail)));
  }

  async close(): Promise<void> {
    if (this.closed) return;
    this.closed = true;
    try {
      await this.native.close();
    } finally {
      this.native.release();
    }
  }

  open(): void {
    if (this.closed) throw new EmbeddedClosedError("Convex Embedded Expo store is closed.");
  }
}

/**
 * The call table over the mobile bridge. The bridge cannot call its host, so the remote receiver
 * polls for the host's calls while the client runs and answers each through `remote.answer`; the
 * clock reads the module's own synchronous export, and the store thread runs maintenance between
 * its jobs, so the runtime never steps it.
 */
export class ExpoBinding extends CallBinding {
  private readonly bridge: ExpoTransport;
  private readonly remoteReceiver: ExpoRemote;

  constructor(
    private readonly native: NativeStoreObject,
    host: Host,
  ) {
    const transport = new ExpoTransport(native);
    super(transport);
    this.bridge = transport;
    this.remoteReceiver = new ExpoRemote(super.remote(), new HostCalls(host));
  }

  override async close(): Promise<void> {
    await this.remoteReceiver.close();
    await super.close();
  }

  override clock(): NativeClock {
    const calls = super.clock();
    return {
      read: () => {
        this.bridge.open();
        return this.native.clockRead();
      },
      commitRead: () => calls.commitRead(),
    };
  }

  override remote(): NativeRemote {
    return this.remoteReceiver;
  }
}

/** The remote receiver over the bridge: the actor runs natively, and this side polls its calls. */
class ExpoRemote implements NativeRemote {
  private active = false;
  private generation = 0;
  private poll: Promise<void> | undefined;
  private pollError: unknown;

  constructor(
    private readonly inner: NativeRemote,
    private readonly calls: HostCalls,
  ) {}

  async start(options: RemoteOptions): Promise<void> {
    if (this.active)
      throw new EmbeddedInvariantError("Convex Embedded Expo remote is already started.");
    await this.inner.start(options);
    this.pollError = undefined;
    this.active = true;
    this.poll = this.run(++this.generation);
  }

  // The client answers its host's calls until it has closed: closing sends and waits on the socket.
  async close(): Promise<void> {
    if (!this.active) return;
    try {
      await this.inner.close();
    } finally {
      this.active = false;
      await this.poll;
      this.poll = undefined;
      this.pollError = undefined;
    }
  }

  pull(localProgress: boolean) {
    this.failed();
    return this.inner.pull(localProgress);
  }

  identity() {
    this.failed();
    return this.inner.identity();
  }

  scopeWrite(scope: Scope) {
    this.failed();
    return this.inner.scopeWrite(scope);
  }

  next() {
    return this.inner.next();
  }

  answer(id: number, reply: Uint8Array) {
    return this.inner.answer(id, reply);
  }

  /** The module's own socket hands each frame to the client natively, never through here. */
  frame(): Promise<boolean> {
    return Promise.reject(
      new EmbeddedInvariantError("a frame reached the Expo bridge, whose socket is native"),
    );
  }

  closed(reason: string) {
    return this.inner.closed(reason);
  }

  wake() {
    return this.inner.wake();
  }

  private failed(): void {
    if (this.pollError) throw this.pollError;
  }

  private async run(generation: number): Promise<void> {
    const live = () => this.active && generation === this.generation;
    while (live()) {
      try {
        const requests = await this.inner.next();
        if (requests.length === 0) return;
        for (const request of requests) {
          if (!live()) return;
          const id = request.id;
          void this.calls
            .answer(request.call)
            .then((reply) => (live() ? this.inner.answer(id, reply) : undefined))
            .catch((error: unknown) => {
              if (this.active) this.pollError = error;
            });
        }
      } catch (error) {
        if (this.active) this.pollError = error;
        return;
      }
    }
  }
}

function reply(bytes: NativeReply): Uint8Array {
  return bytes instanceof ArrayBuffer ? new Uint8Array(bytes) : bytes;
}
