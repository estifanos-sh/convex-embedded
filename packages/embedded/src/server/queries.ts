import { Queried } from "./queried";
import { QueryRun } from "./query";
import { Transport } from "./transport";
import type { Reduced } from "../../../../docs/spec/sync/pages.yaml";

/** {@link Reduced} */
export class Queries {
  readonly #found = new Map<string, Queried | undefined>();

  constructor(
    private readonly source: {
      readonly modules: Readonly<Record<string, Readonly<Record<string, unknown>>>>;
    },
  ) {}

  find(name: string): Queried | undefined {
    if (this.#found.has(name)) return this.#found.get(name);
    const spelled = new Transport(name).spelled;
    const at = spelled.lastIndexOf(":");
    const value = this.source.modules[spelled.slice(0, at)]?.[spelled.slice(at + 1)];
    const held =
      (typeof value === "function" || (typeof value === "object" && value !== null)) &&
      Transport.KEY in value
        ? value[Transport.KEY]
        : undefined;
    const found =
      held instanceof QueryRun
        ? new Queried(held, Transport.visibility(value), spelled, this)
        : undefined;
    this.#found.set(name, found);
    return found;
  }
}
