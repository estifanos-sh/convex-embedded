/**
 * The oracle's model: plain Convex run serially (Principle 1), written apart from the engine (it
 * imports nothing of `src/`). Every write applies in commit order to one row's field. A field's
 * value is held as what a user can tell of it, never as an engine's state: each text character,
 * list item and tree node is a token the history minted once, so a merge is judged by which
 * tokens stand and the orders their writers saw, not by any one tie-break
 * (docs/spec/fields/merge.yaml, Fold; docs/spec/fields/conflicts.yaml, Siblings):
 *
 * - the tokens standing are exactly those inserted and not since deleted;
 * - two tokens a writer saw side by side, or wrote side by side, stay in that order;
 * - a map key, a list item's `v` and a tree node's `v` and `parent` are the last committed write's
 *   (Keyed: by stamp, which is commit order);
 * - a deferred push whose view preceded outside writes not adopted yet, no row logged since them
 *   having seen them, is ordered at its view, before them ({@link Model.ahead};
 *   docs/spec/fields/sequencer.yaml, Lag).
 *
 * An object's nested containers ({@link PARTS}) are each a model of their own kind.
 *
 * A device's own view offline is the model's state when it last synced, plus its unsent writes
 * applied in order (Principle 4).
 *
 * A text written plainly (outside the replicated functions) has no identity but its characters:
 * the next adoption (a settle or a hosted run, docs/spec/fields/log.yaml, Adopted) takes the head's
 * render to the row's text by the text diff (docs/spec/fields/kinds.yaml, Diff: prefix and suffix
 * trimmed, the window deleted and inserted), so every character in the window stands again as a
 * new token, and a concurrent write naming an old one meets it deleted.
 */

export type Kind = "text" | "list" | "tree" | "map" | "object";

/** An object's nested containers, each held as a model of its own kind: a text, a list and a tree
 * of plain objects, a nested map with a text of its own, and the object's plain keys. */
export const PARTS: readonly (readonly [string, Exclude<Kind, "object">])[] = [
  ["title", "text"],
  ["items", "list"],
  ["nodes", "tree"],
  ["meta", "map"],
  ["note", "text"],
  ["top", "map"],
];

/** A write as its author meant it, resolved against the view it was written on. */
export type Intent =
  | {
      readonly op: "insert";
      readonly tokens: readonly string[];
      readonly after: string | null;
      readonly before: string | null;
      readonly parent?: string | null;
      readonly v?: number;
    }
  | { readonly op: "delete"; readonly token: string }
  | { readonly op: "set"; readonly token: string; readonly v: number }
  | { readonly op: "assign"; readonly key: string; readonly value: string | null }
  /** A write of one of an object's {@link PARTS}. */
  | { readonly op: "part"; readonly part: string; readonly intent: Intent };

/** What a reader observes of a field, as tokens: decoded from the value it read. */
export interface Observed {
  readonly order: readonly string[];
  readonly v: ReadonlyMap<string, number>;
  readonly parent: ReadonlyMap<string, string | null>;
  readonly keys: ReadonlyMap<string, string>;
  /** An object's parts, each as its kind is observed. */
  readonly parts?: ReadonlyMap<string, Observed>;
}

const NOTHING: Observed = { order: [], v: new Map(), parent: new Map(), keys: new Map() };

interface Token {
  present: boolean;
  v?: number;
  parent?: string | null;
  /** A `set` committed after a `delete` of it: whether it stands again is the spec's choice. */
  open?: true;
}

export class Model {
  readonly #tokens = new Map<string, Token>();
  readonly #keys = new Map<string, string>();
  /** Pairs `[x, y]`: x before y wherever both stand. */
  readonly #before: [string, string][] = [];
  /** A text's tokens as the head last rendered them: what the next adoption diffs from. */
  #rendered: string[] = [];
  /** A text's row as plain writes left it since the last adoption, and the characters they minted. */
  #plain: { readonly text: string; readonly fresh: ReadonlySet<string> } | undefined;
  #reminted = 0;
  /** A text's standing tokens by character, built when read, dropped when a token moves. */
  #index: Map<string, string> | undefined;
  readonly #parts = new Map<string, Model>();

  constructor(readonly kind: Kind) {
    if (kind === "object")
      for (const [part, inner] of PARTS) this.#parts.set(part, new Model(inner));
  }

