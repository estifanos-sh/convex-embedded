import { ConvexError, type Value } from "convex/values";

import { Addressed } from "./addressed";
import { Lineage } from "../sequenced/lineage";
import {
  Admit,
  type Cause,
  type Event,
  type Fielded,
  type Prep,
  type Stepped,
  type Wrote as Left,
} from "./admit";
import type { Kept } from "./applied";
import type { Further } from "./further";
import type { Doc } from "../server";
import { Folds as Chunked } from "./folds";
import { Head } from "./head";
import { Judged } from "../sequenced/judged";
import { type Admitted, Log, type Entry, type Logged as Admission } from "./log";
import { type Logged, Records, writerTie } from "./records";
import { type Snap, Snapshot, spelled } from "./snapshot";
import { FIRST, type Pair, type Version, digest } from "./version";
import type { Edited } from "../../sequence/chunk/fold";
import { Row } from "../../sequence/chunk/op";
import { equalValues } from "../../sequence/values";
import type { Kind } from "../../sequence/schema";
import { hostedError } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import type { Usage } from "../../lib/limit";
import type { Bare, HeldVerdicts, Refused } from "../sequenced/answers";
import { compare } from "../../lib/compare";
import type {
  HeldAnswer,
  HeldCall,
  HeldField,
  HostedRow,
  Pushed as Sent,
  Wrote,
} from "../../server/batch";
import type { Landed } from "../../server/batch";
import type { Wake } from "../../server/settles";
import { HeldKind } from "../../server/held";
import { Transport } from "../../server/transport";
import { record as recordOf } from "../../lib/record";
import { Unminted } from "../../server/unminted";
import { Respelled as Names } from "../../server/respelled";
import { Paged } from "../../server/paged";
import type { Checked, Entered, Holds as Holding, Place, Source, Start } from "./source";
import { Unpushed } from "./unpushed";
import type {
  Adopted,
  Applied,
  Behind,
  Born,
  Faithful,
  Hold,
  Inserted,
  Prepared as Carried,
  Rekeyed,
  Removed,
  Unlanded,
  Woken,
} from "../../../../../docs/spec/fields/log.yaml";
import type {
  Cut as CutLaw,
  Holds,
  Turn,
  Verdicts,
} from "../../../../../docs/spec/fields/merge.yaml";
import type { Resent } from "../../../../../docs/spec/sync/reclaim.yaml";
import type { Respelled } from "../../../../../docs/spec/fields/lineage.yaml";
import type { Commands } from "../../../../../docs/spec/fields/kinds.yaml";
import type { Seated as SeatedLaw } from "../../../../../docs/spec/mutations/nested.yaml";
import type { Runs as RunsLaw } from "../../../../../docs/spec/mutations/replay.yaml";
import type { Patch } from "../../../../../docs/spec/mutations/revisions.yaml";
import type { Replay } from "../../../../../docs/spec/runtime/limits/transactions.yaml";

/** {@link Carried} */
export interface Prepared {
  readonly table: string;
  readonly rowId: string;
  readonly name: string;
  readonly read?: Value;
  readonly argument?: string;
  readonly expected?: Value;
  readonly digest: string;
  /** {@link Unminted} */
  readonly unminted?: string;
  /** {@link Respelled} */
  readonly spelled?: string;
  readonly moved?: true;
  /** {@link RunsLaw} */
  readonly after?: number;
  readonly left?: true;
  /** {@link Born}, {@link Inserted} */
  readonly born?: true;
  /** {@link SeatedLaw} */
  readonly row?: string;
  /** {@link Removed} */
  readonly emptied?: true;
}

export type Preparation =
  | { readonly kind: "ready"; readonly held: readonly Prepared[] }
  | { readonly kind: "refused" };

type Pushed = Pick<Sent, "counter" | "held">;

interface Held {
  readonly place: Place;
  readonly kind: Kind;
  readonly checked: {
    readonly value: Value;
    readonly entry?: Version;
    readonly snap: Snap;
    readonly bytes: number;
  };
  readonly stored?: true;
  head: Head;
  shown?: Value;
  start: Start;
  /** {@link Born} */
  row: string;
  /** {@link SeatedLaw} */
  physical?: string;
  /** {@link Hold} */
  wrote?: true;
  /** {@link Resent} */
  readonly logged: (Logged & { readonly record: number })[];
  digested?: { readonly value: Value; readonly digest: string };
  /** {@link Unlanded} */
  readonly pending: {
    readonly counter: number;
    readonly record: number;
    readonly ops: readonly Edited[];
    readonly prepared: Prepared;
    readonly expected: Value;
    readonly unkeyed?: true;
  }[];
  /** {@link Respelled} */
  stage: { kind: "applied"; ahead: number } | { kind: "unapplied" };
  pair?: Pair;
  /** {@link Applied} */
  base?: { readonly kept: Pick<Kept, "docs" | "bytes">; readonly logged: number };
  moved: boolean;
  named?: number;
  handed?: number;
  /** {@link Carried} */
  wide?: number;
}

type Viewed = Checked["fields"][number] & { readonly current: boolean };

export interface Written {
  readonly table: string;
  readonly rowId: string;
  readonly lineage: string;
}

