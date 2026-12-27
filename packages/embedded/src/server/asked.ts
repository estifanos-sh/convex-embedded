import { v, type Infer } from "convex/values";

import { Value } from "../client/value";
import { compare } from "../lib/compare";
import { record } from "../lib/record";
import { Returned } from "../lib/returned";
import type { Dated, Gone, Rows } from "../../../../docs/spec/files/hosted.yaml";

/** {@link Rows} */
export const askedValidator = () =>
  v.object({ storageId: v.string(), url: v.optional(v.string()), documents: v.array(v.any()) });
type File = Infer<ReturnType<typeof askedValidator>>;

/** {@link Rows}, {@link Gone} */
export type Disclosed =
  | { readonly kind: "gone"; readonly storageId: string }
  | {
      readonly kind: "described" | "served";
      readonly storageId: string;
      /** {@link Dated} */
      readonly dated: boolean;
    };

/** {@link Rows} */
export class Asked {
  readonly #files = new Map<string, File>();

  get listed(): File[] {
    return [...this.#files.values()];
  }

  url(storageId: string, url: string | null): void {
    const file = this.#file(storageId);
    if (url !== null) file.url = url;
  }

  document(storageId: string, document: unknown): void {
    const file = this.#file(storageId);
    /** {@link Rows} */
    if (document !== null) file.documents.push(Value.clone(document));
  }

  absorb(files: readonly File[]): void {
    for (const { storageId, url, documents } of files) {
      const file = this.#file(storageId);
      if (url !== undefined) file.url = url;
      file.documents.push(...documents);
    }
  }

  /** {@link Rows}, {@link Gone} */
  disclosed(result: unknown): Disclosed[] {
    if (this.#files.size === 0) return [];
    const texts = new Set<string>();
    Asked.#texts(result, texts);
    const whole = new Map<string, boolean>();
    const rows = this.listed.flatMap(({ storageId, documents }) =>
      documents.map((document) => ({ name: storageId, fields: record(document), merged: [] })),
    );
    for (const { name, fields } of new Returned().returned(result, rows))
      whole.set(name, whole.get(name) === true || fields?._creationTime !== undefined);
    const out: Disclosed[] = [];
    for (const { storageId, url, documents } of this.#files.values()) {
      if (url === undefined && documents.length === 0) {
        if (texts.has(storageId)) out.push({ kind: "gone", storageId });
        continue;
      }
      const dated = whole.get(storageId) === true;
      if (url !== undefined && texts.has(url)) out.push({ kind: "served", storageId, dated });
      else if (whole.has(storageId)) out.push({ kind: "described", storageId, dated });
    }
    return out.sort((left, right) => compare(left.storageId, right.storageId));
  }

  #file(storageId: string): File {
    const held = this.#files.get(storageId);
    if (held !== undefined) return held;
    const file: File = { storageId, documents: [] };
    this.#files.set(storageId, file);
    return file;
  }

  static #texts(this: void, value: unknown, out: Set<string>): void {
    if (typeof value === "string") out.add(value);
    else if (Array.isArray(value)) for (const item of value) Asked.#texts(item, out);
    else if (!(value instanceof ArrayBuffer))
      for (const item of Object.values(record(value) ?? {})) Asked.#texts(item, out);
  }
}
