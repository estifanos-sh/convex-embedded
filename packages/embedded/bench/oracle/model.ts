/**
 * The oracle's model: plain Convex run serially (principles.Convex), written apart from the engine
 * (it imports nothing of `src/`). Every write applies in commit order to one row's field. A field's
 * value is held as what a user can tell of it, never as an engine's state: each text character,
 * list item and tree node is a token the history minted once, so a merge is judged by which
 * tokens stand and the orders their writers saw, not by any one tie-break
 * (docs/spec/fields/merge.yaml, Fold; docs/spec/fields/conflicts.yaml, Siblings):
 *
 * - the tokens standing are exactly those inserted and not since deleted, a tree node only under a
 *   parent that stands (docs/spec/fields/conflicts.yaml, Retracted: a node leaves with its subtree);
 * - two tokens a writer saw side by side, or wrote side by side, stay in that order;
 * - a map key, a list item's `v` and a tree node's `v` and `parent` are the last committed write's
 *   (Keyed: by stamp, which is commit order);
 * - a deferred push whose view preceded outside writes not adopted yet, no row logged since them
 *   having seen them, is ordered at its view, before them ({@link Model.ahead};
 *   docs/spec/fields/sequencer.yaml, Lag); the window's adoptions a row's view logged are
 *   stages, each a later adoption's base ({@link Model.log}).
 *
 * An object's nested containers ({@link PARTS}) are each a model of their own kind.
 *
 * A device's own view offline is the model's state when it last synced, plus its unsent writes
 * applied in order (principles.Deterministic).
 *
 * A text written plainly (outside the replicated functions) has no identity but its characters:
 * the next adoption (a settle or a hosted run, docs/spec/fields/log.yaml, Adopted) takes the head's
 * render to the row's text by the text diff (docs/spec/fields/kinds.yaml, Diff: each window deleted
 * and inserted), so every character in a window stands again as a new token, and a concurrent
 * write naming an old one meets it deleted.
 */

import { Rows } from "./rows";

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

/** The count a tree node is born with and no write changes. */
export const counted = (token: string): number => 1 + (Number(token.slice(1)) % 7);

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
  /** Each tree node's count. */
  readonly counts?: ReadonlyMap<string, number>;
  /** An object's parts, each as its kind is observed. */
  readonly parts?: ReadonlyMap<string, Observed>;
}

const NOTHING: Observed = { order: [], v: new Map(), parent: new Map(), keys: new Map() };

/** A text's row as a plain write left it, the version it committed at, and the characters plain
 * writes minted since the last logged adoption. */
interface Plain {
  readonly at: number;
  readonly text: string;
  readonly fresh: ReadonlySet<string>;
}

interface Token {
  readonly present: boolean;
  readonly v?: number;
  readonly parent?: string | null;
}

/** Ordered pairs, the newest first, each list sharing the pairs before its own. */
type Pairs = { readonly pair: readonly [string, string]; readonly rest: Pairs } | undefined;

export class Model {
  #tokens = new Rows<Token>();
  /** The tokens present, kept with `#tokens` by `#put`, so a check walks what stands, not every
   * token minted. */
  #present = new Rows<true>();
  #keys = new Rows<string>();
  /** Pairs `[x, y]`: x before y wherever both stand. */
  #before: Pairs;
  /** A text's tokens as the head last rendered them: what the next adoption diffs from. */
  #rendered: string[] = [];
  /** A text's row as each plain write since the last logged adoption left it. */
  #plains: Plain[] = [];
  /** A text's adoption no row logged: the row's text it took, the tokens it minted, the head's
   * tokens it took out that no write deleted since, and its tokens in order. */
  #adopted:
    | {
        readonly text: string;
        readonly minted: readonly string[];
        readonly out: Set<string>;
        readonly order: readonly string[];
      }
    | undefined;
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

  /** The model as it stands, sharing every state a later change replaces rather than edits. */
  copy(): Model {
    const out = new Model(this.kind);
    for (const [part, model] of this.#parts) out.#parts.set(part, model.copy());
    out.#tokens = this.#tokens;
    out.#present = this.#present;
    out.#keys = this.#keys;
    out.#before = this.#before;
    out.#rendered = this.#rendered;
    out.#plains = this.#plains;
    const adopted = this.#adopted;
    if (adopted !== undefined) out.#adopted = { ...adopted, out: new Set(adopted.out) };
    out.#reminted = this.#reminted;
    return out;
  }

  /** What a reader sees of a token: a text token's character, any other token itself. */
  #shown(token: string): string {
    return this.kind === "text" ? (Array.from(token)[0] ?? "") : token;
  }

