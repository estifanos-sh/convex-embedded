import type { TransactionMetrics } from "convex/server";
import { type Infer, type Value, v } from "convex/values";

import type { Room } from "../room";
import { Matched } from "../../server/matched";
import { Respelled as Names } from "../../server/respelled";
import { Cells } from "../../lib/cells";
import { Rows } from "../../lib/rows";
import type { MutationCtx } from "../server";
import type { Admissions } from "../sequenced/admissions";
import type { HeldAnswer } from "../sequenced/answers";
import { ensureKind, kindValidator } from "./kind";
import { type Prepared, type Preparation, Push, type SeededField } from "./push";
import { framedValidator, Patched } from "./patched";
import type { Entered } from "./source";
import { Stale } from "./stale";
import { digest, versionValidator } from "./version";
import {
  type HeldCall,
  cellFields,
  heldFieldValidator,
  landedValidator,
  type HeldValue,
  type HostedRow,
  type Pushed,
  type Wrote,
} from "../../server/batch";
import { hostedError } from "../../lib/error";
import { Paged, pagedValidator } from "../../server/paged";
import { type Kind, emptyValue } from "../../sequence/schema";
import type {
  Born,
  Entrusted,
  Hold,
  Prepared as Carried,
  Settled,
} from "../../../../../docs/spec/fields/log.yaml";
import type { Cut, Versioned } from "../../../../../docs/spec/fields/merge.yaml";
import type { Respelled } from "../../../../../docs/spec/fields/lineage.yaml";
import type { Ranged } from "../../../../../docs/spec/runtime/limits/transactions.yaml";
import type { Usage } from "../../lib/limit";
import { Meter } from "../meter";

type Held = Pick<Pushed, "counter" | "held">;

/** {@link Carried}, {@link Respelled} */
export const leftValidator = () =>
  v.union(
    v.object({ kind: v.literal("removed") }),
    v.object({ kind: v.literal("unwritten") }),
    v.object({
      kind: v.literal("wrote"),
      digest: v.string(),
      value: v.optional(v.any()),
      spelled: v.optional(v.string()),
      names: v.optional(v.literal(true)),
      restored: v.optional(v.literal(true)),
    }),
  );
export type Left = Infer<ReturnType<typeof leftValidator>>;

/** {@link Hold} */
export const placeValidator = () =>
  v.object({
    field: v.string(),
    table: v.string(),
    rowId: v.string(),
    name: v.string(),
    kind: kindValidator(),
    row: v.object({
      value: v.any(),
      digest: v.string(),
      entry: v.optional(versionValidator()),
      entries: v.optional(v.any()),
      bytes: v.number(),
      rest: v.number(),
      present: v.boolean(),
      room: v.optional(v.string()),
      /** docs/spec/fields/log.yaml, Collected */
      gone: v.optional(v.array(v.string())),
      framed: framedValidator(),
    }),
  });
export type Place = Infer<ReturnType<typeof placeValidator>>;

/** {@link Carried} */
export const heldLeftValidator = () =>
  v.object({
    ...heldFieldValidator().fields,
    left: leftValidator(),
  });
export type HeldLeft = Infer<ReturnType<typeof heldLeftValidator>>;

/** {@link Settled}, {@link Versioned} */
export const enteredValidator = () =>
  v.object({
    ...cellFields(),
    value: v.optional(v.any()),
    version: versionValidator(),
    present: v.boolean(),
    kind: kindValidator(),
  });

export const headsAnswerValidator = () =>
  v.object({
    landed: pagedValidator(landedValidator()),
    entered: pagedValidator(enteredValidator()),
  });

/** {@link Ranged} */
export interface Owes {
  bytes?: number;
  versions?: number;
  added: number;
  readonly values: Map<string, Value>;
}

/** {@link Carried}, {@link Hold} */
export class Heads {
  readonly #push: Push;
  readonly #rows = new Map<string, Place["row"]>();
  readonly #kinds = new Rows<Kind>();
  readonly #at = new Cells<string>();
  readonly #placed = new Rows<{ name: string; kind: Kind; row: Place["row"] }[]>();

