import { Blob } from "./blob";
import { File } from "./file";
import { stringOf } from "./string";
import { named } from "../events/name";

/**
 * The DOM's `FormData` as Convex's runtime defines it (`udf-runtime/src/21_formdata.ts`): names
 * are kept as given, uncoerced; a value is a `File` or its well-formed text.
 */
export class FormData {
  private _entries: unknown[][] = [];

  private addValue(name: unknown, value: unknown): void {
    this._entries.push([name, value]);
  }

  append(name: unknown, value: unknown, filename?: unknown): void {
    if (value instanceof File) {
      this.addValue(name, new File([value], filename ?? value.name, { type: value.type }));
    } else if (value instanceof Blob) {
      this.addValue(name, new File([value], filename ?? "blob", { type: value.type }));
    } else {
      this.addValue(name, stringOf(value).toWellFormed());
    }
  }

  delete(name: unknown): void {
    this._entries = this._entries.filter((entry) => entry[0] !== name);
  }

  *entries(): Generator<unknown[]> {
    for (const [key, value] of this._entries) yield [key, value];
  }

  forEach(
    callback: (value: unknown, key: unknown, parent: FormData) => void,
    thisArg?: unknown,
  ): void {
    this._entries.forEach(([key, value]) => {
      callback.call(thisArg, value, key, this);
    });
  }

  get(name: unknown): unknown {
    const entry = this._entries.find((held) => held[0] === name);
    return entry ? entry[1] : null;
  }

  getAll(name: unknown): unknown[] {
    return this._entries.filter((entry) => entry[0] === name).map((entry) => entry[1]);
  }

  has(name: unknown): boolean {
    return !!this._entries.find((entry) => entry[0] === name);
  }

  keys(): ArrayIterator<unknown> {
    return this._entries.map((entry) => entry[0]).values();
  }

  set(name: unknown, value: unknown, filename?: unknown): void {
    const next =
      value instanceof Blob ? new File([value], filename ?? "") : stringOf(value).toWellFormed();
    let added = false;
    for (let at = 0; at < this._entries.length; at++) {
      const entry = this._entries[at] ?? [];
      if (entry[0] !== name) continue;
      if (added) {
        this._entries.splice(at, 1);
        at--;
      } else {
        entry[1] = next;
        added = true;
      }
    }
    if (!added) this._entries.push([name, next]);
  }

  values(): ArrayIterator<unknown> {
    return this._entries.map((entry) => entry[1]).values();
  }

  [Symbol.iterator](): Generator<unknown[]> {
    return this.entries();
  }
}

Object.defineProperty(FormData.prototype, Symbol.toStringTag, {
  value: "FormData",
  enumerable: false,
  writable: false,
  configurable: true,
});

named(FormData, "FormData");
