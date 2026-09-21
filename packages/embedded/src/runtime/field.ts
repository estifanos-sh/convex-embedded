import { record } from "../lib/record";
import type {
  FieldRef,
  MergeChangePageRequest,
  MergeField,
  MergeFieldPort,
  MergeManifest,
} from "../storage/types";
import type { FunctionReference } from "convex/server";
import type { Value } from "convex/values";
import type { Commit } from "./change";

import type {
  Field,
  ContainerHandle,
  FieldBackend,
  MaterializedChange,
  FieldStatus,
  PaginationOpts,
  Page,
  GroupId,
  OperationId,
} from "../merge/binding";
import * as wire from "../merge/wire";
import type { ContainerKind } from "../merge/operation";
import type { PlanCommands, PlanExecution } from "../merge/plan";
import type {
  CountFieldCapability,
  DocFieldCapability,
  SetFieldCapability,
  TextFieldCapability,
} from "../schema/document";

declare const docScope: unique symbol;
export interface MergeDocScope<Projection> {
  readonly [docScope]: Projection;
}

/**
 * A collaborative document field handle.
 *
 * @typeParam Projection Application-visible map projection.
 * @remarks The root is a map container. `author` stages one atomic authored group, and its
 * receipt resolves plan-local symbols to durable identities.
 */
export type DocHandle<Projection extends Value> = Field<MergeDocScope<Projection>, "map">;
/**
 * The handle a document field's `container.get` returns for a dynamic container of `Kind`: what
 * an application names when it keeps one beside its own state.
 *
 * @typeParam Projection Application-visible map projection.
 * @typeParam Kind The container family.
 */
export type DocContainerHandle<
  Projection extends Value,
  Kind extends ContainerKind,
> = ContainerHandle<MergeDocScope<Projection>, Kind>;
/**
 * One item of a document field's change journal, as `change.list` pages it.
 *
 * @typeParam Projection Application-visible map projection.
 */
export type DocChange<Projection extends Value> = MaterializedChange<MergeDocScope<Projection>>;
/**
 * A collaborative text field handle rooted at a text container.
 *
 * @remarks Text positions and scalar identities remain stable across concurrent edits; visible
 * indexes are only captured or located through the handle.
 */
export type TextHandle = Field<MergeTextScope, "text">;
/**
 * A collaborative counter field handle rooted at a count container.
 *
 * @remarks Counts accept exact `bigint` deltas and materialize as an exact `bigint` total.
 */
export type CountHandle = Field<MergeCountScope, "count">;
/**
 * A collaborative set field handle whose root accepts only `Member` values.
 *
 * @typeParam Member Value category admitted by the set root.
 * @remarks Membership changes become part of an atomic group and are read through bounded pages.
 */
export type SetHandle<Member = unknown> = Field<MergeSetScope<Member>, "set", Member>;

declare const textScope: unique symbol;
declare const countScope: unique symbol;
declare const setScope: unique symbol;
export interface MergeTextScope {
  readonly [textScope]: true;
}
export interface MergeCountScope {
  readonly [countScope]: true;
}
export interface MergeSetScope<Member> {
  readonly [setScope]: Member;
}

/**
 * Lifecycle and local durability state for a collaborative field.
 *
 * @remarks `draft` means authored work still awaits hosted settlement. A refused group settles as
 * a rejected settlement on the trace and leaves the materialized state.
 */
export type DocStatus = FieldStatus;

/**
 * Connects a field's capability query to the mutation that persists authored updates.
 *
 * @typeParam Args Arguments shared by the capability query and apply mutation.
 * @typeParam Capability The capability the query answers, naming one authorized field.
 * @typeParam MutationResult Result returned by the app's apply mutation.
 * @remarks The update bytes are opaque to the application and must be forwarded unchanged by
 * `apply`.
 */
