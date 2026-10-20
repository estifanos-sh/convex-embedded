import type { UserIdentity } from "convex/server";

import type {
  AuthSource,
  BlobSurface,
  CallSurface,
  DocSurface,
  FileSurface,
  FunctionsSurface,
  IdSurface,
  MutationSurface,
  RemoteSurface,
  FieldSurface,
  ScheduleSurface,
  TransferSurface,
  UploadSurface,
  WatchSurface,
} from "./types";

/**
 * The storage port: one receiver tree every artifact adapts to. Nouns are receivers, verbs are
 * the lexicon's storage verbs.
 */
export interface StoreBinding {
  /** Deletes the active partition's data. */
  clear(): Promise<void>;
  /** Answers once every commit before it is synced. */
  flush(): Promise<void>;
  close(): Promise<void>;
  readonly identity: IdentitySurface;
  readonly mutation: MutationSurface;
  readonly doc: DocSurface;
  readonly blob: BlobSurface;
  readonly field: FieldSurface;
  readonly id: IdSurface;
  readonly file: FileSurface;
  readonly upload: UploadSurface;
  readonly transfer: TransferSurface;
  readonly schedule: ScheduleSurface;
  readonly remote: RemoteSurface;
  readonly watch: WatchSurface;
  readonly calls: CallSurface;
  readonly functions: FunctionsSurface;
  readonly leader: LeaderSurface;
}

export interface IdentitySurface {
  read(): Promise<{ identity: UserIdentity | null; identityKey: string }>;
  /**
   * Installs the token provider numbered `provider`, which replaces `replaces`: the core reads its
   * token, admits the identity it names and reports it through `source.change`. A provider with
   * no source is Convex's `clearAuth`: the application runs signed out. `hosted`: a deployment
   * can accept an identity the store does not hold.
   */
  install(
    provider: number,
    source: AuthSource | undefined,
    replaces: number | undefined,
    hosted: boolean,
  ): void;
  /** Drops the provider numbered `provider`, whose page is gone. */
  retire(provider: number): void;
}

export interface LeaderSurface {
  /** Writes the next leader fence, past `floor` when the stored one is not. */
  fence: { write(floor: string | undefined): Promise<string> };
}
