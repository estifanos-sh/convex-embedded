import { EmbeddedInvariantError } from "../../lib/error";
import { Writer as Bytes2 } from "../../lib/writer";
import { Hasher, Hex } from "../../lib/digest";
import { Keyed } from "../../lib/domain";
import { Writer } from "../../sequence/id";
import type { Kind } from "../../sequence/schema";
import type { QueryCtx } from "../server";
import type { Based, Linked } from "./answers";
import { Branch, type Folded } from "./branch";
import { Folds, type Span } from "./folds";
import { Composite } from "./composite";
import { Field } from "../../sequence/v2/field";
import { Frame } from "./frame";
import { Framed } from "./framed";
import { Texts } from "./texts";
import { Bytes } from "./bytes";
import { Secret } from "./secret";
import { Ancestry } from "./ancestry";
import { Tops } from "./tops";
import type { Deployment, Empty } from "../../../../../docs/spec/fields/base.yaml";
import type { Floored } from "../../../../../docs/spec/fields/pins.yaml";
import type { Ahead } from "../../../../../docs/spec/runtime/limits/transactions.yaml";

/** {@link Ahead}, in microseconds, fitted on the `inserts` check's answered bytes (2026-11-01). */
const RATE = { byte: 0.12, folded: 11, placed: 121 };

/**
 * The batch's records whose `B` were read, by field: each one's write of the field as it merges
 * when its push runs, in counter order.
 */
export type Batched = ReadonlyMap<string, readonly Folded[]>;

/** A `B` as read, before a device's record's is sealed, with the digest a link's seal covers. */
export type Unsealed = Omit<Linked, "token"> & { readonly digest?: Uint8Array };

/**
 * `B` for a record queued for the sequencer ({@link Deployment}): canonical at its
 * authored base, from the immutable copy (a text's) or bases (any other kind's), and its writer's
 * earlier records as they settled on top: a merged record as authored, a Head'ed one as the
 * deployment wrote it, which is its Head entry; a `none` or rejected record wrote no row and folds
 * nothing. That is Convex's in-order mutation semantics. Those records are the writer's records
 * from the oldest its device held pending when it authored the record (`since`), read from their
 * rows, which stay while a record its device may still send names them. The read conflicts with no
 * other push and with no sequencer batch, and costs the log between the branch's floor and the
 * writer's tail and its pending records, never more. It is handed to the push that compiles against
 * it sealed as a `base-token`, which names the writer, the field, the base, the oldest seq its
 * placement reads and what `B` holds.
 */
export class Base<Db extends QueryCtx["db"] = QueryCtx["db"]> {
  /** {@link Ahead} */
  worked = 0;
  /** Each text field's branch, which a later batch-mate's read of the field folds on from. */
  readonly #branches = new Map<string, Branch>();
  /** Each text field's read under way, which its next read waits for. */
  readonly #reading = new Map<string, Promise<unknown>>();
  /** Each field's writer's records and fold cursor, read once a batch. */
  readonly #cursors = new Map<string, Folds>();
  /** Each field of another kind's `B`, which a later batch-mate's read of the field folds on from. */
  readonly #composites = new Map<string, Composite>();
  /** Each field's versions and every writer's ancestry, each row read once a `Base`. */
  readonly #tops = new Map<string, Tops<Db>>();

  constructor(
    private readonly db: Db,
    /** None before any field exists: no head stands to seal a `B` of. */
    private readonly secret: Uint8Array | undefined,
    /** {@link Chained} */
    private readonly chained = false,
    private readonly ancestry = new Ancestry(db),
  ) {}

  /** `field`'s versions as this base reads them. */
  tops(field: string): Tops<Db> {
    const held = this.#tops.get(field) ?? new Tops(this.db, field);
    this.#tops.set(field, held);
    return held;
  }