  /** The standing token a reader sees as `shown`. */
  #standing(shown: string): string | undefined {
    if (this.kind !== "text") return shown;
    if (this.#index === undefined) {
      this.#index = new Map();
      for (const token of this.#present.keys()) this.#index.set(Array.from(token)[0] ?? "", token);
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

  /** A plain write of a text committed at version `at`: the row now holds `text`, `fresh` the
   * characters it minted. */
  plain(at: number, text: string, fresh: readonly string[], part?: string): void {
    if (part !== undefined) return this.#part(part)?.plain(at, text, fresh);
    const minted = new Set(this.#plains[this.#plains.length - 1]?.fresh ?? []);
    for (const each of fresh) minted.add(each);
    this.#plains = [...this.#plains, { at, text, fresh: minted }];
  }

  /** The head's render, as a settle showed it: the base the next adoption diffs from. */
  base(observed: Observed): void {
    for (const [part, model] of this.#parts) model.base(observed.parts?.get(part) ?? NOTHING);
    if (this.kind !== "text") return;
    this.#rendered = observed.order.map((shown) => this.#standing(shown) ?? shown);
    this.#adopted = undefined;
    this.#plains = [];
  }

  /** The adoption of what plain writes at or below version `upto` left in the row ({@link Model}):
   * the last logged adoption's render, or the head's, taken to the row's text. A reader in the
   * window adopts in its view alone, and every reader of one row text derives the same adoption
   * (docs/spec/fields/log.yaml, Adopted), so an adoption of the text the last one took is that one,
   * and one of another text stands in its place: what the last minted never stood, and what it
   * took out stands again. */
  adopt(upto = Number.POSITIVE_INFINITY): void {
    for (const model of this.#parts.values()) model.adopt(upto);
    let plain: Plain | undefined;
    for (const each of this.#plains) if (each.at <= upto) plain = each;
    if (plain === undefined) return;
    if (this.#adopted?.text === plain.text) return;
    if (this.#adopted !== undefined) {
      for (const token of this.#adopted.minted) this.#mark(token, false);
      for (const token of this.#adopted.out) this.#mark(token, true);
    }
    const old = this.#rendered;
    const next = Array.from(plain.text);
    this.#index = undefined;
    const out = new Set<string>();
    const [minted, order]: [string[], string[]] = [[], []];
    let kept = 0;
    for (const window of windows(
      old.map((token) => this.#shown(token)),
      next,
    )) {
      order.push(...old.slice(kept, window.from));
      for (const token of old.slice(window.from, window.to)) {
        const held = this.#tokens.get(token);
        if (held === undefined || !held.present) continue;
        this.#mark(token, false);
        out.add(token);
      }
      const tokens = next.slice(window.at, window.at + window.len).map((shown) => {
        if (plain.fresh.has(shown)) return shown;
        this.#reminted += 1;
        return `${shown}#${this.#reminted}`;
      });
      this.apply({
        op: "insert",
        tokens,
        after: old[window.from - 1] ?? null,
        before: old[window.to] ?? null,
      });
      minted.push(...tokens);
      order.push(...tokens);
      kept = window.to;
    }
    order.push(...old.slice(kept));
    this.#adopted = { text: plain.text, minted, out, order };
  }

  /** The adoption through version `upto`, logged by the row of a view that took it: it stands, and
   * the next adoption diffs from its render (docs/spec/fields/log.yaml, Adopted). */
  log(upto: number): void {
    for (const model of this.#parts.values()) model.log(upto);
    if (!this.#plains.some((each) => each.at <= upto)) return;
    this.adopt(upto);
    const adopted = this.#adopted;
    if (adopted === undefined) return;
    this.#rendered = [...adopted.order];
    this.#adopted = undefined;
    this.#plains = this.#plains.filter((each) => each.at > upto);
  }

  /** The row's first value, its tokens in order. */
  seed(observed: Observed): void {
    for (const [part, model] of this.#parts) model.seed(observed.parts?.get(part) ?? NOTHING);
    let last: string | undefined;
    for (const token of observed.order) {
      this.#put(token, {
        present: true,
        ...(observed.v.has(token) ? { v: observed.v.get(token) } : {}),
        ...(observed.parent.has(token) ? { parent: observed.parent.get(token) } : {}),
      });
      if (last !== undefined && this.#siblings(last, token)) this.#ordered(last, token);
      last = token;
    }
    for (const [key, value] of observed.keys) this.#keys = this.#keys.with(key, value);
    this.#rendered = [...observed.order];
  }

  #mark(token: string, present: boolean): void {
    const held = this.#tokens.get(token);
    if (held !== undefined) this.#put(token, { ...held, present });
  }

  #put(token: string, held: Token): void {
    this.#tokens = this.#tokens.with(token, held);
    this.#present = held.present ? this.#present.with(token, true) : this.#present.without(token);
  }

  #ordered(x: string, y: string): void {
    this.#before = { pair: [x, y], rest: this.#before };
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
          this.#put(token, {
            present: true,
            ...(intent.v === undefined ? {} : { v: intent.v }),
            ...(intent.parent === undefined ? {} : { parent: intent.parent }),
          });
          if (last !== null) this.#ordered(last, token);
          last = token;
        }
        if (last !== null && intent.before !== null) this.#ordered(last, intent.before);
        return;
      }
      case "delete": {
        if (!this.#tokens.has(intent.token)) return;
        this.#mark(intent.token, false);
        this.#adopted?.out.delete(intent.token);
        return;
      }
      case "set": {
        const held = this.#tokens.get(intent.token);
        if (held === undefined) return;
        this.#put(intent.token, { ...held, v: intent.v });
        return;
      }
      case "assign":
        this.#keys =
          intent.value === null
            ? this.#keys.without(intent.key)
            : this.#keys.with(intent.key, intent.value);
        return;
      case "part":
        return this.#part(intent.part)?.apply(intent.intent);
    }
  }

  /** `effects`, a push's whose view preceded the outside writes `outside`, ordered before them:
   * applied, then every register those writes set applied again. Inserts and deletes fold to one
   * state in any order, a deleted item rendering nothing whatever is set on it later
   * (docs/spec/fields/conflicts.yaml, Tombstone), so only a key's value and an item's `v` are
   * written again. */
  ahead(effects: readonly Intent[], outside: readonly Intent[]): void {
    for (const intent of effects) this.apply(intent);
    for (const intent of outside) if (Model.#register(intent)) this.apply(intent);
  }

  static #register(this: void, intent: Intent): boolean {
    if (intent.op === "part") return Model.#register(intent.intent);
    return intent.op === "assign" || intent.op === "set";
  }

  /** Whether `token` stands: present and, in a tree, under a parent that stands, a root under
   * none. */
  #stands(token: string, depth = this.#tokens.size): boolean {
    const held = this.#tokens.get(token);
    if (held === undefined || !held.present) return false;
    if (this.kind !== "tree" || held.parent === undefined || held.parent === null) return true;
    return depth > 0 && this.#stands(held.parent, depth - 1);
  }

  /** How `observed` differs from the model, or `undefined` where it does not. A `covering` look
   * allows tokens the model does not hold, in any order. */
  differs(observed: Observed, covering = false): string | undefined {
    for (const [part, model] of this.#parts) {
      const differs = model.differs(observed.parts?.get(part) ?? NOTHING, covering);
      if (differs !== undefined) return `${part}: ${differs}`;
    }
    const at = new Map<string, number>();
    for (const [index, shown] of observed.order.entries()) {
      const token = this.#standing(shown) ?? shown;
      if (at.has(token)) return `token ${JSON.stringify(shown)} shown twice`;
      at.set(token, index);
    }
    // The token checks walk what is present; a failure walks every token once more to report the
    // first in the order it was minted.
    const present = [...this.#present.keys()].filter((token) => this.#stands(token));
    if (present.some((token) => !at.has(token))) {
      const missing: string[] = [];
      for (const token of this.#tokens.keys())
        if (this.#stands(token) && !at.has(token)) missing.push(token);
      return `lost ${missing.length} token(s): ${show(missing.map((token) => this.#shown(token)))}`;
    }
    const extra = observed.order.filter((shown) => {
      return !this.#stands(this.#standing(shown) ?? shown);
    });
    if (extra.length > 0 && !covering)
      return `${extra.length} token(s) shown that no write left: ${show(extra)}`;
    const pairs: (readonly [string, string])[] = [];
    for (let each = covering ? undefined : this.#before; each !== undefined; each = each.rest)
      pairs.push(each.pair);
    for (const [x, y] of pairs.reverse()) {
      const [ax, ay] = [at.get(x), at.get(y)];
      if (ax !== undefined && ay !== undefined && ax > ay)
        return `order: ${JSON.stringify(this.#shown(x))} was written before ${JSON.stringify(this.#shown(y))}, shown after`;
    }
    const wrong = (token: string, held: Token): string | undefined => {
      if (held.v !== undefined && observed.v.get(token) !== held.v)
        return `${JSON.stringify(token)}.v: ${observed.v.get(token)} shown, ${held.v} last written`;
      if (held.parent !== undefined && observed.parent.get(token) !== held.parent)
        return `${JSON.stringify(token)}.parent: ${observed.parent.get(token)} shown, ${held.parent} written`;
      return undefined;
    };
    const differing = (token: string): boolean => {
      const held = this.#tokens.get(token);
      return held !== undefined && wrong(token, held) !== undefined;
    };
    if (present.some(differing))
      for (const [token, held] of this.#tokens.entries()) {
        if (!this.#stands(token)) continue;
        const differs = wrong(token, held);
        if (differs !== undefined) return differs;
      }
    for (const [token, count] of observed.counts ?? [])
      if (count !== counted(token))
        return `${JSON.stringify(token)}.n: ${count} shown, ${counted(token)} written`;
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

/** docs/spec/fields/kinds.yaml, Diff: the rule read plainly, apart from the engine's automaton. */
function windows(
  old: readonly string[],
  next: readonly string[],
): { from: number; to: number; at: number; len: number }[] {
  const trim = (a: readonly string[], b: readonly string[]): [number, number] => {
    let head = 0;
    while (head < a.length && head < b.length && a[head] === b[head]) head += 1;
    let tail = 0;
    while (
      tail < Math.min(a.length, b.length) - head &&
      a[a.length - 1 - tail] === b[b.length - 1 - tail]
    )
      tail += 1;
    return [head, tail];
  };
  const [prefix, suffix] = trim(old, next);
  const base = old.slice(prefix, old.length - suffix);
  const now = next.slice(prefix, next.length - suffix);
  if (base.length === 0 || now.length === 0)
    return base.length === 0 && now.length === 0
      ? []
      : [{ from: prefix, to: old.length - suffix, at: prefix, len: now.length }];
  const joined = base.join("");
  const unit: number[] = [];
  base.forEach((ch, at) => {
    for (let index = 0; index < ch.length; index += 1) unit.push(at);
  });
  const phrases: { at: number; base: number; len: number }[] = [];
  for (let at = 0; at < now.length;) {
    let [lo, hi] = [0, now.length - at];
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1;
      if (joined.includes(now.slice(at, at + mid).join(""))) lo = mid;
      else hi = mid - 1;
    }
    if (lo === 0) {
      at += 1;
      continue;
    }
    const start = unit[joined.indexOf(now.slice(at, at + lo).join(""))] ?? 0;
    phrases.push({ at, base: start, len: lo });
    at += lo;
  }
  const best: [number, number][] = [];
  phrases.forEach((phrase, index) => {
    let found: [number, number] = [0, -1];
    for (let before = 0; before < index; before += 1) {
      const held = phrases[before];
      const score = best[before]?.[0] ?? 0;
      if (held !== undefined && held.base + held.len <= phrase.base && score > found[0])
        found = [score, before];
    }
    best.push([found[0] + phrase.len, found[1]]);
  });
  let last = -1;
  best.forEach(([score], index) => {
    if (score > (best[last]?.[0] ?? 0)) last = index;
  });
  const chain: { at: number; base: number; len: number }[] = [];
  for (let at = last; at >= 0; at = best[at]?.[1] ?? -1) {
    const phrase = phrases[at];
    if (phrase !== undefined) chain.unshift(phrase);
  }
  const out: { from: number; to: number; at: number; len: number }[] = [];
  let [was, is] = [0, 0];
  for (const phrase of [...chain, { at: now.length, base: base.length, len: 0 }]) {
    const gap = [base.slice(was, phrase.base), now.slice(is, phrase.at)] as const;
    const [head, tail] = trim(gap[0], gap[1]);
    if (head + tail < Math.max(gap[0].length, gap[1].length))
      out.push({
        from: prefix + was + head,
        to: prefix + phrase.base - tail,
        at: prefix + is + head,
        len: gap[1].length - head - tail,
      });
    was = phrase.base + phrase.len;
    is = phrase.at + phrase.len;
  }
  return out;
}
