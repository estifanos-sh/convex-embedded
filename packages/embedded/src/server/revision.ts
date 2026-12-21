import type { FunctionReference, GenericDataModel, GenericMutationCtx } from "convex/server";
import { hostedError } from "../lib/error";

import { revisionAddress } from "../lib/hash";
import { Value } from "../client/value";
import { record } from "../lib/record";
import type { Capture } from "./capture";
import type { Installation } from "./installation";
import { projectRevision } from "./query";
import { type Checkpoint, Locator } from "../component/viewed";
import type {
  Made,
  Derived,
  Replayed as ReplayedLaw,
  Restore,
  Scope,
} from "../../../../docs/spec/mutations/revisions.yaml";

type Replayed = {
  readonly take: (sought: Locator) => Promise<Checkpoint | undefined>;
  readonly mutationTime: number;
  readonly mutationId: string;
};
export type MutationRef = FunctionReference<
  "mutation",
  "public" | "internal",
  Record<string, unknown>,
  unknown,
  string | undefined
>;
type Ctx = Pick<GenericMutationCtx<GenericDataModel>, "runMutation" | "runQuery">;

type RevisionRow = {
  table: string;
  rowId: string;
  deleted: boolean;
  value?: Record<string, unknown>;
  scope?: string;
};

/** {@link Made} */
export class RevisionCapture {
  readonly #named = new Map<number, { ordinal: number; revId: string }>();
  #nextNamed = 0;

  constructor(
    private readonly capture: Capture,
    private readonly ctx: Ctx,
    private readonly installation: Installation,
    private readonly replay: Replayed | null,
  ) {}

  private readonly inspect: (
    ref: FunctionReference<"query", "public" | "internal", Record<string, unknown>, unknown>,
    args: Record<string, unknown>,
  ) => Promise<unknown> = (ref, args) => this.ctx.runQuery(ref, args);

  private readonly invoked = async (ref: MutationRef, args: Record<string, unknown>) => {
    try {
      return await this.ctx.runMutation(ref, args);
    } finally {
      this.capture.clearMaterialized();
    }
  };

