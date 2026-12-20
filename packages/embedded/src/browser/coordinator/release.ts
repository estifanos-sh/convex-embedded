import type { Behind, Tabs } from "../../../../../docs/spec/sync/upgrade.yaml";
import { compare } from "../../lib/compare";

/** {@link Behind} {@link Tabs} */
export class Release {
  constructor(
    readonly core: readonly [number, number, number],
    readonly pre: readonly string[] | undefined,
  ) {}

  static decode(input: unknown): Release | undefined {
    if (typeof input !== "string") return undefined;
    const plus = input.indexOf("+");
    const version = plus < 0 ? input : input.slice(0, plus);
    if (
      plus >= 0 &&
      !input
        .slice(plus + 1)
        .split(".")
        .every(identifier)
    )
      return undefined;
    const dash = version.indexOf("-");
    const pre = dash < 0 ? undefined : version.slice(dash + 1).split(".");
    if (
      pre?.some(
        (part) => !identifier(part) || (/^[0-9]+$/.test(part) && numeric(part) === undefined),
      )
    )
      return undefined;
    const [major, minor, patch, ...rest] = (dash < 0 ? version : version.slice(0, dash))
      .split(".")
      .map(numeric);
    if (major === undefined || minor === undefined || patch === undefined || rest.length > 0)
      return undefined;
    return new Release([major, minor, patch], pre);
  }

  /** {@link Behind} */
  later(other: Release): boolean {
    return this.order(other) > 0;
  }

  private order(other: Release): number {
    for (let index = 0; index < 3; index++) {
      const order = Math.sign(this.core[index] - other.core[index]);
      if (order !== 0) return order;
    }
    if (this.pre === undefined || other.pre === undefined)
      return this.pre === other.pre ? 0 : this.pre === undefined ? 1 : -1;
    for (let index = 0; ; index++) {
      const left = this.pre[index];
      const right = other.pre[index];
      if (left === undefined || right === undefined)
        return left === right ? 0 : left === undefined ? -1 : 1;
      const a = numeric(left);
      const b = numeric(right);
      const order =
        a !== undefined && b !== undefined
          ? Math.sign(a - b)
          : a !== undefined
            ? -1
            : b !== undefined
              ? 1
              : compare(left, right);
      if (order !== 0) return order;
    }
  }
}

function identifier(part: string): boolean {
  return /^[0-9A-Za-z-]+$/.test(part);
}

function numeric(part: string): number | undefined {
  return /^(0|[1-9][0-9]*)$/.test(part) && Number.isSafeInteger(Number(part))
    ? Number(part)
    : undefined;
}
