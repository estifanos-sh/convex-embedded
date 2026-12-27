import { ConvexError, type Infer, type Value, v } from "convex/values";

import { hostedError, inadmissible, unwound } from "../lib/error";
import { LIMITS } from "../lib/limits";
import { containerRowValidator, pairValidator } from "../lib/write";
import { type Edited, Fold } from "../sequence/chunk/fold";
import { Row } from "../sequence/chunk/op";
import { emptyValue, fieldKind, type Kind } from "../sequence/schema";
import { equalValues, valueField, valueObject } from "../sequence/values";
import type { Writer } from "../sequence/writer";
import { type HeldWrite, heldWriteValidator } from "../server/ran";
import { Paged, pagedValidator } from "../server/paged";
import { Unminted } from "../server/unminted";
import { type Asked, Folder } from "./chunked/fold";
import { Folds } from "./chunked/folds";
import { Handed } from "./chunked/handed";
import { Head } from "./chunked/head";
import { Imprint } from "./chunked/imprint";
import { ensureKind, kindValidator } from "./chunked/kind";
import { type Logged, Records, writerTie } from "./chunked/records";
import { Snapshot } from "./chunked/snapshot";
import { ConvexStore } from "./chunked/store";
import { digest, FIRST, sameVersion, versionValidator } from "./chunked/version";
import type { Room } from "./room";
import type { Bare } from "./sequenced/answers";
import { Lineage } from "./sequenced/lineage";
import { Mentions } from "./sequenced/mentions";
import type { MutationCtx } from "./server";
import type { Born, Hold, Prepared, Removed } from "../../../../docs/spec/fields/log.yaml";
import type { Versioned } from "../../../../docs/spec/fields/merge.yaml";
import type { Patch } from "../../../../docs/spec/mutations/revisions.yaml";
import type { Commands } from "../../../../docs/spec/fields/kinds.yaml";

/** {@link Hold} */
export const fieldWriteValidator = () => {
  const { table, rowId, kind, before, rest, written, restored, of } = heldWriteValidator().fields;
  return v.object({
    field: v.string(),
    table,
    rowId,
    name: v.string(),
    kind,
    counter: v.number(),
    rows: pagedValidator(containerRowValidator()),
    pair: pairValidator(),
    emptied: v.optional(v.literal(true)),
    /** {@link Prepared} */
    argument: v.optional(v.any()),
    /** docs/spec/fields/lineage.yaml, Respelled */
    respelled: v.optional(pagedValidator(v.object({ minted: v.string(), hosted: v.string() }))),
    before,
    rest,
    written: v.optional(written),
    restored,
    of,
    /** docs/spec/mutations/revisions.yaml, Displaced */
    gone: v.optional(v.literal(true)),
    /** {@link Born}; docs/spec/fields/log.yaml, Inserted */
    born: v.optional(v.object({ value: v.any() })),
    /** docs/spec/sync/peers.yaml, Folded */
    room: v.optional(v.string()),
  });
};
export type NamedWrite = Infer<ReturnType<typeof fieldWriteValidator>>;

/** {@link Versioned} */
export const enteredValidator = () =>
  v.object({
    table: v.string(),
    rowId: v.string(),
    name: v.string(),
    kind: kindValidator(),
    value: v.optional(v.any()),
    version: v.optional(versionValidator()),
  });
export type Entered = Infer<ReturnType<typeof enteredValidator>>;

export interface Folded {
  readonly entered?: Entered;
  readonly bare?: Bare;
  readonly stands?: Value;
  /** docs/spec/mutations/revisions.yaml, Displaced */
  readonly merged?: Value;
  readonly argued?: Value;
  readonly overwritten?: Value;
  /** docs/spec/fields/conflicts.yaml, Framed */
  readonly again?: HeldWrite;
}

/** {@link Hold}, {@link Prepared} */
export class FieldWrite {
  readonly #store: ConvexStore;
  #commands = 0;
  #deployed: number;

