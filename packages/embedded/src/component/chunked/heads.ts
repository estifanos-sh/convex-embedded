import { type Infer, v } from "convex/values";

import type { MutationCtx } from "../server";
import { heldAnswerValidator, type HeldAnswer } from "../sequenced/answers";
import { ensureKind, kindValidator } from "./kind";
import { Push } from "./push";
import { Stale } from "./stale";
import { Unpushed } from "./unpushed";
import { versionValidator } from "./version";
import { heldFieldValidator, landedValidator, type Wrote } from "../../server/batch";
import { hostedError } from "../../lib/error";
import { Paged, pagedValidator } from "../../server/paged";
import type { Kind } from "../../sequence/schema";
import type { Prepared as Carried, Hold, Woken } from "../../../../../docs/spec/fields/log.yaml";
import type { Versioned } from "../../../../../docs/spec/fields/merge.yaml";
import type { Respelled } from "../../../../../docs/spec/fields/lineage.yaml";

const rowValidator = () => v.object({ table: v.string(), rowId: v.string() });

/** What a record's handler left of a held field it names, as its run read it ({@link Carried}):
 * the kind's empty value its record authored, nothing, or a value by its digest, the value itself
 * only where it is not the record's declared argument; `spelled`, the digest of the value with each
 * id spelled as its device minted it, where that is another ({@link Respelled}). */
const leftValidator = () =>
  v.union(
    v.object({ kind: v.literal("removed") }),
    v.object({ kind: v.literal("unwritten"), lifted: v.optional(v.literal(true)) }),
    v.object({
      kind: v.literal("wrote"),
      digest: v.string(),
      value: v.optional(v.any()),
      spelled: v.optional(v.string()),
      names: v.optional(v.literal(true)),
      restored: v.optional(v.literal(true)),
    }),
  );

/** A push's held fields as its run hands them to `fields.push`: each row as the run read it,
 * each record's held entries with what its handler declared and left. */
export const headsValidator = () =>
  v.object({
    writer: v.string(),
    forget: v.array(v.string()),
    whole: v.boolean(),
    identity: v.optional(v.string()),
    places: pagedValidator(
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
          gone: v.optional(v.literal(true)),
          framed: v.object({
            row: v.string(),
            base: v.number(),
            stored: v.number(),
            absent: v.optional(v.literal(true)),
          }),
        }),
      }),
    ),
    born: pagedValidator(rowValidator()),
    spelled: pagedValidator(v.object({ id: v.string(), lineage: v.string() })),
    after: v.object({ bytesWritten: v.number(), documentsWritten: v.number() }),
    records: v.array(
      v.object({
        counter: v.number(),
        argued: v.optional(v.literal(true)),
        wrote: pagedValidator(rowValidator()),
        held: pagedValidator(
          v.object({
            ...heldFieldValidator().fields,
            declared: v.optional(v.string()),
            left: leftValidator(),
          }),
        ),
      }),
    ),
  });
export type HeadsArgs = Infer<ReturnType<typeof headsValidator>>;

/** What `fields.push` answers of a push's held fields: each record's verdicts, each field born in
 * the call, the rows whose settle the run wakes ({@link Woken}) and each fold its run writes into its
 * row ({@link Versioned}). */
export const headsAnswerValidator = () =>
  v.object({
    records: v.array(
      v.object({ counter: v.number(), held: pagedValidator(heldAnswerValidator()) }),
    ),
    landed: pagedValidator(landedValidator()),
    woken: pagedValidator(rowValidator()),
    entered: pagedValidator(
      v.object({
        table: v.string(),
        rowId: v.string(),
        name: v.string(),
        value: v.optional(v.any()),
        version: versionValidator(),
        present: v.boolean(),
        kind: kindValidator(),
      }),
    ),
  });
export type HeadsAnswer = Infer<ReturnType<typeof headsAnswerValidator>>;

type Entry = HeadsArgs["records"][number]["held"][number][number];

/** {@link Carried}, {@link Hold}: a push's held fields in its one crossing, each record prepared on
 * `S` read stale, its declared arguments held to `render(S + ops)`, judged by what its handler
 * left, and the call's records held and logged. */