const stored = (bytes: Uint8Array): ArrayBuffer => new Uint8Array(bytes).buffer;

type Line = Entry["rows"][number];

/** {@link Respelled} */
interface Taken {
  readonly wrote: Left;
  readonly next: Value | undefined;
  readonly respelled: boolean;
}

export class Push {
  readonly #fields = new Map<string, Held>();
  readonly #edits = new Map<string, Edited[]>();
  readonly #ops = new Map<string, ArrayBuffer[]>();
  readonly #verdicts: { counter: number; held: HeldAnswer[] }[] = [];
  #viewed: { readonly fields: Map<string, Viewed>; readonly writer: Snap } | undefined;
  readonly #causes = new Map<number, string>();
  readonly #admits = new Map<number, Admit>();
  readonly #rows = new Map<string, Set<string>>();
  readonly #named = new Set<Held>();
  readonly #dirty = new Set<Held>();
  readonly #tables = new Map<string, number>();
  readonly #furthered = new Map<string, readonly Doc<"chunkBodies">[]>();
  /** {@link CutLaw} */
  readonly #hosted = new Map<string, (HostedRow & { readonly record: number })[]>();

  constructor(
    private readonly source: Source,
    private readonly call: HeldCall,
    private readonly places: readonly Place[],
    held: readonly (readonly HeldField[])[],
    private readonly born: ReadonlySet<string> = new Set(),
  ) {
    const own = writerTie(call.writer);
    for (const entries of held)
      for (const entry of entries) {
        const edits = entry.rows.map(({ address, row }) => ({
          address,
          ops: Row.decode(new Uint8Array(row), Row.OWN, own).ops,
        }));
        this.#edits.set(Push.#key(entry.field, entry.counter), edits);
        const ops = this.#ops.get(entry.field) ?? [];
        ops.push(stored(Addressed.encode(edits, own)));
        this.#ops.set(entry.field, ops);
      }
  }

  /** {@link Behind}, {@link Carried} */
  static places(
    this: void,
    kinds: ReadonlyMap<string, ReadonlyMap<string, Kind>>,
    named: readonly Place[],
    rows: readonly Written[],
  ): Place[] {
    const out = new Map<string, Place>();
    for (const place of named) {
      const key = Push.#at(place.table, place.rowId, place.name);
      if (!out.has(key)) out.set(key, place);
    }
    for (const { table, rowId, lineage } of new Map(
      rows.map((row) => [`${row.table}\u0000${row.rowId}`, row] as const),
    ).values())
      for (const [name, kind] of kinds.get(table) ?? []) {
        const key = Push.#at(table, rowId, name);
        if (HeldKind.decode(kind) !== undefined && !out.has(key))
          out.set(key, { field: Lineage.ref(table, lineage, name), table, rowId, name });
      }
    return [...out.values()];
  }