export interface FieldOptions<Args extends Record<string, Value>, Capability, MutationResult> {
  capability: FunctionReference<"query", "public", Args, Capability>;
  apply: FunctionReference<"mutation", "public", Args & { update: ArrayBuffer }, MutationResult>;
  args: Args;
}

/**
 * Connects a document-field capability query to its update mutation.
 *
 * @typeParam Args Arguments shared by the capability query and apply mutation.
 * @typeParam Projection Document projection materialized by the field.
 * @typeParam MutationResult Result returned by the app's apply mutation.
 */
export type DocOptions<
  Args extends Record<string, Value>,
  Projection extends Value,
  MutationResult,
> = FieldOptions<Args, DocFieldCapability<Projection>, MutationResult>;

/**
 * Connects a text-field capability query to its update mutation.
 *
 * @typeParam Args Arguments shared by the capability query and apply mutation.
 * @typeParam MutationResult Result returned by the app's apply mutation.
 */
export type TextOptions<Args extends Record<string, Value>, MutationResult> = FieldOptions<
  Args,
  TextFieldCapability,
  MutationResult
>;

/**
 * Connects a count-field capability query to its update mutation.
 *
 * @typeParam Args Arguments shared by the capability query and apply mutation.
 * @typeParam MutationResult Result returned by the app's apply mutation.
 */
export type CountOptions<Args extends Record<string, Value>, MutationResult> = FieldOptions<
  Args,
  CountFieldCapability,
  MutationResult
>;

/**
 * Connects a set-field capability query to its update mutation.
 *
 * @typeParam Args Arguments shared by the capability query and apply mutation.
 * @typeParam Member Value category admitted by the set field.
 * @typeParam MutationResult Result returned by the app's apply mutation.
 */
export type SetOptions<Args extends Record<string, Value>, Member, MutationResult> = FieldOptions<
  Args,
  SetFieldCapability<Member>,
  MutationResult
>;

/** @internal */
export interface MergeFieldAddress {
  readonly table: string;
  readonly rowId: string;
  readonly field: string;
  readonly kind: "count" | "doc" | "set" | "text";
}

type Apply = (update: ArrayBuffer) => Promise<void>;
type Subscribe<T> = (listener: (value: T) => void) => () => void;
type Event = { type: "change" } | { type: "status"; value: FieldStatus };
type RefreshScope = "queued" | "committed";

function nativeAuthorResult(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(nativeAuthorResult);
  const fields = record(value);
  if (fields === undefined) return value;
  if (
    Array.isArray(fields.bytes) &&
    fields.bytes.every((byte) => Number.isInteger(byte) && byte >= 0 && byte <= 255) &&
    typeof fields.key === "string"
  )
    return { bytes: Uint8Array.from(fields.bytes).buffer, key: fields.key };
  return Object.fromEntries(
    Object.entries(fields).map(([key, item]) => [key, nativeAuthorResult(item)]),
  );
}

function manifestVersion(value: MergeManifest): bigint {
  if (value.version < 0) throw new Error("Authorized merge field has an invalid version");
  return BigInt(value.version);
}

function manifestEpoch(value: MergeManifest | undefined): bigint {
  const epoch = value?.epoch ?? 0;
  if (epoch < 0) throw new Error("Authorized merge field has an invalid epoch");
  return BigInt(epoch);
}

/**
 * One collaborative field over a store's merge port: what a `Field` handle authors against and
 * reads from. A committed change on the field's row and a settlement of its authored work each
 * refresh the manifest stamp and the draft flag.
 */
export class NativeField<S> implements FieldBackend<S> {
  private closed = false;
  private current: FieldStatus = { lifecycle: "ready", draft: false, error: null };
  private stamp: { epoch: bigint; version: bigint | undefined };
  private requested: RefreshScope | undefined;
  private refreshing = false;
  private readonly listeners = new Set<(event: Event) => void>();
  private readonly publications = new Set<Promise<unknown>>();
  private readonly field: MergeField;
  private readonly at: FieldRef;
  private readonly stops: Array<(() => void) | undefined>;

