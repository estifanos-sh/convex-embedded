import type { Uncaught } from "../../../../../../docs/spec/runtime/shim.yaml";
/** {@link Uncaught} */
export class Unimplemented {
  constructor(
    readonly operation: string,
    readonly owner: string,
    readonly detail?: string,
  ) {}

  get message(): string {
    const base = `Not implemented: ${this.operation} for ${this.owner}`;
    const suggestion =
      "Consider calling an action defined in Node.js instead (https://docs.convex.dev/functions/actions).";
    return this.detail === undefined
      ? `${base}. ${suggestion}`
      : `${base}: ${this.detail}. ${suggestion}`;
  }
}
