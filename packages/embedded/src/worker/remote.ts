import { UploadToken } from "../client/upload-token";
import { gather, type Inbound, type Outbound, type Transfer } from "../storage/transfer";
import type { Line } from "../storage/socket";
import type { ConnectionFrame } from "../client/connection";
import { EmbeddedError } from "../lib/error";
import type { RemoteTransportHost, RemoteTransportIngress } from "../storage/types";
import type { RemoteInit, WorkerFrame } from "./protocol";
import type { PrimedDialer } from "./dialer";
import type { Primed, Worker } from "./runtime";
import type { Derived } from "../../../../docs/spec/sync/status.yaml";
import type { Dialed, Relayed, Uploaded } from "../../../../docs/spec/runtime/client.yaml";
import type { Term } from "../../../../docs/spec/runtime/tabs.yaml";

/** {@link Dialed} */

/** {@link Dialed} */
export type RemoteSocketState =
  | { kind: "idle" }
  | { kind: "dialed"; id: number; attempt: Attempt; opened: boolean }
  | { kind: "connect"; id: number; socket: Line; attempt: Attempt }
  | { kind: "open"; id: number; socket: Line; attempt: Attempt };

interface Attempt {
  readonly resolve: () => void;
  readonly reject: (error: Error) => void;
}

/** {@link Dialed} {@link Derived} */
export class WorkerRemote {
  socket: RemoteSocketState = { kind: "idle" };
  /** {@link Relayed} */
  frame?: WorkerFrame;
  private key?: string;
  /** {@link Dialed} */
  private readonly downloads = new Map<number, AbortController>();

  private readonly dialer: PrimedDialer;
  private readonly transfer: Transfer;
  private readonly ingress: RemoteTransportIngress;

  constructor(
    private readonly host: Worker,
    { dialer, transfer }: Primed,
  ) {
    this.dialer = dialer;
    this.transfer = transfer;
    this.ingress = host.store.remoteIngress;
    host.runner.connection?.subscribe((frame) => this.relay(frame));
  }

  /** {@link Dialed} */
  adopt(init: RemoteInit): boolean {
    const key = JSON.stringify({
      moduleGraphHash: init.moduleGraphHash,
      contractId: init.contractId,
      schemaHash: init.schemaHash,
      url: init.url,
    });
    if (this.key !== undefined && this.key !== key) return false;
    this.key = key;
    return true;
  }

  /** {@link Dialed} */
  async ensure(init: RemoteInit): Promise<void> {
    if (!this.adopt(init)) {
      throw new EmbeddedError(
        "EMBEDDED_RUNTIME",
        "ConvexEmbeddedClient cannot attach to an existing runtime with a different remote configuration.",
      );
    }
    if (this.host.closed) return;
    await this.host.store.remote.start({
      authRefreshTokenLeewaySeconds: init.authRefreshTokenLeewaySeconds,
      convexClientHeader: init.convexClientHeader,
      moduleGraphHash: init.moduleGraphHash,
      contractId: init.contractId,
      schemaHash: init.schemaHash,
      transport: this.transport,
      url: init.url,
    });
  }

  /** {@link Dialed} */
  async close(closeRemote = true): Promise<void> {
    this.key = undefined;
    if (closeRemote) await this.host.store.remote.close().catch(() => undefined);
    this.drop(new EmbeddedError("EMBEDDED_REPLICATION", "websocket closed during connect"));
    this.dialer.close();
  }

  /** {@link Dialed} */
  readonly network = {
    write: (online: boolean): void => {
      void this.host.store.remote.network(online).catch(() => undefined);
    },
  };

  /** {@link Relayed} {@link Term} */
  private relay(frame: ConnectionFrame): void {
    const { host } = this;
    const fenced: WorkerFrame = {
      ...frame,
      ...(host.term === undefined ? {} : { fence: host.term }),
    };
    if (frame.replication !== undefined) this.frame = fenced;
    host.page?.frame(fenced);
  }

