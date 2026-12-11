import type { Invite } from "./invite";
import type { UserIdentity } from "convex/server";

import type { Carried, Fate, KeysReport } from "./call";
import type {
  AuthSource,
  BlobSurface,
  CallSurface,
  DocSurface,
  FileSurface,
  FunctionsSurface,
  IdSurface,
  RemoteSurface,
  ScheduleSurface,
  TransferSurface,
  UploadSurface,
  WatchSurface,
} from "./types";
import type { Judge, Superseded } from "../../../../docs/spec/runtime/tabs.yaml";
import type { Shown } from "../../../../docs/spec/sync/auth/claims.yaml";
import type { Members, Observed } from "../../../../docs/spec/sync/peers.yaml";
import type { Invited } from "../../../../docs/spec/sync/keys.yaml";
import type { Providers, Session } from "../../../../docs/spec/runtime/calls.yaml";
import type { Crossed, Receivers } from "../../../../docs/spec/runtime/port.yaml";
import type { Signal } from "../lib/signal";
import type { Peers, Shared } from "./peer";
import type { Decoder } from "./decoder";

/** {@link Receivers} */
export interface StorePort {
  /** {@link Receivers} */
  clear(): Promise<void>;
  /** {@link Receivers} */
  flush(): Promise<void>;
  close(): Promise<void>;
  readonly identity: IdentitySurface;
  readonly doc: DocSurface;
  readonly blob: BlobSurface;
  readonly id: IdSurface;
  readonly file: FileSurface;
  readonly upload: UploadSurface;
  readonly transfer: TransferSurface;
  readonly schedule: ScheduleSurface;
  readonly remote: RemoteSurface;
  readonly watch: WatchSurface;
  readonly calls: CallSurface;
  readonly functions: FunctionsSurface;
  readonly scope: ScopeSurface;
  readonly session: SessionSurface;
  /** {@link Crossed} */
  readonly decoder: Decoder;
}

/** {@link Session} {@link Members} */
export interface SessionSurface {
  /** {@link Session} {@link Members} */
  share(open: boolean): Promise<void>;
  readonly shared: Pick<Signal<Shared>, "get" | "subscribe">;
  /** {@link Observed} */
  observe(peers: boolean, keys: boolean, spans: boolean): void;
  readonly peers: Pick<Signal<Peers | undefined>, "get" | "subscribe">;
  readonly keys: Pick<Signal<KeysReport | undefined>, "get" | "subscribe">;
  /** {@link Invited} */
  readonly invites: Pick<Signal<Invite | undefined>, "get" | "subscribe">;
}

export interface IdentitySurface {
  read(): Promise<{ identity: UserIdentity | null; identityKey: string }>;
  /** {@link Providers} */
  arrive(hosted: boolean): Promise<number>;
  /** {@link Providers} */
  set(provider: number, source: AuthSource | undefined, fresh: boolean): Promise<void>;
  /** {@link Providers} */
  retire(provider: number): void;
  /** {@link Shown} */
  show(provider: number, visible: boolean): void;
  /** {@link Providers} */
  held(listener: (provider: number | undefined) => void): () => void;
}

/** {@link Judge} */
export interface ScopeSurface {
  /** {@link Judge} */
  fence: { write(floor: string | undefined, leader: string): Promise<string> };
  /** {@link Judge} */
  attach(worker: string, attach: Attach): Promise<{ provider: number; fates: Fate[] }>;
  ack(client: string, mutationIds: readonly string[]): void;
  keep(client: string, mutationIds: readonly string[]): void;
  /** {@link Judge} */
  gone(worker: string, provider: number | undefined): void;
  ended(client: string): void;
  /** {@link Judge} */
  heard(fence: string, leader: string): void;
  attended(listener: (client: string) => void): () => void;
  /** {@link Superseded} */
  deposed(listener: (error: Error) => void): () => void;
}

/** {@link Judge} */
export interface Attach {
  client: string;
  /** {@link Superseded} */
  generation: number;
  hosted: boolean;
  carries: boolean;
  /** {@link Judge} */
  held: boolean;
  /** {@link Judge} */
  reset: boolean;
  carried: Carried[];
}