  private constructor(
    private readonly port: MergeFieldPort,
    private readonly address: MergeFieldAddress,
    private readonly apply: Apply,
    manifest: MergeManifest | undefined,
    committed: Subscribe<Commit> | undefined,
    settlements: Subscribe<boolean> | undefined,
  ) {
    this.at = { table: address.table, rowId: address.rowId, field: address.field };
    this.field = port.field(this.at);
    this.stamp = {
      epoch: manifestEpoch(manifest),
      version: manifest === undefined ? undefined : manifestVersion(manifest),
    };
    this.stops = [
      committed?.(({ change }) => {
        if (change.tables.has(address.table) || change.rows.get(address.table)?.has(address.rowId))
          this.request("committed");
      }),
      settlements?.((rejected) => {
        if (this.current.draft) this.request(rejected ? "committed" : "queued");
      }),
    ];
  }

  /**
   * Opens the field once this replica holds its history. A row a pull listed discloses its
   * collaborative fields as manifests without history; a handle opened on one would author
   * against the empty field. The capability query the handle holds is what brings the history,
   * so the open waits for the commit that delivers it.
   */
  static async open<S>(
    port: MergeFieldPort,
    address: MergeFieldAddress,
    apply: Apply,
    committed?: Subscribe<Commit>,
    settlements?: Subscribe<boolean>,
    refused?: Subscribe<string>,
  ): Promise<NativeField<S>> {
    const at = { table: address.table, rowId: address.rowId, field: address.field };
    let manifest = await port.manifest.read(at);
    while (manifest !== undefined && !manifest.held) {
      if (committed === undefined) {
        throw new Error("Authorized merge field's history has not been replicated to this device");
      }
      // The disclosing page lands as a commit on the field's table. A page the store refused lands
      // as a replication error instead; the field is read again and, if it is still not held, the
      // wait ends with that refusal rather than never.
      const refusal = await new Promise<string | undefined>((resolve) => {
        const stops: Array<() => void> = [];
        const settle = (error: string | undefined) => {
          for (const stop of stops) stop();
          resolve(error);
        };
        stops.push(
          committed(({ change }) => {
            if (change.tables.has(address.table) || change.rows.has(address.table))
              settle(undefined);
          }),
        );
        if (refused) stops.push(refused(settle));
      });
      manifest = await port.manifest.read(at);
      if (refusal !== undefined && manifest !== undefined && !manifest.held) {
        throw new Error(`Authorized merge field's history was refused by this device: ${refusal}`);
      }
    }
    const field = new NativeField<S>(port, address, apply, manifest, committed, settlements);
    if (await field.field.has()) field.update({ draft: true });
    return field;
  }

  execute(plan: PlanCommands): Promise<PlanExecution> {
    return this.publish(async () => {
      const executed = await this.field.author(this.address.kind, JSON.stringify(plan));
      await this.apply(executed.update.buffer);
      return {
        id: wire.Identity.decode(executed.groupId),
        result: nativeAuthorResult(
          typeof executed.result === "string" ? JSON.parse(executed.result) : executed.result,
        ),
      };
    });
  }

  async read<K extends ContainerKind, M extends wire.Method<K>>(
    request: wire.Request<S, K, M>,
  ): Promise<wire.Result<S, K, M>> {
    this.ready();
    const encoded = await this.field.read(JSON.stringify(wire.Request.encode(request)));
    if (encoded === undefined) throw new Error("Authorized merge field has no materialized state");
    return wire.Result.decode(request, JSON.parse(encoded));
  }

  async changes(paginationOpts: PaginationOpts): Promise<Page<MaterializedChange<S>>> {
    this.ready();
    const page = wire.Pagination.encode(paginationOpts);
    const request: MergeChangePageRequest = {
      limit: page.numItems,
      ...(page.cursor === null ? {} : { cursor: page.cursor }),
    };
    return wire.Changes.decode<S>(await this.port.change.list(this.at, request));
  }

