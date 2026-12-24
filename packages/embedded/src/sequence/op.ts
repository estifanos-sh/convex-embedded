/** {@link Expected} */
import type { Value } from "convex/values";

import { Reader } from "../lib/reader";
import { Writer as Bytes } from "../lib/writer";
import type { Id } from "./id";
import { Writers } from "./codec";
import type { Marks } from "../../../../docs/spec/fields/conflicts.yaml";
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
      /** {@link Marks} */
      readonly covers: readonly (readonly [Id, number])[];
    }
  | {
      readonly kind: "place";
      readonly parent: Id | undefined;
      readonly rank: number;
      readonly values: readonly Value[];
    }
  | {
      readonly kind: "retract";
      readonly parent: Id | undefined;
      readonly rank: number;
      readonly id: Id;
    }
  | {
      readonly kind: "move";
      readonly from: Id | undefined;
      readonly at: number;
      readonly to: Id | undefined;
      readonly rank: number;
      readonly id: Id;
    }
  | { readonly kind: "assign"; readonly key: string; readonly value: Value }
  | { readonly kind: "unset"; readonly key: string }
  | { readonly kind: "add"; readonly value: Value }
  | { readonly kind: "remove"; readonly value: Value }
  // docs/spec/fields/conflicts.yaml, Exact
  | { readonly kind: "count"; readonly delta: number }
  | { readonly kind: "cell"; readonly value: Value }
  | { readonly kind: "clear" };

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
