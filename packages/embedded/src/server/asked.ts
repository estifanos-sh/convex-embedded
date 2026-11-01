import type { GenericDocument, PaginationResult } from "convex/server";

import { Value } from "../client/value";
import type { Lineages } from "./lineage";
import type { Again } from "../../../../docs/spec/fields/disclosure.yaml";

interface Stream {
  readonly rows: GenericDocument[];
  source: AsyncIterator<GenericDocument> | undefined;
  pull: Promise<void> | undefined;
  done: boolean;
}

/** {@link Again} */
export class Asked {
  readonly rows = new Map<string, GenericDocument | null>();
  readonly #documents = new Map<string, Promise<GenericDocument[]>>();
  readonly #pages = new Map<string, Promise<PaginationResult<GenericDocument>>>();
  readonly #calls = new Map<string, Promise<unknown>>();
  readonly #streams = new Map<string, Stream>();

  constructor(readonly lineages: Lineages) {}

  async documents(key: string, read: () => Promise<GenericDocument[]>): Promise<GenericDocument[]> {
    return (await Asked.#once(this.#documents, key, read)).map(Asked.#hand);
  }

  async page(
    key: string,
    read: () => Promise<PaginationResult<GenericDocument>>,
  ): Promise<PaginationResult<GenericDocument>> {
    const page = await Asked.#once(this.#pages, key, read);
    return { ...page, page: page.page.map(Asked.#hand) };
  }

  async call(key: string, read: () => Promise<unknown>): Promise<unknown> {
    return Value.clone(await Asked.#once(this.#calls, key, read));
  }

  async *stream(
    key: string,
    open: () => AsyncIterator<GenericDocument>,
    live: () => void,
  ): AsyncGenerator<GenericDocument> {
    let stream = this.#streams.get(key);
    if (stream === undefined) {
      stream = { rows: [], source: undefined, pull: undefined, done: false };
      this.#streams.set(key, stream);
    }
    for (let at = 0; ; at += 1) {
      while (at >= stream.rows.length) {
        if (stream.done) return;
        live();
        stream.pull ??= Asked.#pull(stream, open);
        await stream.pull;
      }
      const row = stream.rows[at];
      if (row !== undefined) yield Asked.#hand(row);
    }
  }

  async close(): Promise<void> {
    for (const stream of this.#streams.values()) if (!stream.done) await stream.source?.return?.();
    this.#streams.clear();
  }

  static async #pull(
    this: void,
    stream: Stream,
    open: () => AsyncIterator<GenericDocument>,
  ): Promise<void> {
    stream.source ??= open();
    const next = await stream.source.next();
    if (next.done === true) stream.done = true;
    else stream.rows.push(next.value);
    stream.pull = undefined;
  }

  /** A row's own fields stay shared, for the caller to copy; the values nested in it are copied. */
  static #hand(this: void, row: GenericDocument): GenericDocument {
    return Object.values(row).some((value) => typeof value === "object" && value !== null)
      ? Value.clone(row)
      : row;
  }

  static #once<T>(this: void, held: Map<string, Promise<T>>, key: string, read: () => Promise<T>) {
    let answer = held.get(key);
    if (answer === undefined) {
      answer = read();
      held.set(key, answer);
    }
    return answer;
  }
}