  static #at(this: void, table: string, rowId: string, name: string): string {
    return `${table}\u0000${rowId}\u0000${name}`;
  }

  #hold(holding: Held): void {
    const { table, rowId, field } = holding.place;
    this.#fields.set(field, holding);
    const key = `${table}\u0000${rowId}`;
    const fields = this.#rows.get(key) ?? new Set<string>();
    fields.add(field);
    this.#rows.set(key, fields);
    this.#move(holding);
  }

  #move(holding: Held): void {
    holding.moved = true;
    if (holding.named !== undefined) this.#dirty.add(holding);
  }

  static #key(this: void, field: string, counter: number): string {
    return `${field}\u0000${counter}`;
  }

  /** {@link Behind} */
  readonly #further: Further = {
    bodies: async (field, incs, version, address) => {
      const key = (inc: number): string =>
        [field, version.counter, version.nonce, inc, ...spelled(address)].join("\u0000");
      const unread = incs.filter((inc) => !this.#furthered.has(key(inc)));
      if (unread.length > 0) {
        const docs = await this.source.bodies(field, unread, version, address);
        if (docs === null) return undefined;
        const parts = new Map<number, Doc<"chunkBodies">[]>(unread.map((inc) => [inc, []]));
        for (const doc of docs) parts.get(doc.inc)?.push(doc);
        for (const [inc, held] of parts) this.#furthered.set(key(inc), held);
      }
      return incs.flatMap((inc) => this.#furthered.get(key(inc)) ?? []);
    },
  };

  /** {@link Born} */
  #born(place: Place): boolean {
    return this.born.has(`${place.table}\u0000${place.rowId}`);
  }

  /** {@link Born} */
  #bare(field: string, writer: Snap): Viewed {
    const { value, digest } = this.source.stored(field);
    return {
      value,
      digest,
      snap: Snapshot.join(Snapshot.born(field, this.call.writer, this.source.now), writer),
      bytes: 0,
      current: true,
    };
  }

  /** {@link Behind}, {@link Snapshot} */
  async admission(): Promise<Doc<"admissions"> | null> {
    return await new Snapshot((await this.#read()).writer).admission(this.call.writer);
  }

  async #read(): Promise<{ readonly fields: Map<string, Viewed>; readonly writer: Snap }> {
    if (this.#viewed !== undefined) return this.#viewed;
    const read = this.places.filter((place) => !this.#born(place));
    const checked = await this.source.check({
      writer: this.call.writer,
      whole: this.call.whole,
      fields: read.map((place) => ({ ...place, ops: this.#ops.get(place.field) ?? [] })),
    });
    const viewed = new Map<string, Viewed>();
    for (const [at, { field }] of read.entries()) {
      const each = checked.fields[at];
      if (each !== undefined)
        viewed.set(field, {
          ...each,
          snap: Snapshot.join(each.snap, checked.writer),
          current: true,
        });
    }
    this.#viewed = { fields: viewed, writer: checked.writer };
    return this.#viewed;
  }

  /** {@link Born} */
  async #open(held: Place, kind: Kind): Promise<Held> {
    const place = { field: held.field, table: held.table, rowId: held.rowId, name: held.name };
    const read = await this.#read();
    const checked = this.#born(place)
      ? this.#bare(held.field, read.writer)
      : read.fields.get(held.field);
    if (checked === undefined) throw hostedError("EMBEDDED_INVARIANT", "a held field unviewed");
    const asked = {
      field: held.field,
      kind,
      writer: this.call.writer,
      digest: checked.digest,
      ops: this.#ops.get(held.field) ?? [],
      ...(this.#born(place) ? { born: true } : {}),
    };
    const head = await Head.open(checked.snap, asked, kind, checked.value, this.#further);
    await Push.#folded(head, this.#hosted.get(held.field) ?? []);
    return {
      place,
      kind,
      checked: {
        value: checked.value,
        snap: checked.snap,
        bytes: checked.bytes,
        ...(checked.entry === undefined ? {} : { entry: checked.entry }),
      },
      stored: true,
      physical: checked.digest,
      head,
      start: this.#start(held.field, checked.snap),
      row: checked.digest,
      digested: { value: checked.value, digest: checked.digest },
      logged: [],
      pending: [],
      stage: { kind: "applied", ahead: 0 },
      moved: true,
    };
  }

  async #rebuild(holding: Held, kept: Held["pending"] = []): Promise<void> {
    const head = await this.#reopened(holding);
    for (const { ops } of kept) await Push.#applied(head, ops);
    holding.head = head;
    holding.shown = undefined;
    holding.pending.splice(0, holding.pending.length, ...kept);
    holding.stage = { kind: "applied" as const, ahead: 0 };
    this.#move(holding);
  }

  /** {@link Patch}, {@link Faithful} */
  async #faithful(
    holding: Held,
    ops: readonly Edited[],
    current: Value,
    written: Value,
    spelling: Names,
  ): Promise<boolean> {
    const parts = await this.source.kept(
      holding.place.field,
      holding.pair?.control ?? FIRST,
      holding.pair?.seed,
    );
    const undone = parts === undefined ? undefined : Chunked.undone(parts, this.call.writer);
    if (undone === undefined) return false;
    const head = await this.#reopened(holding, false);
    if ((await Push.#applied(head, ops)) !== undefined) return false;
    for (const { index, edits } of undone)
      if ((await Push.#applied(head, edits, index)) !== undefined) return false;
    const rendered = await head.render();
    return (
      equalValues(spelling.written(rendered), written) ||
      equalValues(new Unminted(holding.kind, current).written(rendered), written)
    );
  }

  #start(field: string, snap: Snap): Start {
    const rows = this.#hosted.get(field);
    const last = rows?.[rows.length - 1];
    if (last !== undefined) return { kind: "step", record: last.record };
    return snap.heads.length > 0 ? { kind: "snapshot" } : { kind: "unstarted" };
  }

  /** {@link CutLaw} */
  async hosted(rows: readonly HostedRow[], record: number): Promise<void> {
    for (const row of rows) {
      const kept = this.#hosted.get(row.field) ?? [];
      kept.push({ ...row, record });
      this.#hosted.set(row.field, kept);
      const holding = this.#fields.get(row.field);
      if (holding === undefined) continue;
      holding.start = { kind: "step", record };
      await this.#restore(holding);
      await Push.#folded(holding.head, [row]);
      holding.shown = undefined;
      this.#move(holding);
    }
  }

  static async #folded(this: void, head: Head, rows: readonly HostedRow[]): Promise<void> {
    for (const { writer, index, records } of rows)
      for (const record of Records.decode(records, writer).records) {
        const refused = await Push.#applied(head, Records.folded(record), index);
        if (refused !== undefined)
          throw hostedError("EMBEDDED_INVARIANT", "a hosted row its field's fold took refused");
      }
  }

  async #reopened(holding: Held, corrected = true): Promise<Head> {
    const { checked, place, kind, base } = holding;
    const head = await Head.open(
      checked.snap,
      {
        field: place.field,
        kind,
        writer: this.call.writer,
        digest: Push.#digest(holding, checked.value),
        ops: [],
        ...(this.#born(place) ? { born: true } : {}),
      },
      kind,
      checked.value,
      this.#further,
      corrected ? base?.kept : undefined,
    );
    head.carry(holding.head.counter);
    for (const logged of corrected ? holding.logged.slice(base?.logged ?? 0) : holding.logged)
      await Push.#applied(head, corrected ? Records.folded(logged) : logged.ops);
    await Push.#folded(head, this.#hosted.get(place.field) ?? []);
    return head;
  }

  static async #applied(
    this: void,
    head: Head,
    ops: readonly Edited[],
    own = head.own,
  ): Promise<Error | undefined> {
    await head.field.need(ops, own);
    return await head.field.apply(ops, own, await head.field.judge(ops, own));
  }

  async #restore(holding: Held): Promise<void> {
    if (holding.stage.kind === "applied") return;
    holding.stage = { kind: "applied" as const, ahead: 0 };
    const { head } = holding;
    for (const { ops } of holding.pending) {
      await head.field.need(ops, head.own);
      await head.field.apply(ops, head.own, await head.field.judge(ops, head.own));
    }
    holding.shown = undefined;
    this.#move(holding);
  }

  /** {@link Respelled}, {@link Patch} */
  async #again(
    holding: Held,
    prepared: Held["pending"][number],
    judged: Taken,
    spelling: Names,
    restored: boolean,
  ): Promise<Taken | { readonly refused: string }> {
    const { ops, expected } = prepared;
    if (judged.wrote === "kept") return judged;
    const refused = Admit.refusal(await holding.head.admit(ops));
    if (refused !== undefined) {
      const later = [...holding.pending];
      await this.#rebuild(holding);
      holding.pending.push(...later);
      holding.stage = { kind: "unapplied" };
      return { refused };
    }
    holding.shown = undefined;
    if (judged.wrote === "other" || restored) return judged;
    const rendered = await holding.head.render();
    if (equalValues(spelling.written(rendered), spelling.written(expected))) return judged;
    if (judged.wrote === "none" && prepared.prepared.unminted !== undefined)
      throw hostedError("EMBEDDED_INVARIANT", "a record written new moved past its correction");
    return {
      wrote: "other",
      next: judged.next ?? spelling.written(expected),
      respelled: true,
    };
  }

  /** {@link Respelled}, {@link RunsLaw} */
  static #ran(this: void, pending: Held["pending"], ran: ReadonlySet<number>): Held["pending"] {
    const end = pending.findIndex(({ record }) => !ran.has(record));
    return end === -1 ? [...pending] : pending.slice(0, end);
  }

  async #behind(holding: Held): Promise<void> {
    const ahead = Push.#ahead(holding);
    if (ahead > 0)
      await this.#rebuild(holding, holding.pending.slice(0, holding.pending.length - ahead));
  }

  #stands(record: Pushed): Prepared[] | undefined {
    const out: Prepared[] = [];
    for (const held of record.held ?? []) {
      const holding = this.#fields.get(held.field);
      const next =
        holding === undefined || Push.#ahead(holding) === 0
          ? undefined
          : holding.pending[holding.pending.length - Push.#ahead(holding)];
      if (next?.counter !== held.counter) return undefined;
      out.push(next.prepared);
    }
    return out;
  }

  #reuse(record: Pushed): void {
    for (const held of record.held ?? []) {
      const holding = this.#fields.get(held.field);
      if (holding === undefined) continue;
      if (holding.stage.kind === "applied")
        holding.stage = { kind: "applied", ahead: holding.stage.ahead - 1 };
      this.#move(holding);
      holding.pair = held.pair;
    }
  }

  #step(record: Pushed, event: Event): Stepped {
    const stepped = (this.#admits.get(record.counter) ?? new Admit()).step(event);
    this.#admits.set(record.counter, new Admit(stepped.state));
    return stepped;
  }

  static #commands(this: void, record: Pushed, edits: Map<string, Edited[]>): number {
    let commands = 0;
    for (const held of record.held ?? [])
      for (const edited of edits.get(Push.#key(held.field, held.counter)) ?? [])
        commands += edited.ops.length;
    return commands;
  }

  static async #render(this: void, holding: Held): Promise<Value> {
    holding.shown ??= await holding.head.render();
    return holding.shown;
  }

  /** {@link Respelled} */
  async shown(field: string): Promise<Value> {
    const holding = this.#fields.get(field);
    if (holding === undefined) throw hostedError("EMBEDDED_INVARIANT", "a held field unprepared");
    return await Push.#render(holding);
  }

  static #digest(this: void, holding: Held, value: Value): string {
    if (holding.digested?.value !== value) holding.digested = { value, digest: digest(value) };
    return holding.digested.digest;
  }

  /** {@link Carried} */
  static #stored(this: void, holding: Held, read: Value): boolean {
    return (
      holding.stored === true &&
      holding.physical === Push.#digest(holding, holding.checked.value) &&
      equalValues(read, holding.checked.value)
    );
  }

  static #ahead(this: void, holding: Held): number {
    return holding.stage.kind === "applied" ? holding.stage.ahead : 0;
  }

  /** {@link Commands}, {@link Unlanded} */
  async prepare(record: Pushed, hosted: (id: string) => string | undefined): Promise<Preparation> {
    const spelling = new Names(hosted);
    const again =
      record.held === undefined || record.held.length === 0 ? undefined : this.#stands(record);
    const prep: Prep =
      again !== undefined
        ? "again"
        : Push.#commands(record, this.#edits) > LIMITS.recordCommands
          ? "over"
          : "fresh";
    const touched: Held[] = [];
    const stepped = this.#step(record, { kind: "prepare", prep });
    const prepared = await this.#prepared(record, stepped, touched);
    if (prepared !== undefined) return prepared;
    switch (stepped.state.kind) {
      case "prepared":
        if (again !== undefined) return { kind: "ready", held: again };
        throw hostedError("EMBEDDED_INVARIANT", "a held record prepared again unprepared");
      case "preparation":
        break;
      default:
        throw hostedError("EMBEDDED_INVARIANT", `a held record prepared ${stepped.state.kind}`);
    }
    const out: Prepared[] = [];
    const pending: [Held, Held["pending"][number]][] = [];
    for (const held of record.held ?? []) {
      const kind = HeldKind.decode(this.source.kind(held.table, held.name));
      const edits = this.#edits.get(Push.#key(held.field, held.counter));
      if (kind === undefined || edits === undefined) {
        const unheld = this.#step(record, { kind: "field", fielded: { kind: "unheld" } });
        return await this.#done(record, unheld, touched);
      }
      let holding = this.#fields.get(held.field);
      if (holding === undefined) {
        holding = await this.#open(held, kind);
        this.#hold(holding);
      }
      if (holding.named === undefined || record.counter < holding.named) {
        holding.named = record.counter;
        this.#named.add(holding);
        this.#move(holding);
        const least = this.#tables.get(held.table);
        if (least === undefined || record.counter < least)
          this.#tables.set(held.table, record.counter);
      }
      if (holding.head.replaced(held.pair)) throw new ConvexError({ [Transport.REKEY]: true });
      if (holding.head.restored(held.pair, holding.checked.entry)) {
        const restored = this.#step(record, { kind: "field", fielded: { kind: "restored" } });
        return await this.#done(record, restored, touched);
      }
      if (holding.pending.length === 0) Push.#base(holding);
      const before = holding.pending.at(-1);
      const read = await Push.#render(holding);
      const named = new Unminted(kind, holding.checked.value).written(read);
      if (
        holding.start.kind === "snapshot" &&
        holding.logged.length === 0 &&
        holding.pending.length === 0 &&
        !this.#born(holding.place) &&
        Push.#digest(holding, read) !== holding.row &&
        (named === undefined || digest(named) !== holding.row)
      )
        throw Unpushed.encode({ kind: "held" });
      touched.push(holding);
      const fielded: Fielded = holding.head.moved(held.pair)
        ? { kind: "moved" }
        : {
            kind: "checked",
            check: await holding.head.admit(edits),
            view: "current",
          };
      const checked = this.#step(record, { kind: "field", fielded });
      const ended = await this.#prepared(record, checked, touched, holding);
      if (ended !== undefined) return ended;
      const unkeyed = checked.effects.some((effect) => effect.kind === "unkeyed");
      const expected = await holding.head.render();
      const unminted = new Unminted(kind, read).written(expected);
      const spelled = spelling.written(expected);
      holding.shown = expected;
      this.#move(holding);
      if (held.edit !== undefined)
        throw hostedError("EMBEDDED_INVARIANT", "a declared argument's edit apart from its row");
      holding.pair = held.pair;
      const values = {
        table: held.table,
        rowId: held.rowId,
        name: held.name,
        ...(Push.#stored(holding, read) ? {} : { read }),
        ...(held.argument === undefined ? {} : { argument: held.argument, expected }),
        digest: Push.#digest(holding, expected),
        ...(unminted === undefined ? {} : { unminted: digest(unminted) }),
        ...(spelled === expected ? {} : { spelled: digest(spelled) }),
        ...(equalValues(read, expected) ? {} : { moved: true as const }),
        ...(before !== undefined && before.expected === read ? { after: before.record } : {}),
        ...(this.#born(holding.place)
          ? { born: true as const }
          : holding.physical === undefined
            ? {}
            : { row: holding.physical }),
        ...(held.emptied === true ? { expected, emptied: true as const } : {}),
      };
      pending.push([
        holding,
        unkeyed
          ? {
              counter: held.counter,
              record: record.counter,
              ops: [],
              prepared: values,
              expected,
              unkeyed,
            }
          : {
              counter: held.counter,
              record: record.counter,
              ops: edits,
              prepared: values,
              expected,
            },
      ]);
      out.push(values);
    }
    const ready = this.#step(record, { kind: "ready" });
    for (const effect of ready.effects)
      if (effect.kind === "ready")
        for (const [holding, values] of pending) holding.pending.push(values);
    return { kind: "ready", held: out };
  }

  async #prepared(
    record: Pushed,
    stepped: Stepped,
    touched: readonly Held[],
    holding?: Held,
  ): Promise<Preparation | undefined> {
    let ended: Preparation | undefined;
    for (const effect of stepped.effects)
      switch (effect.kind) {
        case "behind":
          for (const held of record.held ?? []) {
            const each = this.#fields.get(held.field);
            if (each !== undefined) await this.#behind(each);
          }
          break;
        case "reuse":
          this.#reuse(record);
          break;
        case "refuse":
          ended = await this.#refuse(
            record,
            touched,
            effect.code,
            this.#cause(effect.cause, holding),
          );
          break;
        case "pend":
        case "unkeyed":
          break;
        default:
          throw hostedError("EMBEDDED_INVARIANT", `a held record prepared to ${effect.kind}`);
      }
    return ended;
  }

  async #done(record: Pushed, stepped: Stepped, touched: readonly Held[]): Promise<Preparation> {
    const ended = await this.#prepared(record, stepped, touched);
    if (ended === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "a held field refused unrefused");
    return ended;
  }

  #cause(cause: Cause, holding: Held | undefined): string {
    switch (cause.kind) {
      case "commands":
      case "unheld":
      case "restored":
        return cause.kind;
      case "admit": {
        const reason = holding?.head.reason(cause.check) ?? cause.check.kind;
        return `admit: ${reason}, ${cause.view} view`;
      }
      default:
        return cause;
    }
  }

  static #base(this: void, holding: Held): void {
    const field = holding.head.field;
    holding.base = field.adopting
      ? undefined
      : { kept: { docs: field.moved, bytes: field.bytes }, logged: holding.logged.length };
  }

  async #refuse(
    record: Pushed,
    touched: readonly Held[],
    code: string,
    cause: string,
  ): Promise<Preparation> {
    Transport.why("held", "refused", record.counter, code, cause);
    this.#causes.set(record.counter, cause);
    for (const holding of new Set(touched)) await this.#rebuild(holding, [...holding.pending]);
    return { kind: "refused" };
  }

  reject(record: Pushed): { readonly error: Refused; readonly held: readonly HeldAnswer[] } {
    for (const effect of this.#step(record, { kind: "reject" }).effects)
      switch (effect.kind) {
        case "reject": {
          const cause = this.#causes.get(record.counter) ?? effect.cause.kind;
          return {
            error: {
              code: "EMBEDDED_REJECTED",
              reason: `a held field refused ${effect.code} (${cause})`,
            },
            held: (record.held ?? []).map(() => ({ verdict: "refused", code: effect.code })),
          };
        }
        default:
          break;
      }
    throw hostedError("EMBEDDED_INVARIANT", "a held record rejected unrefused");
  }

  static unread(this: void, error: unknown): boolean {
    return (
      error instanceof ConvexError && Reflect.get(Object(error.data), "embeddedUnread") === true
    );
  }

  /** {@link Rekeyed} */
  static rekeyed(this: void, error: unknown): boolean {
    return error instanceof ConvexError && recordOf(error.data)?.[Transport.REKEY] === true;
  }

  /** {@link Carried}, {@link Turn}, {@link Respelled}, {@link Unlanded}, {@link Patch}, {@link Verdicts} */
  async judge(
    record: Pushed,
    written: (place: Place) => Wrote | undefined,
    hosted: (id: string) => string | undefined,
    ran: ReadonlySet<number> = new Set(),
  ): Promise<HeldAnswer[]> {
    const spelling = new Names(hosted);
    if (this.#step(record, { kind: "ran" }).state.kind !== "executed")
      throw hostedError("EMBEDDED_INVARIANT", "a held record judged unprepared");
    const answers: HeldAnswer[] = [];
    for (const held of record.held ?? []) {
      const holding = this.#fields.get(held.field);
      if (holding === undefined) throw hostedError("EMBEDDED_INVARIANT", "a held field unprepared");
      if (holding.pending.length <= Push.#ahead(holding))
        throw hostedError(
          "EMBEDDED_INVARIANT",
          "a held record judged before it was prepared again",
        );
      const prepared = holding.pending.shift();
      if (prepared?.counter !== held.counter)
        throw hostedError("EMBEDDED_INVARIANT", "a held record judged out of its order");
      const left = written(holding.place);
      const rewritten =
        left?.respelled === undefined ? undefined : spelling.written(prepared.expected);
      if (rewritten !== undefined && digest(rewritten) !== left?.respelled)
        throw hostedError("EMBEDDED_INVARIANT", "a respelled write the call spells otherwise");
      if (left?.seated === true) holding.physical = undefined;
      if (left?.written !== undefined) holding.row = digest(left.written);
      else if (left?.respelled !== undefined) holding.row = left.respelled;
      else if (left !== undefined && left.unwritten !== true)
        holding.row =
          (left.unminted === true ? prepared.prepared.unminted : undefined) ??
          prepared.prepared.digest;
      else if (left?.seated === true && prepared.prepared.read !== undefined)
        holding.row = digest(prepared.prepared.read);
      const restored =
        left?.restored === true &&
        left.written !== undefined &&
        (await this.#faithful(
          holding,
          prepared.ops,
          prepared.prepared.read ?? holding.checked.value,
          left.written,
          spelling,
        ));
      const spelled =
        !restored &&
        (rewritten !== undefined ||
          (left?.written !== undefined &&
            equalValues(spelling.written(prepared.expected), left.written)));
      const each = Push.#left(left, spelled, restored);
      const found: Taken = {
        wrote: prepared.unkeyed ? Admit.unkeyed(each) : each,
        next: restored ? undefined : (left?.written ?? rewritten),
        respelled: spelled,
      };
      const judged =
        holding.stage.kind === "applied"
          ? found
          : await this.#again(holding, prepared, found, spelling, restored);
      const { ops } = prepared;
      const { next, respelled } =
        "refused" in judged ? { next: undefined, respelled: false } : judged;
      const effects = [
        ...this.#step(
          record,
          "refused" in judged
            ? { kind: "again", code: judged.refused }
            : { kind: "wrote", wrote: judged.wrote },
        ).effects,
      ];
      let minted: Edited[] | undefined;
      let kept: Held["pending"] = [];
      while (effects.length > 0) {
        const effect = effects.shift();
        switch (effect?.kind) {
          case "log":
            if (typeof effect.verdict === "object") {
              holding.logged.push({
                record: record.counter,
                counter: held.counter,
                ops: [],
                retracted: true,
              });
              kept = Push.#ran(holding.pending, ran);
              holding.pending.splice(0);
              holding.stage = { kind: "applied" as const, ahead: 0 };
              answers.push({ verdict: "refused", code: effect.verdict.refused });
              break;
            }
            switch (effect.verdict) {
              case "applied":
                holding.logged.push({
                  record: record.counter,
                  counter: held.counter,
                  ops,
                  ...(minted === undefined ? {} : { correction: minted }),
                });
                answers.push({ verdict: "applied" });
                break;
              case "retracted":
                holding.logged.push({
                  record: record.counter,
                  counter: held.counter,
                  ops,
                  retracted: true,
                });
                if (holding.stage.kind === "applied") await this.#rebuild(holding);
                else {
                  kept = Push.#ran(holding.pending, ran);
                  holding.stage = { kind: "applied" as const, ahead: 0 };
                  holding.pending.splice(0);
                  holding.shown = undefined;
                  this.#move(holding);
                }
                answers.push({ verdict: "replaced" });
                break;
              case "replaced":
                if (minted === undefined)
                  throw hostedError("EMBEDDED_INVARIANT", "a held record replaced uncorrected");
                holding.logged.push({
                  record: record.counter,
                  counter: held.counter,
                  ops,
                  correction: minted,
                });
                answers.push({
                  verdict: "replaced",
                  correction: stored(Addressed.encode(minted, writerTie(this.call.writer))),
                });
                break;
              default:
                return effect.verdict;
            }
            break;
          case "correct": {
            if (holding.stage.kind === "unapplied") {
              kept = Push.#ran(holding.pending, ran);
              holding.stage = { kind: "applied" as const, ahead: 0 };
              holding.pending.splice(0);
            } else if (holding.pending.length > 0) {
              kept = respelled ? Push.#ran(holding.pending, ran) : [];
              await this.#rebuild(holding);
              if ((await holding.head.admit(ops)).kind !== "taken")
                throw hostedError(
                  "EMBEDDED_INVARIANT",
                  "a held record admitted once refused again",
                );
            }
            holding.shown = undefined;
            if (next === undefined)
              throw hostedError("EMBEDDED_INVARIANT", "a held record corrected unwritten");
            minted = respelled
              ? await holding.head.respell(spelling.beside(await holding.head.render()), next)
              : await holding.head.correct(next);
            this.#move(holding);
            effects.push(...this.#step(record, { kind: "corrected" }).effects);
            break;
          }
          default:
            throw hostedError("EMBEDDED_INVARIANT", `a held record judged to ${effect?.kind}`);
        }
      }
      if (kept.length > 0) {
        holding.pending.splice(0, holding.pending.length, ...kept);
        holding.stage = { kind: "unapplied" };
        holding.shown = undefined;
        this.#move(holding);
      } else if (holding.pending.length === 0)
        holding.stage = { kind: "applied" as const, ahead: 0 };
    }
    let verdicts: HeldAnswer[] = [];
    for (const effect of this.#step(record, { kind: "answer" }).effects)
      if (effect.kind === "answer") verdicts = answers.slice(0, effect.verdicts.length);
    if (verdicts.length > 0) this.#verdicts.push({ counter: record.counter, held: verdicts });
    return verdicts;
  }

  /** {@link SeatedLaw} */
  written(rows: readonly { table: string; rowId: string }[]): void {
    for (const { table, rowId } of rows)
      for (const field of this.#rows.get(`${table}\u0000${rowId}`) ?? []) {
        const holding = this.#fields.get(field);
        if (holding === undefined) continue;
        holding.wrote = true;
        holding.physical = undefined;
      }
  }

  /** {@link Carried} */
  static #left(this: void, left: Wrote | undefined, respelled: boolean, restored: boolean): Left {
    if (left?.kept === true) return "kept";
    if (restored) return "none";
    if (left?.written === undefined && left?.respelled === undefined) return "none";
    return respelled ? "respelled" : "other";
  }

  /** {@link Hold}, {@link Holds}, {@link Woken}, {@link Behind}, {@link Adopted}, {@link Replay} */
  async log(
    admitted: Admitted<Admission>,
    identity?: string,
    after: Partial<Usage> = {},
  ): Promise<{ landed: Landed[]; woken: Wake[]; entered: readonly Entered[] }> {
    const logged: { holding: Held; last: number; row: Line }[] = [];
    let deployed: number | undefined;
    for (const holding of this.#fields.values()) {
      await this.#restore(holding);
      const last = holding.logged[holding.logged.length - 1];
      if (last === undefined) continue;
      deployed = Math.max(deployed ?? 0, holding.head.counter);
      logged.push({
        holding,
        last: last.counter,
        row: this.#line(holding, holding.logged, identity),
      });
    }
    if (logged.length === 0 && this.call.forget.length === 0)
      return { landed: [], woken: [], entered: [] };
    const bare = logged.filter(({ holding }) => this.#born(holding.place));
    const { writer } = this.call;
    const handed = logged.filter(({ holding }) => !this.#born(holding.place));
    const verdicts = this.#kept(bare.map(({ holding }) => holding));
    const folded =
      handed.length === 0
        ? { held: new Set<string>(), entered: [] }
        : await this.source.hold(
            handed.map(({ holding, row }) => this.#holds(holding, row)),
            {
              bytes: after.bytesWritten ?? 0,
              documents: after.documentsWritten ?? 0,
            },
          );
    const held = new Set([...folded.held, ...bare.map(({ holding }) => holding.place.field)]);
    const landed: Landed[] = bare.map(({ holding }) => ({
      field: holding.place.field,
      chunks: {
        kind: "unstarted" as const,
        row: { digest: holding.row },
        own: holding.head.own,
      },
    }));
    const left = logged.filter(({ holding }) => !held.has(holding.place.field));
    const woken = new Map<string, Wake>();
    for (const { holding } of left) {
      const { table, rowId } = holding.place;
      woken.set(`${table}\u0000${rowId}`, { table, rowId });
    }
    let through: number | undefined;
    for (const { holding, last } of logged)
      if (held.has(holding.place.field)) through = Math.max(through ?? last, last);
    await this.source
      .log(
        {
          writer,
          rows: left.map(({ row }) => row),
          forget: this.call.forget,
          ...(deployed === undefined ? {} : { deployed }),
          ...(through === undefined ? {} : { held: through }),
        },
        verdicts,
        admitted,
      )
      .catch(async (error: unknown) => {
        throw (await this.source.refuse(error)) ?? error;
      });
    return { landed, woken: [...woken.values()], entered: folded.entered };
  }

  #line(holding: Held, logged: Held["logged"], identity: string | undefined): Omit<Line, "wake"> {
    return {
      field: holding.place.field,
      rowId: holding.place.rowId,
      name: holding.place.name,
      records: stored(new Records(logged).encode(this.call.writer)),
      last: logged[logged.length - 1]?.counter ?? 0,
      seq: (logged[0]?.record ?? 0) + 1,
      ...(identity === undefined ? {} : { principal: identity }),
      ...(holding.pair === undefined ? {} : { pair: holding.pair }),
      ...(holding.start.kind === "unstarted"
        ? { seed: Push.#digest(holding, holding.checked.value) }
        : {}),
    };
  }

  /** {@link CutLaw} */
  #holds(holding: Held, row: Omit<Line, "wake">): Holding {
    const { place, kind } = holding;
    const { records, seed, pair, principal } = row;
    const reference =
      holding.start.kind === "step"
        ? this.source.stored(place.field)
        : { value: holding.checked.value, digest: Push.#digest(holding, holding.checked.value) };
    return {
      place,
      kind,
      own: {
        writer: this.call.writer,
        records,
        ...(seed === undefined ? {} : { seed }),
        ...(pair === undefined ? {} : { pair }),
        ...(principal === undefined ? {} : { principal }),
      },
      start: holding.start,
      ...(holding.start.kind === "snapshot" && holding.head.indexed !== undefined
        ? { named: { writer: this.call.writer, ...holding.head.indexed } }
        : {}),
      read: reference.value,
      digest: reference.digest,
      ...(holding.start.kind === "snapshot"
        ? { viewed: holding.head.field.control.version.counter }
        : {}),
      ...(holding.wrote ? {} : { leaves: holding.physical ?? holding.row }),
      logged: Log.bytes(this.call.writer, row),
    };
  }

  /** {@link Resent} */
  #kept(bare: readonly Held[]): { counter: number; held?: HeldVerdicts; bare?: Bare[][] }[] {
    const kept = new Map<number, { counter: number; held?: HeldVerdicts }>();
    const answered = new Map<number, Bare[]>();
    for (const { counter, held } of this.#verdicts)
      kept.set(counter, { counter, held: Judged.encode(held) });
    for (const holding of bare) {
      const field: Bare = {
        field: holding.place.field,
        digest: holding.row,
        own: holding.head.own,
      };
      for (const counter of new Set(holding.logged.map(({ record }) => record))) {
        if (!kept.has(counter)) kept.set(counter, { counter });
        const fields = answered.get(counter);
        if (fields === undefined) answered.set(counter, [field]);
        else fields.push(field);
      }
    }
    return [...kept.values()]
      .map((entry) => {
        const fields = answered.get(entry.counter);
        return fields === undefined ? entry : { ...entry, bare: Paged.encode(fields) };
      })
      .sort((a, b) => compare(a.counter, b.counter));
  }
}
