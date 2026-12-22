import { ConvexError, type Value } from "convex/values";

import { Addressed } from "./addressed";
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
import { Rows } from "../../server/rows";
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
import type { Wake, Woke } from "../../server/settles";
import { HeldKind } from "../../server/held";
import { Transport } from "../../server/transport";
import { record as recordOf } from "../../lib/record";
import { Unminted } from "../../server/unminted";
import { Respelled as Names } from "../../server/respelled";
import { Paged } from "../../server/paged";
import type { Checked, Entered, Holds as Holding, Place, Source, Start } from "./source";
import type { Viewed as Admitting } from "../sequenced/admissions";
import type { Stood } from "../stamp";
import { Unpushed } from "./unpushed";
import type {
  Adopted,
  Born,
  Faithful,
  Flipped,
  Hold,
  Inserted,
  Prepared as Carried,
  Removed,
  Settled,
  Unlanded,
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

/** {@link Unlanded} */
interface Unjudged {
  readonly counter: number;
  readonly ops: readonly Edited[];
  readonly prepared: Prepared;
  readonly expected: Value;
  readonly unkeyed?: true;
}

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
  readonly logged: Logged[];
  digested?: { readonly value: Value; readonly digest: string };
  /** {@link Unlanded} */
  pending?: Unjudged;
  pair?: Pair;
  /** {@link Hold} */
  base?: {
    readonly kept: Pick<Kept, "docs" | "bytes">;
    readonly logged: number;
    readonly hosted: number;
  };
  moved: boolean;
  handed?: number;
  /** {@link Carried} */
  wide?: number;
}

type Viewed = Checked["fields"][number] & { readonly current: boolean };

const stored = (bytes: Uint8Array): ArrayBuffer => new Uint8Array(bytes).buffer;

type Line = Entry["rows"][number];

export class Push {
  readonly #fields = new Map<string, Held>();
  readonly #edits = new Map<string, Edited[]>();
  readonly #ops = new Map<string, ArrayBuffer[]>();
  #verdicts: { readonly counter: number; readonly held: HeldAnswer[] } | undefined;
  #viewed:
    | { readonly fields: Map<string, Viewed>; readonly writer: Snap; readonly stood: Stood }
    | undefined;
  #caused: string | undefined;
  #admit = new Admit();
  readonly #rows = new Map<string, Set<string>>();
  readonly #furthered = new Map<string, readonly Doc<"chunkBodies">[]>();
  /** {@link CutLaw} */
  readonly #hosted = new Map<string, (HostedRow & { readonly record: number })[]>();

  constructor(
    private readonly source: Source,
    private readonly call: HeldCall,
    private readonly places: readonly Place[],
    held: readonly HeldField[],
    private readonly born: Rows<true> = new Rows(),
  ) {
    const own = writerTie(call.writer);
    for (const entry of held) {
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
  }

  static #key(this: void, field: string, counter: number): string {
    return `${field}\u0000${counter}`;
  }

  /** {@link Hold} */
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
    return this.born.has(place.table, place.rowId);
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

  /** {@link Hold}, {@link Snapshot} */
  async admission(): Promise<Admitting> {
    const { writer, stood } = await this.#read();
    return { admission: await new Snapshot(writer).admission(this.call.writer), stood };
  }

