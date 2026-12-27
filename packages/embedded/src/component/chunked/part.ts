/** {@link Named} */
import { EmbeddedInvariantError } from "../../lib/error";
import type { Address } from "../../sequence/chunk/fold";
import type { KeyMaps } from "../../sequence/chunk/keymaps";
import type { Router } from "../../sequence/chunk/router";
import type { Container } from "./container";
import { Draft, type Folded, type Stood } from "./draft";
import type { Composed } from "../../../../../docs/spec/fields/kinds.yaml";
import type { Named } from "../../../../../docs/spec/fields/log.yaml";

/** {@link Composed} */
export type Status = "unwritten" | "laid" | "stored";

export class Part {
  #draft: Draft;
  readonly #before: Router;

  constructor(
    readonly address: Address,
    readonly container: Container,
    readonly maps: KeyMaps,
    public status: Status = "stored",
  ) {
    this.#before = container.router.clone();
    this.#draft = this.#open();
  }

  get draft(): Draft {
    return this.#draft;
  }

  #open(): Draft {
    const container = this.container;
    return new Draft(
      container.kind,
      container.router.clone(),
      this.maps,
      container.reader,
      container.index.clone(),
      container.directory.clone(),
      container.valued.clone(),
    );
  }

  /** {@link Paged} */
  stand(documents: readonly Stood[], same: boolean): void {
    const { finished } = this.#draft;
    if (same && finished !== undefined)
      this.container.show(finished.chunks, finished.ids, finished.slots, finished.applied.written);
    else
      for (const { number, payload, bytes } of documents)
        this.container.stand(number, payload, bytes);
  }

  /** {@link Paged} */
  finish(): Folded {
    const { finished, untouched } = this.#draft;
    if (finished === undefined && !untouched)
      throw new EmbeddedInvariantError("chunked: a container's records with no finish");
    const folded = finished ?? this.#draft.unmoved;
    this.container.wrote(
      folded.chunks,
      folded.ids,
      folded.slots,
      folded.router,
      folded.index ?? this.container.index,
      folded.directory ?? this.container.directory,
      folded.encoded,
      folded.applied.written,
      folded.valued,
      folded.applied.dropped,
    );
    /** {@link Composed} */
    for (const map of folded.maps) this.maps.insert(map);
    this.#draft = this.#open();
    return folded;
  }

  /** {@link Named} */
  get before(): Router {
    return this.#before;
  }
}
