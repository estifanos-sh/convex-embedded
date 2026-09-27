import {
  EmbeddedClosedError,
  EmbeddedError,
  EmbeddedInvalidArgumentError,
  EmbeddedInvariantError,
  reportListenerError,
  storageError,
} from "../lib/error";
import { record } from "../lib/record";
import { Signal } from "../lib/signal";
import type {
  FieldRef,
  MergeChangePageRequest,
  MergeField,
  MergeFieldPort,
  MergeManifest,
  MergeReadAnswer,
} from "../storage/types";
import type { FunctionReference } from "convex/server";
import type { Value } from "convex/values";
import type { Commit } from "./change";

import type {
  ContainerHandle,
  ContainerRef,
  Contribution,
  FieldStatus,
  FieldValue,
  GroupId,
  InertEntry,
  Identity,
  MaterializedChange,
  OperationId,
  Page,
  PaginationOpts,
  ScalarSelector,
  SetHandle as SetRootHandle,
} from "../merge/binding";
import * as wire from "../merge/wire";
import { CONTAINER_KINDS, type ContainerKind } from "../merge/operation";
import { Observations } from "./observation";
import { Plan, type PlanGroup, type PlanResult, type ResolvePlanResult } from "../merge/plan";
import type { Stage } from "./stage";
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
 * @typeParam Args Arguments shared by the field query and its mutation.
 * @typeParam Capability The capability the query answers, naming one authorized field.
 * @typeParam MutationResult Result returned by the app's mutation.
 * @remarks The update bytes are opaque to the application and must be forwarded unchanged by
 * `mutation`.
 */
export interface FieldOptions<Args extends Record<string, Value>, Capability, MutationResult> {
  query: FunctionReference<"query", "public", Args, Capability>;
  mutation: FunctionReference<"mutation", "public", Args & { update: ArrayBuffer }, MutationResult>;
  args: Args;
}

/**
 * Connects a document-field capability query to its update mutation.
 *
 * @typeParam Args Arguments shared by the field query and its mutation.
 * @typeParam Projection Document projection materialized by the field.
 * @typeParam MutationResult Result returned by the app's mutation.
 */
export type DocOptions<
  Args extends Record<string, Value>,
  Projection extends Value,
  MutationResult,
> = FieldOptions<Args, DocFieldCapability<Projection>, MutationResult>;

/**
 * Connects a text-field capability query to its update mutation.
 *
 * @typeParam Args Arguments shared by the field query and its mutation.
 * @typeParam MutationResult Result returned by the app's mutation.
 */
export type TextOptions<Args extends Record<string, Value>, MutationResult> = FieldOptions<
  Args,
  TextFieldCapability,
  MutationResult
>;

/**
 * Connects a count-field capability query to its update mutation.
 *
 * @typeParam Args Arguments shared by the field query and its mutation.
 * @typeParam MutationResult Result returned by the app's mutation.
 */
export type CountOptions<Args extends Record<string, Value>, MutationResult> = FieldOptions<
  Args,
  CountFieldCapability,
  MutationResult
>;

/**
 * Connects a set-field capability query to its update mutation.
 *
 * @typeParam Args Arguments shared by the field query and its mutation.
 * @typeParam Member Value category admitted by the set field.
 * @typeParam MutationResult Result returned by the app's mutation.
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
/** What a field listens to while open: the store's commits, hosted settlements, and refusals. */
export type FieldSignals = {
  readonly committed?: Subscribe<Commit>;
  readonly settlements?: Subscribe<boolean>;
  readonly refused?: Subscribe<string>;
  /** Runs once, when the handle closes, for whatever the opener held on the field's behalf. */
  readonly released?: () => void;
};
type RefreshScope = "queued" | "committed";

const ROOT_KINDS = { doc: "map", text: "text", count: "count", set: "set" } as const;

function nativeAuthorResult(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(nativeAuthorResult);
  const fields = record(value);
  if (fields === undefined) return value;
  if (
    typeof fields.key === "string" &&
    (typeof fields.bytes === "string" || Array.isArray(fields.bytes))
  )
    return wire.decodeIdentity(fields);
  return Object.fromEntries(
    Object.entries(fields).map(([key, item]) => [key, nativeAuthorResult(item)]),
  );
}

function manifestVersion(value: MergeManifest): bigint {
  if (value.version < 0)
    throw new EmbeddedInvalidArgumentError("Authorized merge field has an invalid version");
  return BigInt(value.version);
}