  async #read(): Promise<{
    readonly fields: Map<string, Viewed>;
    readonly writer: Snap;
    readonly stood: Stood;
  }> {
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
    this.#viewed = { fields: viewed, writer: checked.writer, stood: checked.stood };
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
      moved: true,
    };
  }

  async #rebuild(holding: Held): Promise<void> {
    holding.head = await this.#reopened(holding);
    holding.shown = undefined;
    holding.pending = undefined;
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
    const { checked, place, kind } = holding;
    const base = corrected ? holding.base : undefined;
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
      base?.kept,
    );
    head.carry(holding.head.counter);
    for (const logged of corrected ? holding.logged.slice(base?.logged ?? 0) : holding.logged)
      await Push.#applied(head, corrected ? Records.folded(logged) : logged.ops);
    const rows = this.#hosted.get(place.field) ?? [];
    // docs/spec/fields/log.yaml, Hold
    const standing = base !== undefined && head.field.first === undefined;
    await Push.#folded(head, standing ? rows.slice(base.hosted) : rows);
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

  #step(event: Event): Stepped {
    const stepped = this.#admit.step(event);
    this.#admit = new Admit(stepped.state);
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

  /** {@link Commands}, {@link Unlanded} */
  async prepare(record: Pushed, hosted: (id: string) => string | undefined): Promise<Preparation> {
    const spelling = new Names(hosted);
    const prep: Prep =
      Push.#commands(record, this.#edits) > LIMITS.recordCommands ? "over" : "fresh";
    const touched: Held[] = [];
    const stepped = this.#step({ kind: "prepare", prep });
    const prepared = await this.#prepared(record, stepped, touched);
    if (prepared !== undefined) return prepared;
    if (stepped.state.kind !== "preparation")
      throw hostedError("EMBEDDED_INVARIANT", `a held record prepared ${stepped.state.kind}`);
    const out: Prepared[] = [];
    const pending: [Held, Unjudged][] = [];
    for (const held of record.held ?? []) {
      const kind = HeldKind.decode(this.source.kind(held.table, held.name));
      const edits = this.#edits.get(Push.#key(held.field, held.counter));
      if (kind === undefined || edits === undefined) {
        const unheld = this.#step({ kind: "field", fielded: { kind: "unheld" } });
        return await this.#done(record, unheld, touched);
      }
      let holding = this.#fields.get(held.field);
      if (holding === undefined) {
        holding = await this.#open(held, kind);
        this.#hold(holding);
      }
      // docs/spec/fields/log.yaml, Reseeded
      const gone = !this.#born(holding.place) && this.source.gone(held.field);
      if (!gone && holding.head.replaced(held.pair))
        throw new ConvexError({ [Transport.REKEY]: true });
      if (holding.head.restored(held.pair, holding.checked.entry)) {
        const restored = this.#step({ kind: "field", fielded: { kind: "restored" } });
        return await this.#done(record, restored, touched);
      }
      if (holding.pending === undefined) this.#base(holding);
      const read = await Push.#render(holding);
      const named = new Unminted(kind, holding.checked.value).written(read);
      if (
        holding.start.kind === "snapshot" &&
        holding.logged.length === 0 &&
        holding.pending === undefined &&
        !this.#born(holding.place) &&
        Push.#digest(holding, read) !== holding.row &&
        (named === undefined || digest(named) !== holding.row)
      )
        throw Unpushed.encode({ kind: "held" });
      touched.push(holding);
      const fielded: Fielded =
        gone || holding.head.moved(held.pair)
          ? { kind: "moved" }
          : {
              kind: "checked",
              check: await holding.head.admit(edits),
              view: "current",
            };
      const checked = this.#step({ kind: "field", fielded });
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
        ...(held.argument === undefined || unkeyed ? {} : { argument: held.argument, expected }),
        digest: Push.#digest(holding, expected),
        ...(unminted === undefined ? {} : { unminted: digest(unminted) }),
        ...(spelled === expected ? {} : { spelled: digest(spelled) }),
        ...(equalValues(read, expected) ? {} : { moved: true as const }),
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
              ops: [],
              prepared: values,
              expected,
              unkeyed,
            }
          : {
              counter: held.counter,
              ops: edits,
              prepared: values,
              expected,
            },
      ]);
      out.push(values);
    }
    const ready = this.#step({ kind: "ready" });
    for (const effect of ready.effects)
      if (effect.kind === "ready")
        for (const [holding, values] of pending) holding.pending = values;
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

  #base(holding: Held): void {
    const field = holding.head.field;
    holding.base = field.adopting
      ? undefined
      : {
          kept: { docs: field.moved, bytes: field.bytes },
          logged: holding.logged.length,
          hosted: (this.#hosted.get(holding.place.field) ?? []).length,
        };
  }

  async #refuse(
    record: Pushed,
    touched: readonly Held[],
    code: string,
    cause: string,
  ): Promise<Preparation> {
    Transport.why("held", "refused", record.counter, code, cause);
    this.#caused = cause;
    for (const holding of new Set(touched)) await this.#rebuild(holding);
    return { kind: "refused" };
  }

  /** {@link RunsLaw} */
  async unrun(record: Pushed): Promise<void> {
    this.#step({ kind: "unrun" });
    const holdings = new Set(
      (record.held ?? []).flatMap(({ field }) => this.#fields.get(field) ?? []),
    );
    for (const holding of holdings) await this.#rebuild(holding);
  }

  reject(record: Pushed): { readonly error: Refused; readonly held: readonly HeldAnswer[] } {
    for (const effect of this.#step({ kind: "reject" }).effects)
      switch (effect.kind) {
        case "reject": {
          const cause = this.#caused ?? effect.cause.kind;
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

  /** {@link Flipped} */
  static rekeyed(this: void, error: unknown): boolean {
    return error instanceof ConvexError && recordOf(error.data)?.[Transport.REKEY] === true;
  }

  /** {@link Carried}, {@link Turn}, {@link Respelled}, {@link Unlanded}, {@link Patch}, {@link Verdicts} */
  async judge(
    record: Pushed,
    written: (place: Place) => Wrote | undefined,
    hosted: (id: string) => string | undefined,
  ): Promise<HeldAnswer[]> {
    const spelling = new Names(hosted);
    if (this.#step({ kind: "ran" }).state.kind !== "executed")
      throw hostedError("EMBEDDED_INVARIANT", "a held record judged unprepared");
    const answers: HeldAnswer[] = [];
    for (const held of record.held ?? []) {
      const holding = this.#fields.get(held.field);
      if (holding === undefined) throw hostedError("EMBEDDED_INVARIANT", "a held field unprepared");
      const prepared = holding.pending;
      if (prepared?.counter !== held.counter)
        throw hostedError("EMBEDDED_INVARIANT", "a held field judged unprepared");
      holding.pending = undefined;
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
      const respelled =
        !restored &&
        (rewritten !== undefined ||
          (left?.written !== undefined &&
            equalValues(spelling.written(prepared.expected), left.written)));
      const each = Push.#left(left, respelled, restored);
      const wrote = prepared.unkeyed ? Admit.unkeyed(each) : each;
      const next = restored ? undefined : (left?.written ?? rewritten);
      const { ops } = prepared;
      const effects = [...this.#step({ kind: "wrote", wrote }).effects];
      let minted: Edited[] | undefined;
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
                await this.#rebuild(holding);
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
            holding.shown = undefined;
            if (next === undefined)
              throw hostedError("EMBEDDED_INVARIANT", "a held record corrected unwritten");
            minted = respelled
              ? await holding.head.respell(spelling.beside(await holding.head.render()), next)
              : await holding.head.correct(next);
            this.#move(holding);
            effects.push(...this.#step({ kind: "corrected" }).effects);
            break;
          }
          default:
            throw hostedError("EMBEDDED_INVARIANT", `a held record judged to ${effect?.kind}`);
        }
      }
    }
    let verdicts: HeldAnswer[] = [];
    for (const effect of this.#step({ kind: "answer" }).effects)
      if (effect.kind === "answer") verdicts = answers.slice(0, effect.verdicts.length);
    if (verdicts.length > 0) this.#verdicts = { counter: record.counter, held: verdicts };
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

  /** {@link Hold}, {@link Holds}, {@link Settled}, {@link Adopted}, {@link Replay} */
  async log(
    admitted: Admitted<Admission>,
    identity?: string,
    after: Partial<Usage> = {},
    pure?: readonly Woke[],
  ): Promise<{ landed: Landed[]; woken: Wake[]; entered: readonly Entered[] }> {
    const logged: { holding: Held; last: number; row: Line }[] = [];
    let deployed: number | undefined;
    for (const holding of this.#fields.values()) {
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
      handed.length === 0 || pure !== undefined
        ? { held: new Set<string>(), entered: [] }
        : await this.source.hold(
            handed.map(({ holding, row }) => this.#holds(holding, row)),
            {
              bytes: after.bytesWritten ?? 0,
              documents: after.documentsWritten ?? 0,
            },
            admitted,
          );
    const holds = new Set([...folded.held, ...bare.map(({ holding }) => holding.place.field)]);
    const landed: Landed[] = bare.map(({ holding }) => ({
      field: holding.place.field,
      chunks: {
        kind: "unstarted" as const,
        row: { digest: holding.row },
        own: holding.head.own,
      },
    }));
    const left = logged.filter(({ holding }) => !holds.has(holding.place.field));
    const woken = new Map<string, Wake>();
    for (const { holding } of pure === undefined ? left : []) {
      const { table, rowId } = holding.place;
      woken.set(`${table}\u0000${rowId}`, { table, rowId });
    }
    let through: number | undefined;
    for (const { holding, last } of logged)
      if (holds.has(holding.place.field)) through = Math.max(through ?? last, last);
    await this.source
      .log(
        {
          writer,
          rows: left.map(({ holding, row }) => Push.#woke(holding, row, pure)),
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

  /** {@link Settled} */
  static #woke(
    this: void,
    { place: { table, rowId } }: Held,
    row: Line,
    pure: readonly Woke[] | undefined,
  ): Line {
    if (pure === undefined) return row;
    const wake = pure.find((each) => each.table === table && each.rowId === rowId)?.job;
    if (wake === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "a pure record's held row names no wake");
    return { ...row, wake };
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
    if (this.#verdicts !== undefined) {
      const { counter, held } = this.#verdicts;
      kept.set(counter, { counter, held: Judged.encode(held) });
    }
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
