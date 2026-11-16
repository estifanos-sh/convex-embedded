/**
 * One container of a field as a fold moves it: the {@link Container} as its reader read it, the
 * fold that applies records to it, and those records, so a record another container of the same
 * write refuses is put back here too, and `S` is read as its fold holds it.
 */
import { type Address, Fold, type Folded, type Next, type View } from "../../sequence/chunk/fold";
import type { KeyMaps } from "../../sequence/chunk/map";
import type { Op } from "../../sequence/chunk/op";
import { BOUND, type Container } from "./container";

interface Applied {
  readonly ops: readonly Op[];
  readonly own: number;
}

export class Part {
  #fold: Fold;
  #applied: Applied[] = [];

  constructor(
    readonly address: Address,
    readonly container: Container,
    private readonly maps: KeyMaps,
    /** A tree's levels at this address, {@link Fold}'s. */
    private readonly levels: number,
  ) {
    this.#fold = this.#open();
  }

  get fold(): Fold {
    return this.#fold;
  }

  #open(): Fold {
    const container = this.container;
    return new Fold(
      container.content,
      container.router.clone(),
      this.maps,
      container.reader,
      container.index.clone(),
      this.levels,
      container.directory.clone(),
      container.kind,
    );
  }

  /** One record's ops on this container, or the fold's refusal, the record put back. */
  record(ops: readonly Op[], own: number): Error | undefined {
    const refused = this.#fold.record(ops, own);
    if (refused === undefined) this.#applied.push({ ops, own });
    return refused;
  }

  /** The last record put back: the fold opened again on the documents as stored and every record
   * before it applied again. */
  undo(): void {
    const kept = this.#applied.slice(0, -1);
    this.container.restore();
    this.#fold = this.#open();
    this.#applied = [];
    for (const each of kept) this.record(each.ops, each.own);
  }

  /** The container as `S` holds it: the fold's own objects, read through, never written. */
  get view(): View {
    return this.#fold.view();
  }

  /** The container as it is stored, every document read. */
  get stored(): View {
    const container = this.container;
    return {
      router: container.router,
      chunks: container.chunks,
      ids: container.content === "tree" ? container.ids : [],
      slots: container.slots,
    };
  }

  /** Writes back what the fold touched, re-keying and splitting past {@link BOUND}, at
   * `version`. */
  finish(next: Next, version: number): Folded {
    const folded = this.#fold.finish(BOUND, next, version);
    this.container.wrote(
      folded.chunks,
      folded.ids,
      folded.slots,
      folded.router,
      folded.index,
      folded.directory,
    );
    this.#fold = this.#open();
    this.#applied = [];
    return folded;
  }
}
