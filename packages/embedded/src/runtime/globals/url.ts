import { inspect } from "../chunks";

import type { NativeUrl, UrlPart, UrlParts } from "../engine";
import type { Globals } from "./globals";
import type { Parsed } from "../../../../../docs/spec/runtime/shim.yaml";

type Pair = [string, string];

/** {@link Parsed} */
export class Urls {
  constructor(readonly globals: Globals) {}

  install(): void {
    const native: NativeUrl = this.globals.engine.natives.url;
    const pairsKey = Symbol("_searchParamPairs");
    const updateKey = Symbol("_urlObjectUpdate");

    class URLSearchParamsIterator<T> {
      #params: URLSearchParams;
      #at = 0;
      #map: (key: string, value: string) => T;

      constructor(params: URLSearchParams, map: (key: string, value: string) => T) {
        this.#params = params;
        this.#map = map;
      }

      next(): IteratorResult<T, undefined> {
        const pair = this.#params[pairsKey][this.#at];
        if (pair === undefined) return { value: undefined, done: true };
        this.#at += 1;
        return { value: this.#map(pair[0], pair[1]), done: false };
      }

      [Symbol.iterator](): this {
        return this;
      }
    }
    Object.setPrototypeOf(
      URLSearchParamsIterator.prototype,
      Object.getPrototypeOf(Object.getPrototypeOf([][Symbol.iterator]())),
    );
    Object.defineProperty(URLSearchParamsIterator.prototype, "next", {
      value: Reflect.get(URLSearchParamsIterator.prototype, "next"),
      writable: true,
      enumerable: true,
      configurable: true,
    });
    Object.defineProperty(URLSearchParamsIterator.prototype, Symbol.toStringTag, {
      value: "URLSearchParams Iterator",
      enumerable: false,
      writable: false,
      configurable: true,
    });

    class URLSearchParams {
      [pairsKey]: Pair[] = [];
      [updateKey]: ((update: { searchParams: Pair[] }) => void) | undefined = undefined;
      // docs/spec/runtime/shim.yaml, Parsed
      static #iterate<T>(
        params: URLSearchParams,
        map: (key: string, value: string) => T,
      ): URLSearchParamsIterator<T> {
        if (params === undefined || params === null) {
          throw new TypeError(`Cannot read properties of ${String(params)} (reading 'anonymous')`);
        }
        if (!(#createIterator in Object(params))) {
          throw new TypeError("Receiver must be an instance of class anonymous");
        }
        return params.#createIterator(map);
      }

      #createIterator<T>(map: (key: string, value: string) => T): URLSearchParamsIterator<T> {
        return new URLSearchParamsIterator(this, map);
      }

      constructor(init?: unknown) {
        this[pairsKey] = [];
        if (init === undefined) {
          this[pairsKey] = [];
          return;
        }
        if (typeof init === "string") {
          const text = init.toWellFormed();
          this[pairsKey] = native.pairs(text.startsWith("?") ? text.slice(1) : text);
          return;
        }
        if (init !== null && (typeof init === "object" || typeof init === "function")) {
          const method: unknown = Reflect.get(init, Symbol.iterator);
          if (typeof method === "function") {
            for (const item of steps(Reflect.apply(method, init, []))) {
              const pair = spread(item);
              if (pair.length !== 2) {
                throw new TypeError(
                  "Failed to construct 'URLSearchParams': Failed to construct 'URLSearchParams': Sequence initializer must only contain pair elements",
                );
              }
              this.append(pair[0], pair[1]);
            }
            return;
          }
        }
        if (init === null || (typeof init !== "object" && typeof init !== "function")) {
          throw new TypeError("Reflect.ownKeys called on non-object");
        }
        const record = new Map<string, string>();
        for (const key of Reflect.ownKeys(init)) {
          if (Object.getOwnPropertyDescriptor(init, key)?.enumerable === true) {
            record.set(usv(key), usv(Reflect.get(init, key)));
          }
        }
        for (const [key, value] of record) this.append(key, value);
      }

      _updateUrl(): void {
        const update = this[updateKey];
        if (update !== undefined) update({ searchParams: this[pairsKey] });
      }

      append(name: unknown, value: unknown): void {
        this[pairsKey].push([usv(name), usv(value)]);
        this._updateUrl();
      }

      delete(name: unknown, value?: unknown): void {
        const key = usv(name);
        const only = value === undefined ? undefined : usv(value);
        this[pairsKey] = this[pairsKey].filter(
          ([held, heldValue]) => held !== key || (only !== undefined && heldValue !== only),
        );
        this._updateUrl();
      }

      entries(): URLSearchParamsIterator<Pair> {
        return URLSearchParams.#iterate(this, (key, value) => [key, value]);
      }

      forEach(callbackFn: (value: string, key: string, parent: URLSearchParams) => void): void {
        this[pairsKey].forEach(([key, value]) => {
          callbackFn(value, key, this);
        });
      }

      get(name: unknown): string | null {
        return this.getAll(name)[0] ?? null;
      }

      getAll(name: unknown): string[] {
        const key = usv(name);
        const values: string[] = [];
        const pairs: unknown = this[pairsKey];
        // docs/spec/runtime/shim.yaml, Parsed
        if (!Array.isArray(pairs)) throw new TypeError("this[Q] is not iterable");
        for (const [held, value] of pairs) {
          if (held === key) values.push(value);
        }
        return values;
      }

      has(name: unknown, value?: unknown): boolean {
        const key = usv(name);
        const only = value === undefined ? undefined : usv(value);
        return this[pairsKey].some(
          ([held, heldValue]) => held === key && (only === undefined || heldValue === only),
        );
      }

      keys(): URLSearchParamsIterator<string> {
        return URLSearchParams.#iterate(this, (key) => key);
      }

      set(name: unknown, value: unknown): void {
        const key = usv(name);
        const next = usv(value);
        let found = false;
        this[pairsKey] = this[pairsKey].filter((pair) => {
          if (pair[0] !== key) return true;
          if (found) return false;
          found = true;
          pair[1] = next;
          return true;
        });
        if (!found) this[pairsKey].push([key, next]);
        this._updateUrl();
      }

      get size(): number {
        return this[pairsKey].length;
      }

      sort(): void {
        this[pairsKey].sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0));
        this._updateUrl();
      }

