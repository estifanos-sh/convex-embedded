import type { NativeRun } from "../engine";
import { Unimplemented } from "./blobs/unimplemented";

/**
 * Convex's uncatchable developer error (`udf-runtime/src/helpers.ts`
 * `throwUncatchableDeveloperError`): the function fails with the message alone, whatever catches
 * it, through the engine's `__native.run.fail`.
 */
export class Uncatchable {
  constructor(private readonly run: NativeRun) {}

  fail(message: string): never {
    return this.run.fail(message);
  }

  /** Convex's `throwNotImplementedMethodError`. */
  unimplemented(operation: string, owner: string): never {
    return this.fail(new Unimplemented(operation, owner).message);
  }
}