  async call(path: string, ref: MutationRef, args: Record<string, unknown>): Promise<unknown> {
    const operation = /\/rev\/(\w+)$/.exec(path)?.[1];
    if (operation === "create" || operation === "retain") {
      const requested = this.row(args);
      if (operation === "create" && !same(await this.current(args), requested)) {
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          "rev.create must match the document visible in the current transaction.",
        );
      }
      const slot = await this.captured(operation, requested);
      const replay = this.replayed();
      const revId = await this.addressed(requested);
      if (slot !== undefined) this.#name(slot.ordinal, revId);
      const { value: _value, ...rest } = args;
      return this.project(
        await this.invoked(
          replay && operation === "create" ? this.installation.component.rev.create : ref,
          { ...rest, ...requested, revId, ...(replay ? { replay } : {}) },
        ),
      );
    }
    if (operation !== "restore") return await this.invoked(ref, args);
    /** {@link Restore} */
    const displaced = await this.current(args);
    const slot = await this.captured("retain", displaced);
    const replay = this.replayed();
    const carried = await this.carried(args);
    const target =
      carried ??
      record(this.project(await this.inspect(this.installation.component.rev.get, args)));
    if (target === undefined) throw hostedError("EMBEDDED_INVALID_ARGUMENT", "Revision not found.");
    if (!same(displaced, this.row(target))) {
      const revId = await this.addressed(displaced);
      if (slot !== undefined) this.#name(slot.ordinal, revId);
      await this.invoked(this.installation.component.rev.retain, {
        ...displaced,
        origin: "displaced",
        revId,
        ...(replay ? { replay } : {}),
      });
    }
    /** {@link ReplayedLaw} */
    const restored = this.project(carried ?? (await this.invoked(ref, args)));
    if (record(record(restored)?.value) !== undefined)
      this.capture.restore(String(args.table), String(args.rowId));
    return restored;
  }

  /** {@link ReplayedLaw} */
  private async carried(
    args: Record<string, unknown>,
  ): Promise<Record<string, unknown> | undefined> {
    const taken = await this.captured(
      "restore",
      { table: String(args.table), rowId: String(args.rowId), deleted: false },
      String(args.revId),
    );
    return taken?.operation === "restore"
      ? { ...taken.revision, table: args.table, rowId: args.rowId }
      : undefined;
  }

  #name(ordinal: number, revId: string): void {
    this.#named.set(this.#nextNamed++, { ordinal, revId });
  }

  get counters(): { named: number } {
    return { named: this.#nextNamed };
  }

  answer(): Array<{ ordinal: number; id: string; checkpoint: number }> {
    return [...this.#named].map(([at, { ordinal, revId }]) => ({
      ordinal: at,
      id: revId,
      checkpoint: ordinal,
    }));
  }

  hold({ named }: { named: number }): void {
    this.#nextNamed = named;
  }

  absorb(named: ReadonlyArray<{ ordinal: number; id: string; checkpoint: number }>): void {
    for (const { ordinal, id, checkpoint } of named)
      this.#named.set(ordinal, { ordinal: checkpoint, revId: id });
  }

  private project(result: unknown): unknown {
    return projectRevision(this.installation.tableNames, result);
  }

  private row(args: Record<string, unknown>): RevisionRow {
    const table = String(args.table);
    if (!this.installation.tableNames.includes(table)) {
      throw hostedError(
        "EMBEDDED_UNSUPPORTED",
        `Replicated functions cannot access revisions for non-replicated table ${table}.`,
      );
    }
    const deleted = args.deleted === true;
    const value = deleted ? undefined : record(args.value);
    /** {@link Scope} */
    const scope = value?.[this.installation.scopes[table] ?? ""];
    return {
      table,
      rowId: String(args.rowId),
      deleted,
      ...(value === undefined ? {} : { value }),
      ...(typeof scope === "string" ? { scope } : {}),
    };
  }

  private async current(args: Record<string, unknown>): Promise<RevisionRow> {
    const table = String(args.table);
    const rowId = String(args.rowId);
    const current = await this.capture.visible(table, rowId);
    if (current === null) return { table, rowId, deleted: true };
    const { _id, _creationTime, ...value } = current;
    return this.row({ table, rowId, deleted: false, value });
  }

  private replayed(): { createdAt: number; mutationId: string } | undefined {
    return this.replay
      ? { createdAt: this.replay.mutationTime, mutationId: this.replay.mutationId }
      : undefined;
  }

  /** {@link Derived} */
  private async addressed(row: RevisionRow): Promise<string> {
    const named = await this.capture.lineages.row(row.table, row.rowId, row.value);
    return revisionAddress({
      table: row.table,
      lineage: named.id,
      deleted: row.deleted,
      value: named.value,
    });
  }

  /** {@link Made} */
  named(): Array<{ ordinal: number; revId: string }> {
    return [...this.#named].sort(([a], [b]) => a - b).map(([, named]) => named);
  }

  /** {@link Made} */
  private async captured(
    operation: Checkpoint["operation"],
    { table, rowId }: RevisionRow,
    revId?: string,
  ): Promise<Checkpoint | undefined> {
    if (this.replay === null) return undefined;
    const place = operation === "restore" ? undefined : this.capture.ledger.place(rowId);
    const checkpoint = await this.replay.take(
      new Locator({
        operation,
        table,
        rowId,
        ...(place === undefined ? {} : { place }),
        ...(revId === undefined ? {} : { revId }),
      }),
    );
    if (checkpoint !== undefined && checkpoint.rowId !== rowId)
      this.capture.lineages.inserted(table, rowId, checkpoint.rowId);
    return checkpoint;
  }
}

function same(left: RevisionRow, right: RevisionRow): boolean {
  return (
    left.table === right.table &&
    left.rowId === right.rowId &&
    left.deleted === right.deleted &&
    (left.deleted || Value.equal(left.value, right.value))
  );
}
