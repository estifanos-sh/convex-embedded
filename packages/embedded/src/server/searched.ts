import type { JSONValue } from "convex/values";

import { SearchBuilder } from "../runtime/context/expression";
import { Range } from "./range";
import { Forwarded } from "../lib/forwarded";
import type { Grown } from "../../../../docs/spec/queries/pagination.yaml";
import type { Convex } from "../../../../docs/spec/principles.yaml";

type Chain = {
  search: (fieldName: unknown, query: unknown) => Chain;
  eq: (...args: unknown[]) => Chain;
};

/** {@link Convex} */
class Forward {
  constructor(
    readonly inner: Chain,
    readonly recorded: SearchBuilder,
  ) {}

  search(fieldName: unknown, query: unknown): Forward {
    return new Forward(this.inner.search(fieldName, query), this.recorded.search(fieldName, query));
  }

  eq(...args: unknown[]): Forward {
    return new Forward(this.inner.eq(...args), this.recorded.eq(...args));
  }
}

/** {@link Grown} */
export class Searched {
  /** {@link Convex}, {@link Grown} */
  static encode<B, R, T>(search: (q: B) => R, into: (search: (q: B) => R) => T) {
    return new Forwarded<JSONValue>(
      "A search filter",
      "Search filter callback must return its search filter builder.",
    ).call(
      search,
      into,
      (q) => new Forward(q as unknown as Chain, new SearchBuilder()),
      (built) =>
        built instanceof Forward
          ? [
              built.inner,
              built.recorded
                .export()
                .map(({ type, fieldPath, value }) => [
                  type,
                  Range.spell(fieldPath),
                  Range.spell(value),
                ]),
            ]
          : undefined,
    );
  }
}