      toString(): string {
        return native.serialize(this[pairsKey]);
      }

      toJSON(): object {
        return {};
      }

      [Symbol.iterator](): URLSearchParamsIterator<Pair> {
        return URLSearchParams.#iterate(this, (key, value) => [key, value]);
      }

      values(): URLSearchParamsIterator<string> {
        return URLSearchParams.#iterate(this, (_key, value) => value);
      }

      inspect(): string {
        const pairs = this[pairsKey];
        const inner =
          pairs.length === 0
            ? ""
            : ` ${pairs.map(([key, value]) => `${inspect(key)} => ${inspect(value)}`).join(", ")} `;
        return `${this.constructor.name} {${inner}}`;
      }
    }

    class URL {
      #urlInfo: UrlParts;
      #searchParams: URLSearchParams;

      // docs/spec/runtime/shim.yaml, Parsed
      static #parts(url: URL): UrlParts {
        if (url === undefined || url === null) {
          throw new TypeError(`Cannot read properties of ${String(url)} (reading '#e')`);
        }
        if (!(#urlInfo in Object(url))) {
          throw new TypeError(
            "Cannot read private member #e from an object whose class did not declare it",
          );
        }
        return url.#urlInfo;
      }

      static #params(url: URL): URLSearchParams {
        if (url === undefined || url === null) {
          throw new TypeError(`Cannot read properties of ${String(url)} (reading '#t')`);
        }
        if (!(#searchParams in Object(url))) {
          throw new TypeError(
            "Cannot read private member #t from an object whose class did not declare it",
          );
        }
        return url.#searchParams;
      }

      static canParse(url: unknown, base?: unknown): boolean {
        try {
          new URL(url, base);
          return true;
        } catch {
          return false;
        }
      }

      static parse(url: unknown, base?: unknown): URL | null {
        try {
          return new URL(url, base);
        } catch {
          return null;
        }
      }

      constructor(url: unknown, base?: unknown) {
        let baseHref: string | null = null;
        if (base !== undefined) {
          baseHref = base instanceof URL ? base.href : usv(base);
        }
        const href = url instanceof URL ? url.href : usv(url);
        this.#urlInfo = native.parse(href, baseHref);
        this.#searchParams = new URLSearchParams(this.#urlInfo.search);
        this.#searchParams[updateKey] = this.#updateUrl.bind(this);
      }

      get hash(): string {
        return URL.#parts(this).hash;
      }

      set hash(hash: unknown) {
        URL.#change(this, "hash", hash);
      }

      get host(): string {
        return URL.#parts(this).host;
      }

      set host(host: unknown) {
        URL.#change(this, "host", host);
      }

      get hostname(): string {
        return URL.#parts(this).hostname;
      }

      set hostname(hostname: unknown) {
        URL.#change(this, "hostname", hostname);
      }

      get href(): string {
        return URL.#parts(this).href;
      }

      set href(href: unknown) {
        URL.#change(this, "href", href);
      }

      get origin(): string {
        return URL.#parts(this).origin;
      }

      get password(): string {
        return URL.#parts(this).password;
      }

      set password(password: unknown) {
        URL.#change(this, "password", password);
      }

      get pathname(): string {
        return URL.#parts(this).pathname;
      }

      set pathname(pathname: unknown) {
        URL.#change(this, "pathname", pathname);
      }

      get port(): string {
        return URL.#parts(this).port;
      }

      set port(port: unknown) {
        URL.#change(this, "port", port);
      }

      get protocol(): string {
        return URL.#parts(this).protocol;
      }

      set protocol(protocol: unknown) {
        URL.#change(this, "protocol", protocol);
      }

      get search(): string {
        return URL.#parts(this).search;
      }

      set search(search: unknown) {
        URL.#change(this, "search", search);
      }

      get searchParams(): URLSearchParams {
        return URL.#params(this);
      }

      get username(): string {
        return URL.#parts(this).username;
      }

      set username(username: unknown) {
        URL.#change(this, "username", username);
      }

      toString(): string {
        return this.href;
      }

      toJSON(): string {
        return this.href;
      }

      // docs/spec/runtime/shim.yaml, Parsed
      static #change(url: URL, part: UrlPart, value: unknown): void {
        if (url === undefined || url === null) {
          throw new TypeError(`Cannot read properties of ${String(url)} (reading 'r')`);
        }
        if (!(#urlInfo in Object(url))) {
          throw new TypeError("Receiver must be an instance of class r");
        }
        url.#apply(part, usv(value));
      }

      #updateUrl(update: { searchParams: Pair[] }): void {
        this.#apply("searchParams", update.searchParams);
      }

      #apply(part: UrlPart, value: string | Pair[]): void {
        this.#urlInfo = native.update(this.href, part, value);
        this.#searchParams[pairsKey] = native.pairs(this.#urlInfo.search.slice(1));
      }

      inspect(): string {
        const fields = {
          href: this.href,
          origin: this.origin,
          protocol: this.protocol,
          username: this.username,
          password: this.password,
          host: this.host,
          hostname: this.hostname,
          port: this.port,
          pathname: this.pathname,
          hash: this.hash,
          search: this.search,
        };
        return `${this.constructor.name} ${inspect(fields)}`;
      }
    }

    for (const [name, value] of [
      ["URLSearchParamsIterator", URLSearchParamsIterator],
      ["URLSearchParams", URLSearchParams],
      ["URL", URL],
    ] as const) {
      Object.defineProperty(value, "name", { value: name, configurable: true });
    }
    for (const [name, value] of [
      ["URLSearchParams", URLSearchParams],
      ["URL", URL],
    ] as const) {
      Object.defineProperty(value.prototype, Symbol.toStringTag, {
        value: name,
        enumerable: false,
        writable: false,
        configurable: true,
      });
      Object.defineProperty(globalThis, name, {
        value,
        writable: true,
        enumerable: true,
        configurable: true,
      });
    }
  }
}