function manifestEpoch(value: MergeManifest | undefined): bigint {
  const epoch = value?.epoch ?? 0;
  if (epoch < 0)
    throw new EmbeddedInvalidArgumentError("Authorized merge field has an invalid epoch");
  return BigInt(epoch);
}

/** An application-supplied identity, checked and copied before it names anything. */
const copied = <S, K>(value: unknown): Identity<S, K> =>
  wire.decodeIdentity<S, K>(wire.encodeIdentity(value));

/**
 * One authorized collaborative field over a store's merge port: read handles over its root and
 * dynamic containers, an atomic planned-authoring surface, and the field's local lifecycle.
 *
 * `author` invokes its callback synchronously, records no external effects until it returns, and
 * sends exactly one plan to the store. A committed change on the field's row and a settlement of
 * its authored work each refresh the manifest stamp and the draft flag.
 *
 * @typeParam S The field scope.
 * @typeParam K The root container family.
 * @typeParam RootSetMember The member type a set root admits.
 * @internal
 */
export class Field<
  S = unknown,
  K extends ContainerKind = ContainerKind,
  RootSetMember = FieldValue<S>,
> {
  /** The declared root; a set root admits only the field's declared member type. */
  readonly root: K extends "set" ? SetRootHandle<S, RootSetMember> : ContainerHandle<S, K>;
  readonly #status = new Signal<FieldStatus>(
    Object.freeze({ lifecycle: "ready", draft: false, error: null }),
  );
  readonly #changes = new Signal<undefined>(undefined);
  #pending: Promise<unknown> | undefined;
  readonly #fences = new Set<Promise<void>>();
  #closing: Promise<void> | undefined;
  #closed = false;
  #stamp: { epoch: bigint; version: bigint | undefined };
  #requested: RefreshScope | undefined;
  #refreshing = false;
  #reads: Reads | undefined;
  readonly #field: MergeField;
  readonly #at: FieldRef;
  readonly #stops: Array<(() => void) | undefined>;

  private constructor(
    private readonly port: MergeFieldPort,
    private readonly address: MergeFieldAddress,
    private readonly apply: Apply,
    manifest: MergeManifest | undefined,
    private readonly signals: FieldSignals,
  ) {
    this.#at = { table: address.table, rowId: address.rowId, field: address.field };
    this.#field = port.field(this.#at);
    this.#stamp = {
      epoch: manifestEpoch(manifest),
      version: manifest === undefined ? undefined : manifestVersion(manifest),
    };
    // The set member type is a phantom the wire never checks; this is where the root takes it.
    this.root = this.#handle(ROOT_KINDS[address.kind], null) as Field<S, K, RootSetMember>["root"];
    this.#stops = [
      signals.committed?.(({ change }) => {
        if (change.tables.has(address.table) || change.rows.get(address.table)?.has(address.rowId))
          this.#request("committed");
      }),
      signals.settlements?.((rejected) => {
        if (this.#status.get().draft) this.#request(rejected ? "committed" : "queued");
      }),
    ];
  }

  /**
   * Opens the field once this replica holds its history. A row a pull listed discloses its
   * collaborative fields as manifests without history; a handle opened on one would author
   * against the empty field. The capability query the handle holds is what brings the history,
   * so the open waits for the commit that delivers it.
   */
  static async open<S, K extends ContainerKind = ContainerKind, RootSetMember = FieldValue<S>>(
    port: MergeFieldPort,
    address: MergeFieldAddress,
    apply: Apply,
    signals: FieldSignals = {},
  ): Promise<Field<S, K, RootSetMember>> {
    const at = { table: address.table, rowId: address.rowId, field: address.field };
    const { committed, refused } = signals;
    let manifest = await port.manifest.read(at);
    while (manifest !== undefined && !manifest.held) {
      if (committed === undefined) {
        throw new EmbeddedError(
          "EMBEDDED_REPLICATION",
          "Authorized merge field's history has not been replicated to this device",
        );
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
        throw new EmbeddedError(
          "EMBEDDED_REPLICATION",
          `Authorized merge field's history was refused by this device: ${refusal}`,
        );
      }
    }
    const field = new Field<S, K, RootSetMember>(port, address, apply, manifest, signals);
    if (await field.#field.has()) field.#update({ draft: true });
    return field;
  }

  /**
   * Stages one atomic authored group and sends it as one plan.
   *
   * @returns The group's receipt, `{ id, result }`, with every returned plan symbol resolved to a
   * copied causal identity.
   * @throws If the field is closed, another group is in progress, the callback is asynchronous,
   * the projected result is unsupported, or the store rejects the atomic plan.
   */
  readonly author = <Result extends PlanResult>(
    operations: (
      group: PlanGroup<K, RootSetMember>,
    ) => Result extends PromiseLike<unknown> ? never : Result,
    stage?: Stage<S, ResolvePlanResult<Result>>,
  ): Promise<{ readonly id: GroupId<S>; readonly result: ResolvePlanResult<Result> }> =>
    this.#publish(async () => {
      const plan = new Plan<K, RootSetMember>(ROOT_KINDS[this.address.kind]);
      const result = operations(plan.group);
      const returned: unknown = result;
      if (
        returned !== null &&
        (typeof returned === "object" || typeof returned === "function") &&
        "then" in returned &&
        typeof returned.then === "function"
      )
        throw new EmbeddedInvalidArgumentError("Group callback must be synchronous");
      const executed = await this.#field.author(
        this.address.kind,
        JSON.stringify(plan.commands(result)),
      );
      const authored = Object.freeze({
        id: wire.decodeIdentity<S, "group">(executed.groupId),
        result: plan.resolve(result, {
          id: wire.decodeIdentity(executed.groupId),
          result: nativeAuthorResult(
            typeof executed.result === "string" ? JSON.parse(executed.result) : executed.result,
          ),
        }),
      });
      if (stage === undefined) await this.apply(executed.update.buffer);
      else await stage.carry({ ...authored, update: executed.update.buffer.slice(0) });
      return authored;
    });

  readonly group = Object.freeze({
    visibility: Object.freeze({
      assign: ({ targetGroupId, visible }: { targetGroupId: GroupId<S>; visible: boolean }) =>
        this.#publish(async () => {
          if (typeof visible !== "boolean")
            throw new EmbeddedInvalidArgumentError("Visibility must be boolean");
          const id = wire.encodeIdentity(targetGroupId);
          const encoded = await this.#field.visibility(
            this.address.kind,
            { bytes: Uint8Array.from(id.bytes), key: id.key },
            visible,
          );
          await this.apply(encoded.update.buffer);
          return {
            id: wire.decodeIdentity<S, "group">(encoded.groupId),
            operationId: wire.decodeIdentity<S, "operation">(encoded.operationId),
          };
        }),
    }),
  });

  readonly container = Object.freeze({
    get: async <Kind extends ContainerKind>({
      ref,
    }: {
      ref: ContainerRef<S, Kind>;
    }): Promise<
      { state: "active"; handle: ContainerHandle<S, Kind> } | { state: "dormant" } | null
    > => {
      if (!ref || !CONTAINER_KINDS.includes(ref.kind))
        throw new EmbeddedInvalidArgumentError("container.get requires a dynamic ref");
      const captured = { id: copied<S, `container:${Kind}`>(ref.id), kind: ref.kind };
      const address: wire.Address<S> = { kind: ref.kind, ref: captured };
      const state = await this.#read({ address, method: "activity", args: {} });
      return state === null
        ? null
        : state === "dormant"
          ? { state }
          : { state, handle: this.#handle(captured.kind, captured) };
    },
  });

  readonly observation: Observations<S> = new Observations<S>({
    read: (request) => this.#read(request),
  });

  /**
   * Every operation of this field that renders nothing, and why: a reference the render could not
   * follow, or an edit whose container a concurrent group retired. An author learns whether its own
   * applied group had any effect by finding that group's operation ids here.
   */
  readonly inert = Object.freeze({
    list: (args: { paginationOpts: PaginationOpts }): Promise<Page<InertEntry<S>>> =>
      this.#read({
        address: { kind: ROOT_KINDS[this.address.kind], ref: null },
        method: "inert.list",
        args,
      }),
  });

  /**
   * One operation of this field with its provenance, when it is a contribution a slot holds now; a
   * handle's `operation.list` pages a slot's contributions and its conflict. A mark is read on the
   * one scalar `scalarId` names, since its disposition is decided per scalar; a mark read without
   * one is refused.
   */
  readonly operation = Object.freeze({
    get: (args: {
      id: OperationId<S>;
      scalarId?: ScalarSelector<S>;
    }): Promise<Contribution<S, FieldValue<S>> | null> =>
      this.#read({
        address: { kind: ROOT_KINDS[this.address.kind], ref: null },
        method: "operation.get",
        args,
      }),
    /** The contributions that directly replaced one: each saw it and no other that saw it. */
    replacement: Object.freeze({
      list: (args: {
        id: OperationId<S>;
        scalarId?: ScalarSelector<S>;
        paginationOpts: PaginationOpts;
      }): Promise<Page<Contribution<S, FieldValue<S>>>> =>
        this.#read({
          address: { kind: ROOT_KINDS[this.address.kind], ref: null },
          method: "operation.replacement.list",
          args,
        }),
    }),
  });

  readonly change = Object.freeze({
    // The journal opens on a baseline of everything the field holds; a reader that already
    // reads the field whole wants only what changes from here on, and this is where that starts.
    capture: async (): Promise<string> => {
      this.#ready();
      return await this.port.change.cursor(this.#at);
    },
    list: async ({
      paginationOpts,
    }: {
      paginationOpts: PaginationOpts;
    }): Promise<Page<MaterializedChange<S>>> => {
      this.#ready();
      const page = wire.pagination(paginationOpts);
      const request: MergeChangePageRequest = {
        limit: page.numItems,
        ...(page.cursor === null ? {} : { cursor: page.cursor }),
      };
      return wire.changes<S>(await this.port.change.list(this.#at, request));
    },
    subscribe: ({ listener }: { listener: () => void }) => {
      this.#ready();
      return this.#changes.subscribe(listener);
    },
  });

  readonly status = Object.freeze({
    get: (): FieldStatus => this.#status.get(),
    subscribe: ({ listener }: { listener: (value: FieldStatus) => void }) => {
      this.#ready();
      const stop = this.#status.subscribe(listener);
      try {
        listener(this.#status.get());
      } catch (error) {
        reportListenerError(error);
      }
      return stop;
    },
  });

  /** Fences local storage through work already authored; it does not await remote settlement. */
  readonly flush = async (): Promise<void> => {
    this.#ready();
    const pending = this.#pending;
    const fence = (async () => {
      await pending;
      await this.port.wal.fence.write();
    })();
    this.#fences.add(fence);
    void fence.then(
      () => this.#fences.delete(fence),
      () => this.#fences.delete(fence),
    );
    return fence;
  };

  /** Terminal for this handle; waits for already-started fences but does not initiate one. */
  readonly close = (): Promise<void> => {
    this.#closing ??= (async () => {
      this.#closed = true;
      this.#stops[1]?.();
      try {
        const settled = await Promise.allSettled([
          ...(this.#pending === undefined ? [] : [this.#pending]),
          ...this.#fences,
        ]);
        for (const result of settled) {
          if (result.status === "rejected") throw result.reason;
        }
      } finally {
        this.#update({ lifecycle: "closed" });
        this.#stops[0]?.();
        this.signals.released?.();
      }
    })();
    return this.#closing;
  };

  [Symbol.asyncDispose](): Promise<void> {
    return this.close();
  }

  /** One materialized read, as the store's reader answers it. */
  async #read<Kind extends ContainerKind, M extends wire.Method<Kind>>(
    request: wire.Request<S, Kind, M>,
  ): Promise<wire.Result<S, Kind, M>> {
    this.#ready();
    const answer = await this.#queue(JSON.stringify(wire.request(request)));
    if ("error" in answer) throw storageError(answer.error);
    return wire.result(request, JSON.parse(answer.value));
  }

  /**
   * The reads one turn issues travel to the store as one request and come back together. A
   * document is read a block at a time, and every read is a round trip to the worker unless the
   * reads a turn issues together travel together.
   */
  #queue(request: string): Promise<MergeReadAnswer> {
    const settle = Promise.withResolvers<MergeReadAnswer>();
    let batch = this.#reads;
    if (batch === undefined) {
      const opened: Reads = { requests: [], settle: [] };
      batch = opened;
      this.#reads = opened;
      queueMicrotask(() => {
        this.#reads = undefined;
        this.#field.read(opened.requests).then(
          (answers) => {
            if (answers.length !== opened.settle.length) {
              const error = new EmbeddedInvariantError(
                "The store answered a read batch with the wrong shape",
              );
              for (const pending of opened.settle) pending.reject(error);
              return;
            }
            for (const [index, pending] of opened.settle.entries()) pending.resolve(answers[index]);
          },
          (error: unknown) => {
            for (const pending of opened.settle) pending.reject(error);
          },
        );
      });
    }
    batch.requests.push(request);
    batch.settle.push(settle);
    return settle.promise;
  }

  #ready(): void {
    if (this.#closed) throw new EmbeddedClosedError("Field is closed");
  }

  #update(patch: Partial<FieldStatus>): void {
    this.#status.write(Object.freeze({ ...this.#status.get(), ...patch }));
  }

  // Announced once the group in flight settles either way: a commit that landed during a group
  // the store then refused is still a change the reader has not seen.
  #changed(): void {
    void Promise.resolve(this.#pending)
      .catch(() => undefined)
      .then(() => {
        queueMicrotask(() => {
          if (!this.#closed) this.#changes.write(undefined);
        });
      });
  }

  /** One group or control at a time; the field is draft while it runs and until it settles. */
  #publish<T>(run: () => Promise<T>): Promise<T> {
    try {
      this.#ready();
      if (this.#pending) throw new EmbeddedInvalidArgumentError("A group is already in progress");
    } catch (error) {
      return Promise.reject(error);
    }
    this.#update({ draft: true, error: null });
    const publication = (async () => {
      let published = false;
      try {
        const result = await run();
        published = true;
        return result;
      } catch (error) {
        this.#update({
          error: { message: error instanceof Error ? error.message : String(error) },
        });
        throw error;
      } finally {
        this.#pending = undefined;
        if (!this.#closed) this.#update({ draft: await this.#field.has() });
        if (published && this.#stops[0] === undefined) this.#changed();
      }
    })();
    this.#pending = publication;
    return publication;
  }

  async #refresh(scope: RefreshScope): Promise<void> {
    if (scope === "committed") {
      const latest = await this.port.manifest.read(this.#at);
      if (!this.#closed && latest !== undefined) {
        const epoch = manifestEpoch(latest);
        const version = manifestVersion(latest);
        if (
          epoch !== this.#stamp.epoch ||
          this.#stamp.version === undefined ||
          version > this.#stamp.version
        ) {
          this.#stamp = { epoch, version };
          this.#changed();
        }
      }
    }
    const durablePending = await this.#field.has();
    if (!this.#closed) this.#update({ draft: this.#pending !== undefined || durablePending });
  }

  // A committed refresh subsumes a queued one; a wider request supersedes the one waiting.
  #request(scope: RefreshScope): void {
    if (this.#closed) return;
    if (this.#requested !== undefined && (scope === "queued" || this.#requested === "committed"))
      return;
    this.#requested = scope;
    if (this.#refreshing) return;
    this.#refreshing = true;
    void (async () => {
      while (!this.#closed && this.#requested !== undefined) {
        const next = this.#requested;
        this.#requested = undefined;
        await this.#refresh(next);
      }
    })()
      .catch(() => undefined)
      .finally(() => {
        this.#refreshing = false;
        const next = this.#requested;
        this.#requested = undefined;
        if (!this.#closed && next !== undefined) this.#request(next);
      });
  }

  #handle<Kind extends ContainerKind>(
    kind: Kind,
    ref: ContainerRef<S, Kind> | null,
  ): ContainerHandle<S, Kind> {
    const read = <M extends wire.Method<Kind>>(method: M, args: wire.Args<S, Kind, M>) =>
      this.#read({ address: { kind, ref }, method, args });
    const handles: {
      [Kind in ContainerKind]: (read: Reader<S, Kind>) => ContainerHandle<S, Kind>;
    } = {
      cell: (read) => ({
        get: () => read("get", {}),
        operation: { list: (args) => read("operation.list", args) },
      }),
      count: (read) => ({ get: () => read("get", {}) }),
      set: (read) => ({ has: (args) => read("has", args), list: (args) => read("list", args) }),
      map: (read) => ({
        get: (args) => read("get", args),
        list: (args) => read("list", args),
        operation: { list: (args) => read("operation.list", args) },
      }),
      sequence: (read) => ({
        get: (args) => read("get", args),
        operation: { list: (args) => read("operation.list", args) },
        list: (args) => read("list", args),
        position: { capture: (args) => read("position.capture", args) },
      }),
      tree: (read) => ({
        get: (args) => read("get", args),
        operation: { list: (args) => read("operation.list", args) },
        list: (args) => read("list", args),
        position: { capture: (args) => read("position.capture", args) },
      }),
      text: (read) => ({
        get: (args) => read("get", args),
        list: (args) => read("list", args),
        position: { capture: (args) => read("position.capture", args) },
        mark: { list: (args) => read("mark.list", args) },
        operation: { list: (args) => read("operation.list", args) },
      }),
    };
    return handles[kind](read);
  }
}

type Reads = { requests: string[]; settle: PromiseWithResolvers<MergeReadAnswer>[] };

type Reader<S, Kind extends ContainerKind> = <M extends wire.Method<Kind>>(
  method: M,
  args: wire.Args<S, Kind, M>,
) => Promise<wire.Result<S, Kind, M>>;
