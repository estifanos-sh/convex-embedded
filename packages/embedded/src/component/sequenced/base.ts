import { convexToJson } from "convex/values";
import { EmbeddedInvariantError } from "../../lib/error";
import { Hasher, Hex } from "../../lib/digest";
import { Keyed } from "../../lib/domain";
import { Writer } from "../../sequence/id";
import type { Kind } from "../../sequence/schema";
import type { QueryCtx } from "../server";
import type { Based } from "./answers";
import { Branch, type Folded } from "./branch";
import { Folds, type Span } from "./folds";
import { Composite } from "./composite";
import { Field } from "../../sequence/v2/field";
import { Frame } from "./frame";
import { Texts } from "./texts";
import { Bytes } from "./bytes";
import { Secret } from "./secret";

/** A record of the batch whose `B` is read, as it merges when its push runs, by field. */
export type Batched = { readonly kind: "text"; readonly folded: Folded };

/** The key a batched record's write of one field is held under. */
export function batchedKey(counter: number, field: string): string {
  return `${counter}\u0000${field}`;
}

/**
 * `B` for a record queued for the sequencer (protocol §4.2, §4.4): canonical at its authored base,
 * from the immutable copy (a text's) or bases (any other kind's), and its writer's earlier records
 * as they settled on top: a merged record as authored, a Head'ed one as the deployment wrote it,
 * which is its Head entry; a `none` or rejected record wrote no row and folds nothing. That is
 * Convex's in-order mutation semantics. Those records are the writer's records from the oldest its
 * device held pending when it authored the record (`since`), read from their rows, which stay
 * while a record its device may still send names them. The read
 * conflicts with no other push and with no sequencer batch, and costs the log between the
 * branch's floor and the writer's tail and its pending records, never more. It is handed to the push that compiles
 * against it sealed as a `base-token`, which names the writer, the field, the base, the oldest
 * seq its placement reads and what `B` holds.
 */
export class Base {
  /** Each text field's branch, which a later batch-mate's read of the field folds on from. */
  readonly #branches = new Map<string, Branch>();
  /** Each text field's read under way, which its next read waits for. */
  readonly #reading = new Map<string, Promise<unknown>>();
  /** Each field's writer's records and fold cursor, read once a batch. */
  readonly #cursors = new Map<string, Folds>();
  /** Each field of another kind's `B`, which a later batch-mate's read of the field folds on from. */
  readonly #composites = new Map<string, Composite>();

  constructor(
    private readonly db: QueryCtx["db"],
    /** None before any field exists: no head stands to seal a `B` of. */
    private readonly secret: Uint8Array | undefined,
  ) {}

  static async open(this: void, db: QueryCtx["db"]): Promise<Base> {
    return new Base(db, await Secret.find(db));
  }

  seal(writer: Uint8Array, field: string, read: Omit<Based, "token">): string {
    if (this.secret === undefined)
      throw new EmbeddedInvariantError("sequencer: a base sealed before any field");
    const hasher = Hasher.keyed(Keyed.BASE_TOKEN, this.secret)
      .bytes(writer)
      .text(field)
      .fixed(Bytes.u64(read.base))
      .fixed(Bytes.u64(read.needs))
      .bytes(Bytes.of(read.root ?? new ArrayBuffer(0)));
    if (read.text !== undefined)
      hasher
        .fixed(Uint8Array.of(0))
        .text(read.text)
        .bytes(Bytes.of(read.frame ?? new ArrayBuffer(0)))
        .fixed(Bytes.u64(read.folded ?? 0))
        .fixed(Bytes.u64(read.pin ?? 0))
        .text(read.marks === undefined ? "" : JSON.stringify(convexToJson(read.marks)));
    else
      hasher
        .fixed(Uint8Array.of(1))
        .bytes(Bytes.of(read.state ?? new ArrayBuffer(0)))
        .bytes(Bytes.of(read.fixes ?? new ArrayBuffer(0)));
    return Hex.encode(hasher.finish());
  }

  /**
   * Refuses a `B` this deployment did not hand over for this writer and field. An unsealed one is
   * a field's empty `B` before its head exists (`empty`), which its writer starts.
   */
  verify(writer: Uint8Array, field: string, read: Based): void {
    if (read.token !== "" && this.seal(writer, field, read) !== read.token)
      throw new EmbeddedInvariantError("sequencer: a push's base is not the one handed over");
  }