/** {@link Parsed} */
function usv(value: unknown): string {
  if (typeof value === "symbol") throw new TypeError("Cannot convert a Symbol value to a string");
  return String(value).toWellFormed();
}

/** {@link Parsed} */
function* steps(iterator: unknown): Generator<unknown, void, undefined> {
  if (iterator === null || (typeof iterator !== "object" && typeof iterator !== "function")) {
    throw new TypeError("Result of the Symbol.iterator method is not an object");
  }
  const next: unknown = Reflect.get(iterator, "next");
  // docs/spec/runtime/shim.yaml, Parsed
  let finished = false;
  try {
    for (;;) {
      finished = true;
      if (typeof next !== "function") throw new TypeError("next is not a function");
      const result: unknown = Reflect.apply(next, iterator, []);
      if (result === null || (typeof result !== "object" && typeof result !== "function")) {
        throw new TypeError(`Iterator result ${String(result)} is not an object`);
      }
      if (Reflect.get(result, "done")) return;
      const value: unknown = Reflect.get(result, "value");
      finished = false;
      yield value;
    }
  } finally {
    if (!finished) {
      const close: unknown = Reflect.get(iterator, "return");
      if (typeof close === "function") Reflect.apply(close, iterator, []);
    }
  }
}

/** {@link Parsed} */
function spread(value: unknown): unknown[] {
  const method: unknown =
    value === null || value === undefined ? undefined : Reflect.get(Object(value), Symbol.iterator);
  if (typeof method !== "function") throw new TypeError("u is not iterable");
  return [...steps(Reflect.apply(method, value, []))];
}
