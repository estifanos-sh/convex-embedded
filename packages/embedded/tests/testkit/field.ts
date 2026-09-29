import { unbase64 } from "../../src/lib/base64";
import type { ContainerKind } from "../../src/merge/operation";
import {
  Plan,
  PlanSymbol,
  type PlanGroup,
  type PlanResult,
  type PlanToken,
  type ResolvePlanResult,
} from "../../src/merge/plan";
import { Token, type Scope, type TokenKind } from "../../src/merge/token";
import { drafted as draftGroup, draftedVisibility as draftVisibility, land } from "./native";
import type { NativeStore } from "../../src/storage/native";
import type { Store } from "../../src/storage/store";
import type {
  CommitOptions,
  CommitResult,
  FieldRef,
  MergeFieldPort,
} from "../../src/storage/types";
import type { FieldValue } from "../../src/merge/binding";
import { Change, type Commit } from "../../src/runtime/change";
import { Field, type FieldSignals, type MergeFieldAddress } from "../../src/runtime/field";

type Kind = "count" | "doc" | "set" | "text";
type Root<K extends Kind> = K extends "doc" ? "map" : K;

const ROOTS = { doc: "map", text: "text", count: "count", set: "set" } as const;
const EMPTY = { doc: {}, text: "", count: 0, set: [] } as const;
const TOKEN_KINDS: Readonly<Record<string, TokenKind>> = {
  "text-write": "operation",
  operation: "operation",
  "sequence-element": "element",
  "tree-node": "node",
  "sequence-placement": "position",
  "tree-placement": "position",
};

/** What one committed edit named: its group, the plan's result as identities, and its bytes. */
export interface Authored<Result> {
  readonly id: PlanToken;
  readonly result: ResolvePlanResult<Result>;
  readonly update: ArrayBuffer;
}

/**
 * One field of a native store edited as a mutation's `ctx.db.field` edits commit: the plan a
 * callback builds, committed as one group under the field's writer, its symbols resolved to the
 * identities the group gives them. The storage tests' stand-in for a mutation that edits only
 * this field.
 */
export class Edits<K extends Kind> {
  constructor(
    readonly store: Store<NativeStore>,
    readonly at: FieldRef,
    readonly kind: K,
    private readonly options?: CommitOptions,
    private readonly observe?: (update: ArrayBuffer, committed: CommitResult) => unknown,
  ) {}

  /** Whether an earlier group of this field's writer renders: an edit of its own. */
  async visibility(targetGroupId: PlanToken, visible: boolean): Promise<Authored<PlanToken>> {
    return await this.#commit((plan) => plan.visibility(targetGroupId, visible));
  }

  async author<Result extends PlanResult, Member = FieldValue<unknown>>(
    build: (group: PlanGroup<Root<K>, Member>) => Result,
  ): Promise<Authored<Result>> {
    // The root's kind is this field's: the plan checks every command against it at runtime.
    return await this.#commit((plan) => build(plan.group as PlanGroup<Root<K>, Member>));
  }

  /**
   * The group `build`'s plan authors, drafted and not committed: what a device hands another
   * replica before its own store holds it.
   */
  async draft<Result extends PlanResult, Member = FieldValue<unknown>>(
    build: (group: PlanGroup<Root<K>, Member>) => Result,
  ): Promise<Authored<Result>> {
    const scope = await this.#scope();
    const plan = new Plan<ContainerKind>(ROOTS[this.kind]);
    const result = build(plan.group as PlanGroup<Root<K>, Member>);
    const drafted = draftGroup(this.store, this.at, this.kind, JSON.stringify(plan.commands(null)));
    return this.#authored(plan, result, scope, drafted.group, drafted.update);
  }

  /** A visibility group drafted and not committed, as `draft` drafts a plan's. */
  async draftVisibility(targetGroupId: PlanToken, visible: boolean): Promise<Authored<PlanToken>> {
    const scope = await this.#scope();
    const drafted = draftVisibility(this.store, this.at, this.kind, targetGroupId, visible);
    const plan = new Plan<ContainerKind>(ROOTS[this.kind]);
    const result = plan.visibility(targetGroupId, visible);
    return this.#authored(plan, result, scope, drafted.group, drafted.update);
  }