  #folds(field: string): Folds {
    const held =
      this.#cursors.get(field) ?? new Folds(this.db, field, this.tops(field), this.ancestry);
    this.#cursors.set(field, held);
    return held;
  }

  static async open<Db extends QueryCtx["db"]>(this: void, db: Db): Promise<Base<Db>> {
    return new Base(db, await Secret.find(db));
  }

  /** `read` sealed for `writer` and `field`: the `B` a device's record compiles against. */
  seal(writer: Uint8Array, field: string, read: Unsealed): Linked {
    const { digest, ...unsealed } = read;
    return { ...unsealed, token: this.#token(writer, field, read, digest) };
  }

  #token(writer: Uint8Array, field: string, read: Unsealed, digest?: Uint8Array): string {
    if (this.secret === undefined)
      throw new EmbeddedInvariantError("sequencer: a base sealed before any field");
    const hasher = Hasher.keyed(Keyed.BASE_TOKEN, this.secret)
      .bytes(writer)
      .text(field)
      .fixed(Bytes.u64(read.base))
      .fixed(Bytes.u64(read.needs));
    if (read.text !== undefined)
      hasher
        .fixed(Uint8Array.of(0))
        .text(read.text)
        .bytes(Bytes.of(read.frame ?? new ArrayBuffer(0)))
        .fixed(Bytes.u64(read.folded ?? 0))
        .fixed(Bytes.u64(read.pin ?? 0))
        .bytes(
          Bytes2.encode((out) => (read.marks === undefined ? undefined : out.value(read.marks))),
        );
    else
      hasher
        .fixed(Uint8Array.of(1))
        .bytes(
          digest ??
            (read.state === undefined ? new Uint8Array(0) : Composite.digest(Bytes.of(read.state))),
        )
        .bytes(Bytes.of(read.fixes ?? new ArrayBuffer(0)));
    return Hex.encode(hasher.finish());
  }

  /**
   * Refuses a `B` this deployment did not hand over for this writer and field. An unsealed one is
   * a field's empty `B` before its head exists (`empty`), which its writer starts, on no cursor.
   */
  verify(writer: Uint8Array, field: string, read: Based): void {
    const unsealed =
      read.token === "" &&
      (read.state === undefined || Framed.decode(Bytes.of(read.state)).space === "");
    if (!unsealed && this.#token(writer, field, read) !== read.token)
      throw new EmbeddedInvariantError("sequencer: a push's base is not the one handed over");
  }

  /**
   * `B` of `field` (of `kind`, a text when absent) at `base`, unsealed; a pending record of the
   * same batch is taken from `batch` as it will merge, not read, so a read of a field the batch
   * read before folds on only the batch-mates since, each as its device authored it on the `B`
   * before it.
   */
  async read(
    field: string,
    kind: Kind | undefined,
    writer: Uint8Array,
    base: number,
    batch: Batched,
    span?: Span,
  ): Promise<Unsealed> {
    // A field's reads share its branch and fold, which a read carries on from the last: reads of
    // one field run one after another, however its rows' reads overlap.
    const before = this.#reading.get(field) ?? Promise.resolve();
    const read = before
      .catch(() => undefined)
      .then(async () =>
        kind === undefined || Texts.of(kind) !== undefined
          ? await this.#text(field, writer, base, span, batch)
          : await this.#field(field, kind, writer, base, span, batch),
      );
    this.#reading.set(field, read);
    return await read;
  }

  /**
   * `B` of a field of any kind but text: as a text's, on the v2 `Field`
   * held whole (`Composite`), handed to the compile as a frame of the pages it changed.
   */
  async #field(
    field: string,
    kind: Kind,
    writer: Uint8Array,
    base: number,
    span: Span | undefined,
    batch: Batched,
  ): Promise<Unsealed> {
    const author = new Writer(writer);
    const composite =
      this.#composites.get(field) ??
      new Composite(this.db, field, kind, this.tops(field), this.ancestry);
    this.#composites.set(field, composite);
    const cursors = this.#folds(field);
    const {
      base: standing,
      cursor,
      folds,
      pin,
      stand,
    } = await cursors.resume(
      author,
      Math.max(base, await this.tops(field).seq(base)),
      span,
      batch.get(field) ?? [],
    );
    const placed = composite.placed;
    const { frame, value, chain, digest } = await composite.read(
      author,
      standing,
      folds,
      stand,
      cursor,
      this.chained,
    );
    const rendered =
      chain?.json?.length ?? (chain?.edits === undefined ? 0 : JSON.stringify(chain.edits).length);
    this.worked += Base.#work(frame.length + rendered, folds.length, composite.placed - placed);
    return {
      base: standing,
      state: Bytes.buffer(frame),
      ...(value === undefined ? {} : { value }),
      ...(chain === undefined ? {} : { chain }),
      ...(digest === undefined ? {} : { digest }),
      folded: (cursor?.folded ?? 0) + folds.length,
      pin,
      needs: pin,
    };
  }

  /**
   * A text's `B` ({@link Deployment}): canonical at `base` with the writer's overrides, and the
   * records `pending` names folded on, in counter order: a batch-mate as it will merge, any other
   * as its row holds it, merged or Head'ed. A field's branch stays across the batch's reads, so a
   * later batch-mate's read folds only the records since ({@link Floored}).
   */
  async #text(
    field: string,
    writer: Uint8Array,
    base: number,
    span: Span | undefined,
    batch: Batched,
  ): Promise<Unsealed> {
    const author = new Writer(writer);
    const branch =
      this.#branches.get(field) ??
      new Branch(this.db, field, undefined, this.tops(field), this.ancestry);
    this.#branches.set(field, branch);
    const cursors = this.#folds(field);
    // A record below the floor stands on the floor's state: the oldest
    // version held, which its compile and placement read from too (`Folds.resume` stands its folds
    // and pin there).
    const {
      base: standing,
      cursor,
      folds,
      pin,
      stand,
    } = await cursors.resume(
      author,
      Math.max(base, await this.tops(field).seq(base)),
      span,
      batch.get(field) ?? [],
    );
    const placed = branch.placed;
    const read = await branch.read(author, standing, folds, cursor, stand);
    this.worked += Base.#work(
      read.frame.length + read.text.length,
      folds.length,
      branch.placed - placed,
    );
    return {
      base: standing,
      text: read.text,
      ...(read.marks === undefined ? {} : { marks: read.marks }),
      frame: Bytes.buffer(read.frame),
      folded: (cursor?.folded ?? 0) + folds.length,
      pin,
      needs: pin,
    };
  }

  static #work(this: void, bytes: number, folds: number, placed: number): number {
    return RATE.byte * bytes + RATE.folded * folds + RATE.placed * placed;
  }

  /** {@link Empty}, for a field another push started after this record's read-ahead. */
  async zero(
    field: string,
    kind: Kind | undefined,
    writer: Uint8Array,
    record: Span,
  ): Promise<Based> {
    const span = { since: record.since, counter: record.counter };
    return this.seal(writer, field, await this.read(field, kind, writer, 0, new Map(), span));
  }

  /**
   * `B` of a field no head row holds yet: empty, at seq 0, and unsealed: it names nothing the
   * deployment holds, and a write on it starts the field, which a head that exists refuses.
   */
  static empty(this: void, kind: Kind | undefined): Based {
    if (kind === undefined || Texts.of(kind) !== undefined)
      return {
        base: 0,
        text: "",
        ...(Texts.of(kind) === "rich" ? { marks: [] } : {}),
        frame: Bytes.buffer(Frame.empty()),
        folded: 0,
        needs: 0,
        token: "",
      };
    return {
      base: 0,
      state: Bytes.buffer(Composite.empty(new Field(kind))),
      value: new Field(kind).value(),
      folded: 0,
      pin: 0,
      needs: 0,
      token: "",
    };
  }
}
