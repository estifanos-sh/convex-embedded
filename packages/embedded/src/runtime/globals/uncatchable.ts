import type { NativeRun } from "../engine";
import { Unimplemented } from "./blobs/unimplemented";
import type { Uncaught } from "../../../../../docs/spec/runtime/shim.yaml";

/** {@link Uncaught} */
export class Uncatchable {
  constructor(private readonly run: NativeRun) {}

  fail(message: string): never {
    return this.run.fail(message);
  }

  /** {@link Uncaught} */
  unimplemented(operation: string, owner: string): never {
    return this.fail(new Unimplemented(operation, owner).message);
  }
}