  async #scope(): Promise<Scope> {
    const writer = await this.store.merge.writer.read(this.at, this.kind);
    return { lineage: writer.lineage, epoch: BigInt(writer.epoch) };
  }

  async #commit<Result>(build: (plan: Plan<ContainerKind>) => Result): Promise<Authored<Result>> {
    const writer = await this.store.merge.writer.read(this.at, this.kind);
    const scope = { lineage: writer.lineage, epoch: BigInt(writer.epoch) };
    const plan = new Plan<ContainerKind>(ROOTS[this.kind]);
    const result = build(plan);
    const commands = JSON.stringify(plan.commands(null));
    const committed = await this.store.commit(
      {
        docWrites: [],
        deletes: [],
        mergeOps: [
          {
            table: this.at.table,
            id: this.at.rowId,
            field: this.at.field,
            seed: EMPTY[this.kind],
            plan: commands,
            group: writer.group,
          },
        ],
      },
      this.options,
    );
    const payload = committed.mergeOps?.[0]?.payload;
    if (payload === undefined) throw new Error("the edit authored no group");
    const update = unbase64(payload).buffer;
    await this.observe?.(update.slice(0), committed);
    return this.#authored(plan, result, scope, writer.group, update);
  }

  #authored<Result>(
    plan: Plan<ContainerKind>,
    result: Result,
    scope: Scope,
    group: Uint8Array,
    update: ArrayBuffer,
  ): Authored<Result> {
    const resolve = (value: unknown): unknown => {
      if (value instanceof PlanSymbol) {
        const kind = value.kind.startsWith("container:")
          ? "container"
          : (TOKEN_KINDS[value.kind] ?? "operation");
        return Token.identity(kind, scope, plan.raw(value, group));
      }
      if (Array.isArray(value)) return Object.freeze(value.map(resolve));
      if (value === null || typeof value !== "object" || "bytes" in value) return value;
      return Object.freeze(
        Object.fromEntries(Object.entries(value).map(([key, item]) => [key, resolve(item)])),
      );
    };
    return {
      id: Token.group(scope, group),
      // Every symbol in the result is now the identity it names, as the plan's resolution types it.
      result: resolve(result) as ResolvePlanResult<Result>,
      update,
    };
  }
}

/**
 * A field's read handle over a native store that also takes edits: `author` commits a plan as a
 * mutation editing only this field would.
 */
export type Opened<S, K extends ContainerKind, Member> = Field<S, K, Member> & {
  author<Result extends PlanResult>(
    build: (group: PlanGroup<K, Member>) => Result,
  ): Promise<Authored<Result>>;
  readonly group: {
    readonly visibility: {
      assign(args: { targetGroupId: PlanToken; visible: boolean }): Promise<Authored<PlanToken>>;
    };
  };
};

export async function opened<S, K extends ContainerKind = ContainerKind, Member = FieldValue<S>>(
  store: Store<NativeStore>,
  address: MergeFieldAddress,
  observe?: (update: ArrayBuffer, committed: CommitResult) => unknown,
  signals?: FieldSignals,
  options?: CommitOptions,
): Promise<Opened<S, K, Member>> {
  // The handle hears its own commits, as a runtime's store changes reach an open handle.
  const listeners = new Set<(commit: Commit) => void>();
  const field = await Field.open<S, K, Member>(store.merge, address, {
    committed: (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    ...signals,
  });
  const edits = new Edits(
    store,
    { table: address.table, rowId: address.rowId, field: address.field },
    address.kind,
    options,
    async (update, committed) => {
      const change = Change.wholesale([address.table]);
      for (const listener of listeners) listener({ change, source: "local" });
      await observe?.(update, committed);
    },
  );
  // The plan's root is the address's kind, which `K` names for the handle; the plan checks it.
  const author = edits.author.bind(edits) as Opened<S, K, Member>["author"];
  const group = {
    visibility: {
      assign: ({ targetGroupId, visible }: { targetGroupId: PlanToken; visible: boolean }) =>
        edits.visibility(targetGroupId, visible),
    },
  };
  return Object.assign(field, { author, group });
}

/**
 * A field's read handle whose edits reach the deployment first, as a device's replicated mutation
 * does: each group is drafted, handed to `deliver`, and lands in this store as a pulled group only
 * once `deliver` resolves, so a group the deployment or the application refuses lands nowhere and
 * spends nothing.
 */
export async function delivered<S, K extends ContainerKind = ContainerKind, Member = FieldValue<S>>(
  store: Store<NativeStore>,
  address: MergeFieldAddress,
  deliver: (update: ArrayBuffer) => unknown,
  port: MergeFieldPort = store.merge,
): Promise<Opened<S, K, Member>> {
  const listeners = new Set<(commit: Commit) => void>();
  const field = await Field.open<S, K, Member>(port, address, {
    committed: (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
  });
  const at = { table: address.table, rowId: address.rowId, field: address.field };
  const edits = new Edits(store, at, address.kind);
  const landed = async <Result>(authored: Authored<Result>): Promise<Authored<Result>> => {
    await deliver(authored.update.slice(0));
    land(store, at, address.kind, authored.update);
    const change = Change.wholesale([address.table]);
    for (const listener of listeners) listener({ change, source: "local" });
    return authored;
  };
  const author: Opened<S, K, Member>["author"] = async (build) =>
    // The plan's root is the address's kind, which `K` names for the handle; the plan checks it.
    await landed(await edits.draft(build as never));
  const group = {
    visibility: {
      assign: async ({ targetGroupId, visible }: { targetGroupId: PlanToken; visible: boolean }) =>
        await landed(await edits.draftVisibility(targetGroupId, visible)),
    },
  };
  return Object.assign(field, { author, group });
}