  /** {@link Dialed} */
  readonly transport: RemoteTransportHost = {
    close: async ({ socket }): Promise<void> => {
      if (this.current !== socket) return;
      this.drop(new EmbeddedError("EMBEDDED_REPLICATION", "websocket closed during connect"));
    },
    connect: ({ socket, url, convexClientHeader }): Promise<void> =>
      this.connect(socket, url, convexClientHeader),
    send: async ({ socket, message }): Promise<void> => {
      if (this.socket.kind !== "open" || this.socket.id !== socket)
        throw new EmbeddedError("EMBEDDED_REPLICATION", "websocket is not connected");
      this.socket.socket.send(message);
    },
    upload: (args) => this.upload(args),
    download: (args) => this.download(args),
    cancel: ({ op }) =>
      this.downloads.get(op)?.abort(new EmbeddedError("EMBEDDED_REPLICATION", "download canceled")),
  };

  /** {@link Dialed} */
  private get current(): number | undefined {
    return this.socket.kind === "idle" ? undefined : this.socket.id;
  }

  /** {@link Dialed} */
  private async connect(id: number, url: string, convexClientHeader: string): Promise<void> {
    this.drop(new EmbeddedError("EMBEDDED_REPLICATION", "websocket connect superseded"));
    return new Promise<void>((resolve, reject) => {
      const attempt: Attempt = { resolve, reject };
      const live = () => this.socket.kind !== "idle" && this.socket.attempt === attempt;
      const ended = (unread: string): void => {
        this.drop(new EmbeddedError("EMBEDDED_CLOSED", unread), 1000, unread);
        this.ingress.closed(id, unread);
      };
      this.socket = { kind: "dialed", id, attempt, opened: false };
      const socket = this.dialer.dial(
        id,
        url,
        { "Convex-Client": convexClientHeader },
        {
          open: () => {
            const { socket: state } = this;
            if (!live()) return;
            if (state.kind === "dialed") this.socket = { ...state, opened: true };
            else if (state.kind === "connect") {
              this.socket = { kind: "open", id, socket: state.socket, attempt };
              resolve();
            }
          },
          gone: (reason, code) => {
            if (!live()) return;
            this.gone(attempt, new EmbeddedError("EMBEDDED_REPLICATION", reason));
            this.ingress.closed(id, reason, code);
          },
          message: async (text) => {
            if (!live()) return;
            const unread = await this.ingress.frame(id, text);
            if (unread !== undefined && live()) ended(unread);
          },
        },
      );
      const { socket: state } = this;
      if (state.kind !== "dialed" || state.attempt !== attempt) return this.discard(socket);
      if (!state.opened) {
        this.socket = { kind: "connect", id, socket, attempt };
        return;
      }
      this.socket = { kind: "open", id, socket, attempt };
      resolve();
    });
  }

  /** {@link Dialed} */
  private gone(attempt: Attempt, error: Error): void {
    const previous = this.socket;
    if (previous.kind === "idle" || previous.attempt !== attempt) return;
    this.socket = { kind: "idle" };
    if (previous.kind !== "open") attempt.reject(error);
  }

  // docs/spec/runtime/client.yaml, Dialed
  private drop(error: Error, code?: number, reason?: string): void {
    const previous = this.socket;
    if (previous.kind === "idle") return;
    this.gone(previous.attempt, error);
    if (previous.kind !== "dialed") this.discard(previous.socket, code, reason);
  }

  /** {@link Dialed} */
  private discard(socket: Line, code?: number, reason?: string): void {
    try {
      socket.close(code, reason);
    } catch {}
  }

  /** {@link Uploaded} {@link Dialed} */
  private async upload(upload: Outbound): Promise<{ status: number; body: string }> {
    const { transfer } = this.host.store;
    if (UploadToken.decode(upload.uploadUrl) !== undefined) {
      const stored = await this.host.runner.upload(
        upload.uploadUrl,
        await gather(transfer, upload),
      );
      return { status: 200, body: JSON.stringify(stored) };
    }
    return await this.transfer.upload(transfer, upload);
  }

  private async download(download: Inbound): Promise<number> {
    const abort = new AbortController();
    this.downloads.set(download.op, abort);
    try {
      return await this.transfer.download(this.host.store.transfer, download, abort.signal);
    } finally {
      this.downloads.delete(download.op);
    }
  }
}
