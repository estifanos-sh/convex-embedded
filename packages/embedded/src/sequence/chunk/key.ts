import { compare } from "../../lib/compare";
import { Author, namedPlace } from "./author";
import type { Tie } from "./tie";
import type { Named as Table } from "../../../../../docs/spec/fields/ids.yaml";
import type { Born } from "../../../../../docs/spec/fields/merge.yaml";

export type Inc = number;

export type Minter = "device" | "deployment";

/** {@link Table} */
export type Who = number | Named;

export interface Named {
  readonly named: number;
}

export const OWN: Named = { named: 0 };

/** {@link Born} */
export const DICTIONARY = 2 ** 31;

export type El =
  | { readonly kind: "inc"; readonly inc: Inc }
  | { readonly kind: "off"; readonly off: number }
  | { readonly kind: "escape"; readonly inc: Inc }
  | {
      readonly kind: "at";
      readonly position: number;
      readonly author: Author;
      readonly tie: Tie;
    };

export type Run = readonly El[];

const RANK = { inc: 0, off: 1, escape: 2, at: 3 } as const;
const MINTERS = { device: 0, deployment: 1 } as const;

const who = (a: Who, b: Who): number => {
  if (typeof a === "number") return typeof b === "number" ? compare(a, b) : -1;
  return typeof b === "number" ? 1 : compare(a.named, b.named);
};

export function incElement(inc: Inc): El {
  return { kind: "inc", inc };
}

export function offElement(off: number): El {
  return { kind: "off", off };
}

export function elementPosition(element: El | undefined): number | undefined {
  if (element?.kind === "at") return element.position;
  return element?.kind === "escape" ? -1 : undefined;
}

export function elementOrder(a: El, b: El): number {
  if (a.kind === "off" && b.kind === "off") return compare(a.off, b.off);
  if ((a.kind === "inc" && b.kind === "inc") || (a.kind === "escape" && b.kind === "escape"))
    return compare(a.inc, b.inc);
  if (a.kind === "at" && b.kind === "at")
    return (
      compare(a.position, b.position) ||
      a.tie.order(b.tie) ||
      compare(MINTERS[a.author.minter], MINTERS[b.author.minter])
    );
  return compare(RANK[a.kind], RANK[b.kind]);
}

export function elementNames(a: El, b: El): number {
  return a.kind === "at" && b.kind === "at" ? who(a.author.who, b.author.who) : 0;
}

export function sameElement(a: El, b: El): boolean {
  return a.kind === b.kind && elementOrder(a, b) === 0 && elementNames(a, b) === 0;
}

export function rawOrder(a: readonly (El | undefined)[], b: readonly (El | undefined)[]): number {
  const n = Math.min(a.length, b.length);
  for (let index = 0; index < n; index++) {
    const x = a[index];
    const y = b[index];
    if (x === undefined || y === undefined) break;
    const order = elementOrder(x, y);
    if (order !== 0) return order;
  }
  if (a.length !== b.length) return compare(a.length, b.length);
  for (let index = 0; index < n; index++) {
    const x = a[index];
    const y = b[index];
    if (x === undefined || y === undefined) break;
    const order = elementNames(x, y);
    if (order !== 0) return order;
  }
  return 0;
}

export class Key {
  constructor(
    readonly run: Run,
    readonly off: number | undefined,
  ) {}

  static char(run: Run, off: number): Key {
    return new Key(run, off);
  }

  get length(): number {
    return this.run.length + (this.off === undefined ? 0 : 1);
  }

  at(index: number): El | undefined {
    const element = this.run[index];
    if (element !== undefined) return element;
    return index === this.run.length && this.off !== undefined ? offElement(this.off) : undefined;
  }

  get inc(): Inc | undefined {
    const first = this.run[0];
    return first?.kind === "inc" ? first.inc : undefined;
  }

  raw(other: Key): number {
    const n = Math.min(this.length, other.length);
    for (let index = 1; index < n; index++) {
      const a = this.at(index);
      const b = other.at(index);
      if (a === undefined || b === undefined) break;
      const order = elementOrder(a, b);
      if (order !== 0) return order;
    }
    if (this.length !== other.length) return compare(this.length, other.length);
    for (let index = 1; index < n; index++) {
      const a = this.at(index);
      const b = other.at(index);
      if (a === undefined || b === undefined) break;
      const order = elementNames(a, b);
      if (order !== 0) return order;
    }
    return 0;
  }
}

export function sameRun(a: Run, b: Run): boolean {
  if (a === b) return true;
  if (a.length !== b.length) return false;
  for (let index = 0; index < a.length; index++) {
    const x = a[index];
    const y = b[index];
    if (x === undefined || y === undefined || !sameElement(x, y)) return false;
  }
  return true;
}

export function runAuthor(run: Run): Author | undefined {
  const last = run[run.length - 1];
  return last?.kind === "at" && run.length >= 3 ? last.author : undefined;
}

export function runTie(run: Run): Tie | undefined {
  const last = run[run.length - 1];
  return last?.kind === "at" && run.length >= 3 ? last.tie : undefined;
}

export function runLevels(run: Run): number {
  return 1 + Math.floor(run.length / 2);
}

export function resolveRun(run: Run, names: readonly number[]): Run {
  if (!run.some((element) => element.kind === "at" && namedPlace(element.author.who) !== undefined))
    return run;
  return run.map((element) =>
    element.kind === "at"
      ? {
          kind: "at",
          position: element.position,
          author: element.author.resolved(names),
          tie: element.tie,
        }
      : element,
  );
}

export function withinRun(key: Key, run: Run): boolean {
  if (key.length <= run.length) return false;
  for (let index = 0; index < run.length; index++) {
    const a = key.run[index];
    const b = run[index];
    if (a === undefined || b === undefined || !sameElement(a, b)) return false;
  }
  return true;
}