  async cursor(): Promise<string> {
    this.ready();
    return await this.port.change.cursor(this.at);
  }

  status(): FieldStatus {
    return structuredClone(this.current);
  }

  subscribe(listener: (event: Event) => void): () => void {
    this.ready();
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }

  async flush(): Promise<void> {
    this.ready();
    await Promise.all(this.publications);
  }

  async close(): Promise<void> {
    if (this.current.lifecycle === "closed") return;
    this.closed = true;
    this.stops[1]?.();
    await Promise.all(this.publications);
    this.update({ lifecycle: "closed" });
    this.stops[0]?.();
    this.listeners.clear();
  }

  visibility(args: {
    targetGroupId: GroupId<S>;
    visible: boolean;
  }): Promise<{ id: GroupId<S>; operationId: OperationId<S> }> {
    return this.publish(async () => {
      const id = wire.Identity.encode(args.targetGroupId);
      const encoded = await this.field.visibility(
        this.address.kind,
        { bytes: Uint8Array.from(id.bytes), key: id.key },
        args.visible,
      );
      await this.apply(encoded.update.buffer);
      return {
        id: wire.Identity.decode<S, "group">(encoded.groupId),
        operationId: wire.Identity.decode<S, "operation">(encoded.operationId),
      };
    });
  }

  private ready(): void {
    if (this.closed || this.current.lifecycle === "closed") {
      throw new Error("Native field backend is closed");
    }
  }

  private emit(event: Event): void {
    for (const listener of Array.from(this.listeners)) {
      try {
        listener(structuredClone(event));
      } catch {}
    }
  }

  private update(patch: Partial<FieldStatus>): void {
    this.current = { ...this.current, ...patch };
    this.emit({ type: "status", value: this.current });
  }

  private changed(): void {
    void Promise.all(this.publications).then(
      () => {
        queueMicrotask(() => {
          if (!this.closed && this.current.lifecycle !== "closed") this.emit({ type: "change" });
        });
      },
      () => undefined,
    );
  }

  private async publish<T>(run: () => Promise<T>): Promise<T> {
    this.ready();
    this.update({ draft: true, error: null });
    const publication = run();
    this.publications.add(publication);
    let published = false;
    try {
      const result = await publication;
      published = true;
      return result;
    } catch (error) {
      this.update({ error: { message: error instanceof Error ? error.message : String(error) } });
      throw error;
    } finally {
      this.publications.delete(publication);
      if (!this.closed) {
        this.update({ draft: this.publications.size > 0 || (await this.field.has()) });
      }
      if (published && this.stops[0] === undefined) this.changed();
    }
  }

  private async refresh(scope: RefreshScope): Promise<void> {
    if (scope === "committed") {
      const latest = await this.port.manifest.read(this.at);
      if (!this.closed && latest !== undefined) {
        const epoch = manifestEpoch(latest);
        const version = manifestVersion(latest);
        if (
          epoch !== this.stamp.epoch ||
          this.stamp.version === undefined ||
          version > this.stamp.version
        ) {
          this.stamp = { epoch, version };
          this.changed();
        }
      }
    }
    const durablePending = await this.field.has();
    if (!this.closed) this.update({ draft: this.publications.size > 0 || durablePending });
  }

  // A committed refresh subsumes a queued one; a wider request supersedes the one waiting.
  private request(scope: RefreshScope): void {
    if (this.closed) return;
    if (this.requested !== undefined && (scope === "queued" || this.requested === "committed"))
      return;
    this.requested = scope;
    if (this.refreshing) return;
    this.refreshing = true;
    void (async () => {
      while (!this.closed && this.requested !== undefined) {
        const next = this.requested;
        this.requested = undefined;
        await this.refresh(next);
      }
    })()
      .catch(() => undefined)
      .finally(() => {
        this.refreshing = false;
        const next = this.requested;
        this.requested = undefined;
        if (!this.closed && next !== undefined) this.request(next);
      });
  }
}