  constructor(
    ctx: MutationCtx,
    call: HeldCall,
    places: readonly Place[],
    held: readonly SeededField[],
    private readonly born: Rows<true>,
    room: Room,
  ) {
    for (const { table, rowId, name, kind, field, row } of places) {
      this.#kinds.set(table, name, ensureKind(kind));
      this.#rows.set(field, row);
      this.#at.set(table, rowId, name, field);
      if (row.gone === undefined && !born.has(table, rowId))
        this.#placed.group(table, rowId, { name, kind: ensureKind(kind), row });
    }
    this.#push = new Push(
      new Stale(ctx, this.#rows, this.#kinds, room, places),
      {
        writer: call.writer,
        members: [],
        whole: call.whole,
      },
      places.map(({ field, table, rowId, name }) => ({ field, table, rowId, name })),
      held,
      born,
    );
  }

  /** {@link Behind} */
  async begin(metrics: TransactionMetrics): Promise<void> {
    await this.#push.begin(metrics);
  }

  /** {@link Entrusted} */
  argued(record: Held): NonNullable<Held["held"]> {
    return (record.held ?? []).filter(
      ({ field, argument }) => argument !== undefined && this.#rows.get(field)?.present === true,
    );
  }

  /** {@link Carried} */
  async prepare(
    record: Held,
    hosted: (id: string) => string | undefined,
    admissions: Admissions,
  ): Promise<Preparation> {
    return await this.#push.prepare(record, hosted, admissions);
  }

  reject(record: Held): ReturnType<Push["reject"]> {
    return this.#push.reject(record);
  }

  /** {@link Cut}, {@link Born} */
  async hosted(
    hosted: readonly HostedRow[],
    record: number,
    local: (id: string) => string | undefined,
  ): Promise<void> {
    const rows = hosted.map((row) => ({
      ...row,
      field: this.#at.get(row.table, local(row.rowId) ?? row.rowId, row.name) ?? row.field,
    }));
    for (const { field, value } of rows) {
      const row = this.#rows.get(field);
      if (row === undefined) continue;
      row.value = value;
      row.digest = digest(value);
      row.present = true;
    }
    await this.#push.hosted(rows, record);
  }

  /** {@link Carried} */
  async judge(
    record: Held,
    prepared: readonly Prepared[],
    held: readonly HeldLeft[],
    wrote: readonly { table: string; rowId: string }[],
    hosted: (id: string) => string | undefined,
  ): Promise<{ verdicts: HeldAnswer[]; agreed: boolean }> {
    for (const entry of held) {
      const row = this.#rows.get(entry.field);
      if (row === undefined) continue;
      row.present =
        entry.left.kind === "removed" ? false : entry.left.kind === "wrote" || row.present;
      if (entry.left.kind !== "removed" || !this.born.has(entry.table, entry.rowId)) continue;
      const kind = this.#kinds.get(entry.table, entry.name);
      if (kind === undefined)
        throw hostedError("EMBEDDED_INVARIANT", `${entry.table}.${entry.name} is held`);
      row.value = emptyValue(kind) ?? null;
      row.digest = digest(row.value);
    }
    this.#push.written(wrote);
    const entries = new Cells<{ entry: HeldLeft; at: number }>();
    for (const [at, entry] of held.entries())
      entries.set(entry.table, entry.rowId, entry.name, { entry, at });
    const verdicts = await this.#push.judge(
      record,
      (place) => {
        const rowId = hosted(place.rowId) ?? place.rowId;
        const found = entries.get(place.table, rowId, place.name);
        const head = found === undefined ? undefined : prepared[found.at];
        return found === undefined || head === undefined
          ? undefined
          : Heads.#wrote(found.entry, head);
      },
      hosted,
    );
    let agreed = true;
    for (const [at, { field, left, emptied }] of held.entries())
      agreed &&= emptied !== true && (await this.#agrees(field, left, prepared[at], hosted));
    return { verdicts, agreed };
  }