  constructor(
    private readonly ctx: MutationCtx,
    private readonly record: {
      readonly writer: Writer;
      readonly counter: number;
      readonly seed: string;
      readonly principal?: string | undefined;
    },
    private readonly room: Room,
    deployed: number,
    rows: ReadonlyMap<string, string>,
  ) {
    this.#store = new ConvexStore(ctx, rows);
    this.#deployed = deployed;
  }

  /** docs/spec/fields/log.yaml, Snapshot */
  get deployed(): number {
    return this.#deployed;
  }

  async write(named: NamedWrite): Promise<Folded> {
    const kind = ensureKind(named.kind);
    const { writer } = this.record;
    const tie = writerTie(writer.hex);
    const rows = Paged.decode(named.rows);
    const edits = rows.map(({ address, row }) => ({
      address,
      ops: Row.decode(new Uint8Array(row), Row.OWN, tie).ops,
    }));
    this.#commanded(edits);
    if (named.born !== undefined) return await this.#born(named, kind, edits, named.born.value);
    const { field, table, rowId, name, before, pair } = named;
    const head = await Head.open(
      this.#store,
      {
        field,
        writer: writer.hex,
        digest: digest(before.value),
        deployed: this.#deployed,
      },
      kind,
      before.value,
    );
    /** docs/spec/fields/log.yaml, Reseeded */
    if (head.replaced(pair)) throw unwound({ kind: "rekey" });
    if (head.restored(pair, before.entry)) throw FieldWrite.#refused("restored");
    /** docs/spec/mutations/revisions.yaml, Displaced */
    const { logged, stands, ...displaced } = await this.#logged(named, kind, head, edits);
    if (named.gone === true) return displaced;
    this.#deployed = Math.max(this.#deployed, head.counter);
    const records = new Records([logged]).encode(writer.hex).slice().buffer;
    const asked: Asked = {
      field,
      table,
      rowId,
      name,
      kind,
      value: before.value,
      digest: digest(before.value),
      ...(named.written === undefined
        ? {}
        : {
            stands:
              named.written.kind === "removed" ? (emptyValue(kind) ?? null) : named.written.value,
          }),
      rest: named.rest,
      ...(before.entry === undefined ? {} : { entry: before.entry }),
      own: [
        {
          writer: writer.hex,
          records,
          sent: [{ seed: this.record.seed, rows: new Imprint(this.record.seed).rows(rows) }],
          ...(head.started ? {} : { seed: digest(before.value) }),
          ...(pair === undefined ? {} : { pair }),
          ...(this.record.principal === undefined ? {} : { principal: this.record.principal }),
        },
      ],
    };
    const { room } = named;
    const folder = new Folder(
      this.#store,
      room === undefined ? undefined : { order: this.room, room },
    );
    const folded = await folder.fold(asked, head.started ? undefined : null);
    if (room !== undefined) await this.room.folded({ table, rowId, name }, folder.taken, room);
    await Folder.close([folder]);
    if (folded.kind !== "folded") return FieldWrite.#stood(displaced, stands);
    const { value, version } = folded;
    /** docs/spec/fields/conflicts.yaml, Framed */
    const run =
      stands === undefined || logged.retracted === true
        ? value
        : FieldWrite.#registers(kind, value, stands);
    const again = run === undefined || equalValues(run, value) ? undefined : run;
    /** docs/spec/mutations/revisions.yaml, Displaced */
    const unseen = again !== undefined && !sameVersion(pair.row, before.entry);
    const held = FieldWrite.#stood(
      unseen ? { ...displaced, overwritten: value } : displaced,
      again === undefined ? (value ?? stands) : again,
    );
    if (!folded.entered) return held;
    const told = folded.shown ? value : undefined;
    const shown = again === undefined ? told : again;
    return {
      ...held,
      entered: {
        table,
        rowId,
        name,
        kind,
        version,
        ...(shown === undefined ? {} : { value: shown }),
      },
      ...(again === undefined
        ? {}
        : {
            again: {
              table,
              rowId,
              field: name,
              kind: named.kind,
              rest: named.rest,
              before: { value, entry: version },
              written: { kind: "value" as const, value: again },
            },
          }),
    };
  }

  static #stood(this: void, folded: Folded, stands: Value | undefined): Folded {
    return stands === undefined ? folded : { ...folded, stands };
  }

  /** docs/spec/fields/conflicts.yaml, Framed; docs/spec/fields/kinds.yaml, Composed */
  static #registers(
    this: void,
    kind: Kind,
    fold: Value | undefined,
    run: Value | undefined,
  ): Value | undefined {
    switch (kind.kind) {
      case "value":
      case "cell":
        return run;
      case "map": {
        const held = valueObject(fold);
        const wrote = valueObject(run);
        if (held === undefined && wrote === undefined) return fold;
        const fields = new Map(Object.entries(held ?? {}));
        for (const name of new Set([...fields.keys(), ...Object.keys(wrote ?? {})])) {
          const inner = fieldKind(kind, name);
          const value =
            inner === undefined
              ? wrote?.[name]
              : FieldWrite.#registers(inner, held?.[name], wrote?.[name]);
          if (value === undefined) fields.delete(name);
          else fields.set(name, value);
        }
        /** docs/spec/fields/conflicts.yaml, Framed */
        return held === undefined && fields.size === 0 ? fold : Object.fromEntries(fields);
      }
      case "list":
      case "tree": {
        if (!Array.isArray(fold) || !Array.isArray(run)) return fold;
        const wrote = new Map(run.map((item) => [valueField(item, "_id"), item]));
        return fold.map((item) => {
          const id = valueField(item, "_id");
          const match = id === undefined ? undefined : wrote.get(id);
          if (match === undefined) return item;
          const next = valueObject(FieldWrite.#registers(kind.item, item, match));
          if (next === undefined) return item;
          if (kind.kind === "list") return next;
          const fields = new Map(Object.entries(next));
          const parent = valueField(item, "parent");
          if (parent === undefined) fields.delete("parent");
          else fields.set("parent", parent);
          return Object.fromEntries(fields);
        });
      }
      case "count":
      case "rich":
      case "set":
      case "text":
        return fold;
    }
  }

  /** {@link Born} */
  async #born(
    { field }: NamedWrite,
    kind: Kind,
    edits: readonly Edited[],
    value: Value,
  ): Promise<Folded> {
    const empty = emptyValue(kind) ?? null;
    const head = await Head.open(
      new Snapshot(Snapshot.born(field, this.ctx.meta.getSnapshotTs())),
      {
        field,
        writer: this.record.writer.hex,
        digest: digest(empty),
        deployed: this.#deployed,
        floor: await this.#store.floor(),
      },
      kind,
      empty,
    );
    const check = await head.admit(edits);
    if (head.refusal(check) !== undefined) throw FieldWrite.#refused(head.reason(check));
    return {
      bare: { field, digest: digest(value), own: head.own },
    };
  }

  /** {@link Prepared}, {@link Removed}; docs/spec/fields/lineage.yaml, Respelled;
   * docs/spec/mutations/revisions.yaml, Displaced */
  async #logged(
    named: NamedWrite,
    kind: Kind,
    head: Head,
    edits: readonly Edited[],
  ): Promise<{ logged: Logged; stands?: Value; merged?: Value; argued?: Value }> {
    const { counter, written, emptied, argument, before } = named;
    const at = { counter, record: this.record.counter };
    const moved = head.moved(named.pair);
    const retracted: Logged = { ...at, ops: edits, retracted: true };
    const beside = (logged: Logged, merged: Value, standing: Value) =>
      equalValues(merged, standing) ? { logged } : { logged, merged };
    /** docs/spec/fields/merge.yaml, Turn */
    const behind =
      head.corrected !== undefined && (named.pair.control?.counter ?? 0) < head.corrected;
    /** docs/spec/mutations/revisions.yaml, Displaced */
    const argued = async (shown: Value, standing: Value): Promise<{ argued?: Value }> => {
      if (argument === undefined || moved) return {};
      if (!behind && !FieldWrite.#unshown(edits, kind, head.own, shown)) return {};
      const sent = await this.#spelled(named, argument);
      return equalValues(sent, standing) ? {} : { argued: sent };
    };
    if (written === undefined) {
      const check = await head.admit(edits);
      if (head.refusal(check) !== undefined) throw FieldWrite.#refused(head.reason(check));
      const rendered = moved ? undefined : await this.#spelled(named, await head.render());
      const merged =
        rendered !== undefined &&
        (argument === undefined || (await this.#covered(named, head, edits, argument)))
          ? rendered
          : (argument ?? before.value);
      return {
        ...beside(retracted, merged, before.value),
        ...(await argued(merged, before.value)),
      };
    }
    const empty = emptyValue(kind) ?? null;
    const wanted = written.kind === "removed" ? empty : written.value;
    const fresh = new Unminted(kind, before.value);
    const unminted = fresh.written(wanted) ?? wanted;
    const sent =
      (emptied === true && equalValues(wanted, empty)) ||
      (argument !== undefined &&
        (equalValues(wanted, argument) || equalValues(unminted, argument))) ||
      (named.restored === true && (await this.#faithful(named, kind, edits, wanted)));
    /** docs/spec/fields/log.yaml, Faithful */
    const handed = argument ?? (sent && named.restored !== true ? wanted : undefined);
    let proven = true;
    /** docs/spec/fields/log.yaml, Unlanded */
    if (moved && sent) return { ...beside(retracted, wanted, before.value), stands: wanted };
    let merged = before.value;
    let standing = before.value;
    const verdict = await head.verdict(at, moved ? [] : edits, async (expected) => {
      merged = await this.#spelled(named, expected);
      proven = moved || handed === undefined || (await this.#covered(named, head, edits, handed));
      const own =
        sent && proven
          ? merged
          : fresh.named(Unminted.held(kind, wanted, merged, head.own), merged);
      standing = equalValues(own, merged) ? merged : own;
      return standing;
    });
    if (verdict.kind === "refused") throw FieldWrite.#refused(verdict.reason);
    if (!proven) merged = sameVersion(named.pair.row, before.entry) ? standing : before.value;
    return {
      ...beside(verdict.logged, merged, standing),
      ...(await argued(merged, standing)),
      stands: standing,
    };
  }

  /** docs/spec/fields/conflicts.yaml, Tombstone */
  static #unshown(edits: readonly Edited[], kind: Kind, own: number, shown: Value): boolean {
    const held = new Unminted(kind, shown);
    const fold = new Fold(kind);
    const ops = edits.flatMap(({ address, ops }) =>
      ops.map((each) => ({
        address: Fold.named(address, [own]) ?? address,
        op: each.kind === "ahead" ? each.op : each,
      })),
    );
    const dropped = new Set(
      ops.flatMap(({ op }) =>
        op.kind === "drop" ? op.items.ids.map((id) => id.resolved([own]).text) : [],
      ),
    );
    return ops.some(({ address, op }) => {
      const part = fold.at(address);
      /** docs/spec/fields/kinds.yaml, Opaque */
      const bare = part.kind === "list" && part.item.kind !== "map";
      const items =
        op.kind === "set" || op.kind === "move"
          ? [op.id]
          : op.kind === "hang"
            ? [op.id, op.parent]
            : op.kind === "nest"
              ? [op.parent]
              : op.kind === "keyed"
                ? [op.item]
                : [];
      const targets = [
        ...address.flatMap((key) => (key.startsWith("$") ? [key.slice(1)] : [])),
        ...(bare ? [] : items.flatMap((id) => (id ? [id.resolved([own]).text] : []))),
      ];
      return targets.some((id) => !dropped.has(id) && !held.holds(id));
    });
  }

  /** docs/spec/fields/log.yaml, Faithful */
  async #covered(
    named: NamedWrite,
    head: Head,
    edits: readonly Edited[],
    handed: Value,
  ): Promise<boolean> {
    const { claims, moved } = new Handed(edits, head.own);
    const spelled = await this.#spelled(named, [handed, ...claims.map(Handed.carried)]);
    if (!Array.isArray(spelled)) return false;
    const [meant = null, ...values] = spelled;
    const held = claims.map((claim, at) => Handed.spelled(claim, values[at] ?? null));
    if (!Handed.holds(meant, held)) return false;
    const { before, pair } = named;
    if (Handed.counts(meant, moved, before.value)) return true;
    if (head.reseeded || (pair.seed !== undefined && pair.seed !== digest(before.value)))
      return true;
    return (await this.#since(named))?.length !== 0;
  }

  /** {@link Patch} */
  async #since({ field, pair }: NamedWrite): Promise<Uint8Array[] | undefined> {
    const stored = await this.#store.head(field);
    const at = pair?.control ?? FIRST;
    if (stored === null || (pair?.seed === undefined && sameVersion(stored.version, at))) return [];
    const folds = Folds.decode(stored);
    const version = pair?.seed === undefined ? at : folds.rendered(pair.seed);
    if (version === undefined) return undefined;
    return sameVersion(stored.version, version) ? [] : folds.since(version);
  }

  /** {@link Patch} */
  async #faithful(
    named: NamedWrite,
    kind: Kind,
    edits: readonly Edited[],
    written: Value,
  ): Promise<boolean> {
    const { field, before } = named;
    const parts = await this.#since(named);
    const undone = parts === undefined ? undefined : Folds.undone(parts, this.record.writer.hex);
    if (undone === undefined) return false;
    const head = await Head.open(
      this.#store,
      {
        field,
        writer: this.record.writer.hex,
        digest: digest(before.value),
        deployed: this.#deployed,
      },
      kind,
      before.value,
    );
    await head.field.write([{ edits, own: head.own, judge: "bytes" }]);
    for (const { index, edits: back } of undone)
      await head.field.write([{ edits: back, own: index, judge: "bytes" }]);
    const rendered = await this.#spelled(named, await head.render());
    return (
      equalValues(rendered, written) ||
      equalValues(new Unminted(kind, before.value).written(rendered) ?? rendered, written)
    );
  }

  /** docs/spec/fields/lineage.yaml, Respelled */
  async #spelled({ respelled = [] }: NamedWrite, value: Value): Promise<Value> {
    const mentions = new Mentions(value);
    const hosted = new Map(Paged.decode(respelled).map((pair) => [pair.minted, pair.hosted]));
    const asked = [...mentions.minted]
      .filter(([lineage]) => !hosted.has(lineage))
      .map(([lineage, table]) => ({ table, lineage }));
    const found = await new Lineage(this.ctx.db).hosted(asked);
    for (const [at, { lineage }] of asked.entries()) {
      const id = found[at];
      if (typeof id === "string") hosted.set(lineage, id);
    }
    return mentions.respell(hosted);
  }

  /** {@link Commands} */
  #commanded(edits: readonly Edited[]): void {
    for (const { ops } of edits) this.#commands += ops.length;
    if (this.#commands > LIMITS.recordCommands)
      throw inadmissible("limitExceeded", "A record writes too many commands.");
  }

  /** docs/spec/fields/merge.yaml, Verdicts */
  static #refused(this: void, cause: string): ConvexError<{ code: string; message: string }> {
    return hostedError("EMBEDDED_REJECTED", `a held field refused (${cause})`);
  }
}
