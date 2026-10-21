import { inspect } from "../../chunks";

import { opString } from "../text/serde";
import { named } from "../events/name";

/** A header name's characters, the `http` crate's `HeaderName::from_bytes` admits. */
const TOKEN = /^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/;

/**
 * The fetch standard's `Headers` as Convex's runtime defines it (`udf-runtime/src/20_headers.ts`):
 * a list of pairs in insertion order, names lowercased and checked as the `http` crate checks them
 * (`op_headers_normalize_name`), values kept as given.
 */
export class Headers {
  private _headersList: [string, string][];

  [Symbol.iterator](): ArrayIterator<[string, string]> {
    return this._headersList[Symbol.iterator]();
  }

  private _normalizeName(name: unknown, errorPrefix: string): string {
    const text = opString(name);
    if (!TOKEN.test(text)) throw new TypeError(`${errorPrefix}: Invalid name`);
    return text.toLowerCase();
  }

  constructor(init?: unknown) {
    this._headersList = [];
    if (init === undefined) {
      return;
    } else if (init instanceof Array) {
      init.forEach((pair: unknown) => {
        if (Reflect.get(Object(pair), "length") !== 2) {
          throw new TypeError("Failed to construct 'Headers': Invalid value");
        }
        const [name, value] = pairOf(pair);
        this.append(name, String(value));
      });
    } else if (init instanceof Headers) {
      for (const [key, value] of init.entries()) this.append(key, String(value));
    } else {
      const source = init === null ? {} : Object(init);
      for (const key in source) this.append(key, String(Reflect.get(source, key)));
    }
  }

  append(name: unknown, value: unknown): void {
    const normalized = this._normalizeName(name, "Failed to execute 'append' on 'Headers");
    this._headersList.push([normalized, String(value)]);
  }

  delete(name: unknown): void {
    const normalized = this._normalizeName(name, "Failed to execute 'delete' on 'Headers");
    this._headersList = this._headersList.filter(([key]) => key !== normalized);
  }

  entries(): ArrayIterator<[string, string]> {
    return this._headersList[Symbol.iterator]();
  }

  forEach(callback: (value: string, key: string, parent: Headers) => void): void {
    this._headersList.forEach(([key, value]) => {
      callback(value, key, this);
    });
  }

  get(name: unknown): string | null {
    const normalized = this._normalizeName(name, "Failed to execute 'get' on 'Headers");
    const values = this._headersList
      .filter(([key]) => key === normalized)
      .map(([, value]) => value);
    return values.length === 0 ? null : values.join(", ");
  }

  has(name: unknown): boolean {
    const normalized = this._normalizeName(name, "Failed to execute 'has' on 'Headers");
    return this._headersList.find(([key]) => key === normalized) !== undefined;
  }

  keys(): ArrayIterator<string> {
    return this._headersList.map(([key]) => key)[Symbol.iterator]();
  }

  set(name: unknown, value: unknown): void {
    const normalized = this._normalizeName(name, "Failed to execute 'set' on 'Headers");
    this.delete(normalized);
    this.append(normalized, value);
  }

  values(): ArrayIterator<string> {
    return this._headersList.map(([, value]) => value)[Symbol.iterator]();
  }

  inspect(): string {
    const headers: Record<string, string> = {};
    for (const [key, value] of this._headersList) headers[key] = value;
    return `Headers ${inspect(headers)}`;
  }

  getSetCookie(): string[] {
    const normalized = this._normalizeName(
      "set-cookie",
      "Failed to execute 'getSetCookie' on 'Headers",
    );
    return this._headersList.filter(([key]) => key === normalized).map(([, value]) => value);
  }
}

Object.defineProperty(Headers.prototype, Symbol.toStringTag, {
  value: "Headers",
  enumerable: false,
  writable: false,
  configurable: true,
});

/** A pair's first two items, read as array destructuring reads them: through its iterator. */
const pairOf = (pair: unknown): [unknown, unknown] => {
  const source: unknown = Object(pair);
  const method: unknown =
    typeof source === "object" && source !== null
      ? Reflect.get(source, Symbol.iterator)
      : undefined;
  if (typeof method !== "function") throw new TypeError("pair is not iterable");
  const iterator: unknown = Reflect.apply(method, pair, []);
  const next: unknown =
    typeof iterator === "object" && iterator !== null ? Reflect.get(iterator, "next") : undefined;
  if (typeof next !== "function")
    throw new TypeError("Result of the Symbol.iterator method is not an object");
  const item = (): unknown => {
    const step: unknown = Reflect.apply(next, iterator, []);
    if (typeof step !== "object" || step === null)
      throw new TypeError("Iterator result is not an object");
    return Reflect.get(step, "done") ? undefined : Reflect.get(step, "value");
  };
  const name = item();
  return [name, item()];
};

named(Headers, "Headers");
