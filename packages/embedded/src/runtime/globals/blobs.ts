import { Blob } from "./blobs/blob";
import { File } from "./blobs/file";
import type { Globals } from "./globals";

/**
 * `Blob` and `File` (`udf-runtime/src/09_file.ts`). `FormData` (`21_formdata.ts`) is installed
 * with the fetch classes, after `Headers`, where Convex's runtime defines it.
 */
export class Blobs {
  constructor(readonly globals: Globals) {}

  install(): void {
    Object.assign(globalThis, { Blob, File });
  }
}
