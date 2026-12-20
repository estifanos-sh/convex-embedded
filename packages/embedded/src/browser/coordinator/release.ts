import type { Behind, Tabs } from "../../../../../docs/spec/sync/upgrade.yaml";

/** {@link Behind} {@link Tabs} */
export class Release {
  constructor(
    readonly core: readonly [number, number, number],
    readonly pre: readonly string[] | undefined,
  ) {}

  static decode(input: unknown): Release | undefined {
    if (typeof input !== "string") return undefined;
    const [version = ""] = input.split("+", 1);
    const dash = version.indexOf("-");
    const core = (dash < 0 ? version : version.slice(0, dash)).split(".");
    const parts = core.map((part) => (/^(0|[1-9][0-9]*)$/.test(part) ? Number(part) : undefined));
    const [major, minor, patch] = parts;
    if (parts.length !== 3 || major === undefined || minor === undefined || patch === undefined)
      return undefined;
    return new Release(
      [major, minor, patch],
      dash < 0 ? undefined : version.slice(dash + 1).split("."),
    );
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
      const numbers = [left, right].map((part) =>
        /^(0|[1-9][0-9]*)$/.test(part) ? Number(part) : undefined,
      );
      const [a, b] = numbers;
      const order =
        a !== undefined && b !== undefined
          ? Math.sign(a - b)
          : a !== undefined
            ? -1
            : b !== undefined
              ? 1
              : left < right
                ? -1
                : left > right
                  ? 1
                  : 0;
      if (order !== 0) return order;
    }
  }
}