  #part(part: string): Model | undefined {
    return this.#parts.get(part);
  }

  copy(): Model {
    const out = new Model(this.kind);
    for (const [part, model] of this.#parts) out.#parts.set(part, model.copy());
    for (const [token, held] of this.#tokens) out.#tokens.set(token, { ...held });
    for (const [key, value] of this.#keys) out.#keys.set(key, value);
    out.#before.push(...this.#before);
    out.#rendered = [...this.#rendered];
    out.#plain = this.#plain;
    out.#reminted = this.#reminted;
    return out;
  }

  /** What a reader sees of a token: a text token's character, any other token itself. */
  #shown(token: string): string {
    return this.kind === "text" ? token.charAt(0) : token;
  }

  /** The standing token a reader sees as `shown`. */
  #standing(shown: string): string | undefined {
    if (this.kind !== "text") return shown;
    if (this.#index === undefined) {
      this.#index = new Map();
      for (const [token, held] of this.#tokens)
        if (held.present) this.#index.set(token.charAt(0), token);
    }
    return this.#index.get(shown);
  }

  /** `intent` as written over this state: each character it names, the token standing as it. */
  ids(intent: Intent): Intent {
    if (intent.op === "part")
      return { ...intent, intent: this.#part(intent.part)?.ids(intent.intent) ?? intent.intent };
    if (this.kind !== "text") return intent;
    const id = (shown: string | null): string | null =>
      shown === null ? null : (this.#standing(shown) ?? shown);
    switch (intent.op) {
      case "insert":
        return { ...intent, after: id(intent.after), before: id(intent.before) };
      case "delete":
        return { ...intent, token: id(intent.token) ?? intent.token };
      default:
        return intent;
    }
  }

  /** A plain write of a text: the row now holds `text`, `fresh` the characters it minted. */
  plain(text: string, fresh: readonly string[], part?: string): void {
    if (part !== undefined) return this.#part(part)?.plain(text, fresh);
    const minted = new Set(this.#plain?.fresh ?? []);
    for (const each of fresh) minted.add(each);
    this.#plain = { text, fresh: minted };
  }

  /** The head's render, as a settle showed it: the base the next adoption diffs from. */
  base(observed: Observed): void {
    for (const [part, model] of this.#parts) model.base(observed.parts?.get(part) ?? NOTHING);
    if (this.kind !== "text") return;
    this.#rendered = observed.order.map((shown) => this.#standing(shown) ?? shown);
  }

  /** The adoption of what plain writes left in the row since the last ({@link Model}). */
  adopt(): void {
    for (const model of this.#parts.values()) model.adopt();
    const plain = this.#plain;
    if (plain === undefined) return;
    this.#plain = undefined;
    const old = this.#rendered;
    const next = plain.text.split("");
    let prefix = 0;
    while (
      prefix < old.length &&
      prefix < next.length &&
      this.#shown(old[prefix] ?? "") === next[prefix]
    )
      prefix += 1;
    let suffix = 0;
    while (
      suffix < old.length - prefix &&
      suffix < next.length - prefix &&
      this.#shown(old[old.length - 1 - suffix] ?? "") === next[next.length - 1 - suffix]
    )
      suffix += 1;
    this.#index = undefined;
    for (const token of old.slice(prefix, old.length - suffix)) {
      const held = this.#tokens.get(token);
      if (held !== undefined) held.present = false;
    }
    const tokens = next.slice(prefix, next.length - suffix).map((shown) => {
      if (plain.fresh.has(shown)) return shown;
      this.#reminted += 1;
      return `${shown}#${this.#reminted}`;
    });
    this.apply({
      op: "insert",
      tokens,
      after: old[prefix - 1] ?? null,
      before: old[old.length - suffix] ?? null,
    });
  }

  /** The row's first value, its tokens in order. */
  seed(observed: Observed): void {
    for (const [part, model] of this.#parts) model.seed(observed.parts?.get(part) ?? NOTHING);
    let last: string | undefined;
    for (const token of observed.order) {
      this.#tokens.set(token, {
        present: true,
        ...(observed.v.has(token) ? { v: observed.v.get(token) } : {}),
        ...(observed.parent.has(token) ? { parent: observed.parent.get(token) } : {}),
      });
      if (last !== undefined && this.#siblings(last, token)) this.#before.push([last, token]);
      last = token;
    }
    for (const [key, value] of observed.keys) this.#keys.set(key, value);
    this.#rendered = [...observed.order];
  }

  #siblings(a: string, b: string): boolean {
    if (this.kind !== "tree") return true;
    return this.#tokens.get(a)?.parent === this.#tokens.get(b)?.parent;
  }

  apply(intent: Intent): void {
    this.#index = undefined;
    switch (intent.op) {
      case "insert": {
        let last = intent.after;
        for (const token of intent.tokens) {
          this.#tokens.set(token, {
            present: true,
            ...(intent.v === undefined ? {} : { v: intent.v }),
            ...(intent.parent === undefined ? {} : { parent: intent.parent }),
          });
          if (last !== null) this.#before.push([last, token]);
          last = token;
        }
        if (last !== null && intent.before !== null) this.#before.push([last, intent.before]);
        return;
      }
      case "delete": {
        const held = this.#tokens.get(intent.token);
        if (held !== undefined) held.present = false;
        return;
      }
      case "set": {
        const held = this.#tokens.get(intent.token);
        if (held === undefined) return;
        held.v = intent.v;
        if (!held.present) held.open = true;
        return;
      }
      case "assign":
        if (intent.value === null) this.#keys.delete(intent.key);
        else this.#keys.set(intent.key, intent.value);
        return;
      case "part":
        return this.#part(intent.part)?.apply(intent.intent);
    }
  }

  /** `effects`, a push's whose view preceded the outside writes `outside`, ordered before them:
   * applied, then every register those writes set applied again. Inserts and deletes fold to one
   * state in any order, so only a key's value and an item's `v` are written again. */
  ahead(effects: readonly Intent[], outside: readonly Intent[]): void {
    for (const intent of effects) this.apply(intent);
    for (const intent of outside) if (Model.#register(intent)) this.apply(intent);
  }

  static #register(this: void, intent: Intent): boolean {
    if (intent.op === "part") return Model.#register(intent.intent);
    return intent.op === "assign" || intent.op === "set";
  }

  /** How `observed` differs from the model, or `undefined` where it does not. */
  differs(observed: Observed): string | undefined {
    for (const [part, model] of this.#parts) {
      const differs = model.differs(observed.parts?.get(part) ?? NOTHING);
      if (differs !== undefined) return `${part}: ${differs}`;
    }
    const at = new Map<string, number>();
    for (const [index, shown] of observed.order.entries()) {
      const token = this.#standing(shown) ?? shown;
      if (at.has(token)) return `token ${JSON.stringify(shown)} shown twice`;
      at.set(token, index);
    }
    const missing: string[] = [];
    for (const [token, held] of this.#tokens) {
      if (held.open === true) continue;
      if (held.present && !at.has(token)) missing.push(token);
    }
    if (missing.length > 0)
      return `lost ${missing.length} token(s): ${show(missing.map((token) => this.#shown(token)))}`;
    const extra = observed.order.filter((shown) => {
      const held = this.#tokens.get(this.#standing(shown) ?? shown);
      return held === undefined || (!held.present && held.open !== true);
    });
    if (extra.length > 0)
      return `${extra.length} token(s) shown that no write left: ${show(extra)}`;
    for (const [x, y] of this.#before) {
      const [ax, ay] = [at.get(x), at.get(y)];
      if (ax !== undefined && ay !== undefined && ax > ay)
        return `order: ${JSON.stringify(this.#shown(x))} was written before ${JSON.stringify(this.#shown(y))}, shown after`;
    }
    for (const [token, held] of this.#tokens) {
      if (!held.present || held.open === true) continue;
      if (held.v !== undefined && observed.v.get(token) !== held.v)
        return `${JSON.stringify(token)}.v: ${observed.v.get(token)} shown, ${held.v} last written`;
      if (held.parent !== undefined && observed.parent.get(token) !== held.parent)
        return `${JSON.stringify(token)}.parent: ${observed.parent.get(token)} shown, ${held.parent} written`;
    }
    const keys = [...new Set([...this.#keys.keys(), ...observed.keys.keys()])].sort();
    for (const key of keys)
      if (this.#keys.get(key) !== observed.keys.get(key))
        return `key ${key}: ${observed.keys.get(key)} shown, ${this.#keys.get(key)} last written`;
    return undefined;
  }
}

const show = (tokens: readonly string[]): string =>
  tokens
    .slice(0, 6)
    .map((token) => JSON.stringify(token))
    .join(", ") + (tokens.length > 6 ? ", ..." : "");