export class Heads {
  constructor(
    private readonly ctx: MutationCtx,
    private readonly args: HeadsArgs,
  ) {}

  async run(): Promise<HeadsAnswer> {
    const { args } = this;
    const places = Paged.decode(args.places);
    const kinds = new Map<string, Kind>();
    for (const { table, name, kind } of places)
      kinds.set(`${table}\u0000${name}`, ensureKind(kind));
    const spelled = new Map(Paged.decode(args.spelled).map(({ id, lineage }) => [id, lineage]));
    const hosted = (id: string): string | undefined => spelled.get(id);
    const carried = args.records.map(({ counter, argued, wrote, held }) => ({
      counter,
      ...(argued === undefined ? {} : { argued }),
      wrote: Paged.decode(wrote),
      held: Paged.decode(held),
    }));
    const push = new Push(
      new Stale(this.ctx, new Map(places.map(({ field, row }) => [field, row])), kinds),
      { writer: args.writer, forget: args.forget, members: [], whole: args.whole },
      places.map(({ field, table, rowId, name }) => ({ field, table, rowId, name })),
      carried.map(({ held }) => held),
      new Set(Paged.decode(args.born).map(({ table, rowId }) => `${table}\u0000${rowId}`)),
    );
    const records: HeadsAnswer["records"] = [];
    for (const record of carried) {
      const prepared = await push.prepare(record, hosted);
      if (prepared.kind === "refused") {
        const { error, held } = push.reject(record);
        throw Unpushed.encode({ kind: "refused", counter: record.counter, error, held });
      }
      const argued = record.held.flatMap((entry, at) => {
        const head = prepared.held[at];
        if (head?.argument === undefined || entry.declared === undefined) return [];
        const declared = entry.declared;
        return [head.digest, head.unminted, head.spelled].includes(declared)
          ? []
          : [{ argument: head.argument, value: head.expected ?? null }];
      });
      if (argued.length > 0)
        throw Unpushed.encode(
          record.argued === true
            ? {
                kind: "refused",
                counter: record.counter,
                error: {
                  code: "EMBEDDED_REJECTED",
                  reason: "its declared arguments are not its held fields' render again",
                },
                held: record.held.map((): HeldAnswer => ({
                  verdict: "refused",
                  code: "EMBEDDED_REJECTED",
                })),
              }
            : { kind: "argued", counter: record.counter, values: argued },
        );
      push.written(record.wrote);
      const entries = new Map(
        record.held.map(
          (entry, at) =>
            [`${entry.table}\u0000${entry.rowId}\u0000${entry.name}`, { entry, at }] as const,
        ),
      );
      records.push({
        counter: record.counter,
        held: Paged.encode(
          await push.judge(
            record,
            (place) => {
              const found = entries.get(`${place.table}\u0000${place.rowId}\u0000${place.name}`);
              const head = found === undefined ? undefined : prepared.held[found.at];
              return found === undefined || head === undefined
                ? undefined
                : Heads.#wrote(found.entry, head);
            },
            hosted,
          ),
        ),
      });
    }
    const { landed, woken, entered } = await push.log(args.identity, args.after);
    return {
      records,
      landed: Paged.encode(landed),
      woken: Paged.encode(woken),
      entered: Paged.encode([...entered]),
    };
  }

  /** {@link Carried}: what the handler left of a field, judged by `render(S + ops)`'s digest, its
   * unminted form's and ({@link Respelled}) its spelled form's. */
  static #wrote(
    this: void,
    { table, rowId, name, left }: Entry,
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
          ...(left.lifted === true ? { seated: true as const } : {}),
          ...(head.moved === true ? { kept: true as const } : {}),
        };
      case "wrote": {
        const at = left.digest;
        if (at === head.digest) return place;
        if (at === head.unminted) return { ...place, unminted: true };
        if ((left.spelled ?? at) === (head.spelled ?? head.digest) && left.names !== true)
          return { ...place, respelled: at };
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