  /** docs/spec/sync/push.yaml, Refused */
  async #agrees(
    field: string,
    left: Left,
    head: Prepared | undefined,
    hosted: (id: string) => string | undefined,
  ): Promise<boolean> {
    switch (left.kind) {
      case "removed":
        return false;
      case "unwritten":
        return true;
      case "wrote":
        return (
          left.digest === head?.digest || left.digest === digest(await this.shown(field, hosted))
        );
    }
  }

  /** {@link Hold}, {@link Respelled} */
  async shown(field: string, hosted: (id: string) => string | undefined): Promise<Value> {
    return new Names(hosted).written(await this.#push.shown(field));
  }

  holds(table: string, rowId: string, name?: string): boolean {
    const placed = this.#placed.get(table, rowId);
    return name === undefined
      ? placed !== undefined
      : placed?.some((each) => each.name === name) === true;
  }

  /** {@link Ranged} */
  owe(rows: Rows<Owes>): void {
    for (const [table, rowId, owes] of rows.entries())
      for (const { name, row } of this.#placed.get(table, rowId) ?? []) {
        const { framed } = row;
        const value = owes.values.get(name);
        owes.bytes ??= framed.base;
        row.framed = {
          ...framed,
          base: owes.bytes + owes.added,
          versions: owes.versions ?? framed.versions,
          ...(value === undefined ? {} : { stored: Patched.bytes(name, value) }),
          owed: true,
        };
      }
  }

  /** {@link Ranged} */
  #rendered(entered: readonly Entered[]): Partial<Usage> {
    const patched = new Patched();
    const folds = new Cells<Entered>();
    for (const each of entered) folds.set(each.table, each.rowId, each.name, each);
    let owed: Partial<Usage> = {};
    for (const [table, rowId, fields] of this.#placed.entries())
      for (const { name, kind, row } of fields) {
        const each = folds.get(table, rowId, name);
        const shown = each?.value !== undefined;
        owed = Meter.plus(
          owed,
          patched.add(
            {
              name,
              kind,
              value: row.value,
              entry: each?.version ?? row.entry,
              // docs/spec/fields/log.yaml, Removed
              restored:
                !shown && (each !== undefined || (!row.present && row.framed.absent !== true)),
              framed: row.framed,
            },
            each === undefined ? { kind: "idle" } : { ...each, kind: "folded", shown },
          ),
        );
      }
    return owed;
  }

  /** {@link Hold} */
  async log(
    admissions: Admissions,
    identity: string | undefined,
    owed: Partial<Usage> = {},
  ): Promise<Infer<ReturnType<typeof headsAnswerValidator>> & { owed: Partial<Usage> }> {
    const { landed, entered } = await this.#push.log(admissions, identity, owed);
    return {
      landed: Paged.encode(landed),
      entered: Paged.encode([...entered]),
      owed: Meter.plus(owed, this.#rendered(entered)),
    };
  }

  /** {@link Born} */
  left(leaving: readonly HeldValue[], local: (id: string) => string | undefined): void {
    for (const { table, rowId, name, value } of leaving) {
      if (!this.born.has(table, rowId)) continue;
      const field = this.#at.get(table, local(rowId) ?? rowId, name);
      const row = field === undefined ? undefined : this.#rows.get(field);
      if (row === undefined) continue;
      row.value = value;
      row.digest = digest(value);
      row.present = true;
    }
  }

  /** {@link Carried}, {@link Respelled} */
  static #wrote(
    this: void,
    { table, rowId, name, left }: HeldLeft,
    head: { digest: string; unminted?: string; spelled?: string; moved?: true },
  ): Wrote {
    const place = { table, rowId, name };
    switch (left.kind) {
      case "removed":
        return place;
      case "unwritten":
        return {
          ...place,
          unwritten: true,
          ...(head.moved === true ? { kept: true as const } : {}),
        };
      case "wrote":
        switch (Matched.decode(left, head)) {
          case "kept":
            return place;
          case "unminted":
            return { ...place, unminted: true };
          case "respelled":
            return { ...place, respelled: left.digest };
          case undefined:
            if (left.value === undefined)
              throw hostedError("EMBEDDED_INVARIANT", "a held write its run sent no value of");
            return {
              ...place,
              written: left.value,
              ...(left.restored === true ? { restored: true as const } : {}),
            };
        }
    }
  }
}
