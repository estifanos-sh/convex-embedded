import { Blob } from "./blob";
import { named } from "../events/name";

/** The DOM's `File` as Convex's runtime defines it (`udf-runtime/src/09_file.ts`). */
export class File extends Blob {
  _fileName: string;
  _lastModified: unknown;

  constructor(fileParts?: unknown, fileName?: unknown, options?: unknown) {
    super(fileParts, options);
    this._fileName = String(fileName);
    const declared: unknown =
      options === null || options === undefined
        ? undefined
        : Reflect.get(Object(options), "lastModified");
    this._lastModified = declared ?? Date.now();
  }

  get name(): string {
    return this._fileName;
  }

  get lastModified(): unknown {
    return this._lastModified;
  }
}

Object.defineProperty(File.prototype, Symbol.toStringTag, {
  value: "File",
  enumerable: false,
  writable: false,
  configurable: true,
});

named(File, "File");
