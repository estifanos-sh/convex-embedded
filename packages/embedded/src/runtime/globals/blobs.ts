import { Blob } from "./blobs/blob";
import { File } from "./blobs/file";
import type { Globals } from "./globals";
import type { Frozen } from "../../../../../docs/spec/runtime/shim.yaml";

/** {@link Frozen} */
export class Blobs {
  constructor(readonly globals: Globals) {}

  install(): void {
    Object.assign(globalThis, { Blob, File });
  }
}
