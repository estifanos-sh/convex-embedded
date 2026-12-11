import { compare } from "../lib/compare";
import { root, type Declared } from "./disclosure";
import type { Accessors } from "../../../../docs/spec/fields/disclosure.yaml";

/** {@link Accessors} */
export interface Root {
  readonly key: string;
  readonly names: readonly string[];
}

/** {@link Accessors} */
export class Layout {
  readonly roots: readonly Root[];

  constructor(declared: readonly Declared[]) {
    const grouped = new Map<string, string[]>();
    for (const { field } of declared) {
      const key = root(field);
      const under = grouped.get(key) ?? [];
      under.push(field);
      grouped.set(key, under);
    }
    this.roots = [...grouped]
      .map(([key, names]) => ({ key, names }))
      .sort((left, right) => compare(left.key, right.key));
  }
}