  /**
   * `B` of `field` (of `kind`, a text when absent) at `base`; a pending record of the same batch
   * is taken from `batch` as it will merge, not read. A batch's prepare hands every record one
   * pending list that grows by each batch-mate, so a read of a field the batch read before folds
   * on only the batch-mates since, each as its device authored it on the `B` before it. `rooted`,
   * a device record's read, also answers `B`'s root, which its record's view must equal to merge
   * (§4.4): absent where the log no longer keeps canonical(base)'s, which no view can then name.
   */
  async read(
    field: string,
    kind: Kind | undefined,
    writer: Uint8Array,
    base: number,
    pending: readonly number[],
    batch: ReadonlyMap<string, Batched>,
    rooted = false,
    span?: Span,
    whole = false,
  ): Promise<Based> {
    if (kind === undefined || Texts.of(kind) !== undefined) {
      // A field's reads share its branch and fold, which a read carries on from the last: reads of
      // one field run one after another, however its rows' reads overlap.
      const before = this.#reading.get(field) ?? Promise.resolve();
      const read = before
        .catch(() => undefined)
        .then(async () => await this.#text(field, writer, base, span, batch));
      this.#reading.set(field, read);
      const unsealed = await read;
      return { ...unsealed, token: this.seal(writer, field, unsealed) };
    }
    const before = this.#reading.get(field) ?? Promise.resolve();
    const read = before
      .catch(() => undefined)
      .then(async () => await this.#field(field, kind, writer, base, span, batch, whole));
    this.#reading.set(field, read);
    const unsealed = await read;
    return { ...unsealed, token: this.seal(writer, field, unsealed) };
  }

  /**
   * `B` of a field of any kind but text (architecture v2, wave 3): as a text's, on the v2 `Field`
   * held whole (`Composite`), handed to the compile as a frame of the pages it changed.
   */
  async #field(
    field: string,
    kind: Kind,
    writer: Uint8Array,
    base: number,
    span: Span | undefined,
    batch: ReadonlyMap<string, Batched>,
    whole: boolean,
  ): Promise<Omit<Based, "token">> {
    const author = new Writer(writer);
    const composite = this.#composites.get(field) ?? new Composite(this.db, field, kind);
    this.#composites.set(field, composite);
    const cursors = this.#cursors.get(field) ?? new Folds(this.db, field);
    this.#cursors.set(field, cursors);
    const standing = Math.max(base, await cursors.version(base));
    const { cursor, folds, pin, stand } = await cursors.resume(
      author,
      standing,
      span,
      (counter) => {
        const mate = batch.get(batchedKey(counter, field));
        return mate?.kind === "text" ? mate.folded : undefined;
      },
    );
    if (cursor !== undefined)
      throw new EmbeddedInvariantError("sequencer: a fold cursor of a field of another kind");
    const { frame, field: held } = await composite.read(author, standing, folds, stand, whole);
    return {
      base: standing,
      state: Bytes.buffer(frame),
      value: held.value(),
      folded: folds.length,
      pin,
      needs: pin,
    };
  }

  /**
   * A text's `B` (architecture v2 §2.1): canonical at `base` with the writer's overrides, and the
   * records `pending` names folded on, in counter order: a batch-mate as it will merge, any other
   * as its row holds it, merged or Head'ed. A field's branch stays across the batch's reads, so a
   * later batch-mate's read folds only the records since.
   */
  async #text(
    field: string,
    writer: Uint8Array,
    base: number,
    span: Span | undefined,
    batch: ReadonlyMap<string, Batched>,
  ): Promise<Omit<Based, "token">> {
    const author = new Writer(writer);
    const branch = this.#branches.get(field) ?? new Branch(this.db, field);
    this.#branches.set(field, branch);
    const cursors = this.#cursors.get(field) ?? new Folds(this.db, field);
    this.#cursors.set(field, cursors);
    // A record below the floor stands on the floor's state (§8.3): the oldest version held, which
    // its compile and placement read from too (`Folds.resume` stands its folds and pin there).
    const standing = Math.max(base, await cursors.version(base));
    const { cursor, folds, pin, stand } = await cursors.resume(
      author,
      standing,
      span,
      (counter) => {
        const mate = batch.get(batchedKey(counter, field));
        return mate?.kind === "text" ? mate.folded : undefined;
      },
    );
    const read = await branch.read(author, standing, folds, cursor, stand);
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
      state: Bytes.buffer(Composite.frame(0, new Field(kind))),
      value: new Field(kind).value(),
      folded: 0,
      pin: 0,
      needs: 0,
      token: "",
    };
  }
}
