/**
 * Convex's `throwNotImplementedMethodError` (`udf-runtime/src/helpers.ts`): what its runtime
 * leaves out of a web class fails the function with this text, uncatchably (`Uncatchable`).
 */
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
