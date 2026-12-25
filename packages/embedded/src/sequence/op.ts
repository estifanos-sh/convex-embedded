/** {@link Expected} */
import type { Value } from "convex/values";

import { Reader } from "../lib/reader";
import { Writer as Bytes } from "../lib/writer";
import type { Id } from "./id";
import { Writers } from "./codec";
import type { Expected } from "../../../../docs/spec/fields/ids.yaml";

export type Step = { readonly key: string } | { readonly item: Id };
export type Path = readonly Step[];

export type Change =
  | { readonly kind: "insert"; readonly rank: number; readonly text: string }
  | { readonly kind: "delete"; readonly rank: number; readonly len: number }
  | {
      readonly kind: "mark";
      readonly from: number;
      readonly to: number;
      readonly key: string;
      readonly value: Value | undefined;
    };

export function writePath(out: Bytes, path: Path, ids: Writers): void {
  out.count(path.length);
  for (const step of path) {
    if ("key" in step) {
      out.byte(0);
      out.str(step.key);
    } else {
      out.byte(1);
      ids.id(out, step.item);
    }
  }
}

export function readPath(reader: Reader, ids: Writers): Path {
  const count = reader.count();
  const path: Step[] = [];
  for (let at = 0; at < count; at++)
    path.push(reader.tag(2) === 0 ? { key: reader.str() } : { item: ids.readId(reader) });
  return path;
}
