import type { GenericDataModel, GenericQueryCtx } from "convex/server";

import { inadmissible } from "../lib/error";
import { Limit } from "../lib/limit";
import { LIMITS } from "../lib/limits";
import { DocumentSize } from "../lib/size";
import { Seal } from "../lib/seal";
import type { Answered } from "./answer";
import type { Cost } from "../../../../docs/spec/sync/pages.yaml";
import type { Grown } from "../../../../docs/spec/queries/pagination.yaml";

type Listed = ["changes", Answered["changes"][number]] | ["files", Answered["files"][number]];
type Change = Answered["changes"][number];

/** {@link Cost} */
const UNSEALED = "0".repeat(Seal.BYTES * 2);

/** {@link Cost} */
export class Sized {
  readonly #answered: Answered = {
    changes: [],
    files: [],
    resultHash: "",
  };
  #bytes = DocumentSize.value(this.#answered);

  constructor(private readonly meta: GenericQueryCtx<GenericDataModel>["meta"]) {}

  get answered(): Answered {
    return this.#answered;
  }

  /** {@link Cost} */
  get bytes(): number {
    return this.#bytes;
  }

  set<K extends keyof Answered>(key: K, value: NonNullable<Answered[K]>): void {
    const held = this.#answered[key];
    this.#count(
      DocumentSize.value({ [key]: value }) -
        (held === undefined ? 2 : DocumentSize.value({ [key]: held })),
    );
    this.#answered[key] = value;
  }

  /** {@link Cost} */
  static wire(
    this: void,
    change: Change,
    sealed: (field: string, digest: string) => string,
    upTo: bigint,
  ):
    | Exclude<Change, { merged?: unknown }>
    | (Omit<Exclude<Change, string>, "merged"> & {
        caps?: { field: string; cap: string; upTo: bigint }[];
      }) {
    if (typeof change === "string") return change;
    const { merged, ...rest } = change;
    if (merged === undefined || merged.length === 0) return rest;
    return {
      ...rest,
      caps: merged.map(({ field, digest }) => ({ field, cap: sealed(field, digest), upTo })),
    };
  }

  add(...[key, item]: Listed): void {
    this.#count(
      DocumentSize.value(
        key === "changes" ? Sized.wire(item, (_field, digest) => `${UNSEALED}${digest}`, 0n) : item,
      ),
    );
    if (key === "changes") this.#answered.changes.push(item);
    else this.#answered.files.push(item);
  }

  /** {@link Grown} */
  get over(): boolean {
    return this.#bytes > LIMITS.functionResultBytes;
  }

  /** {@link Grown} */
  async refuse(bytes = this.#bytes): Promise<never> {
    const { name } = await this.meta.getFunctionMetadata();
    throw inadmissible("limitExceeded", Limit.result(name, bytes));
  }

  #count(bytes: number): void {
    this.#bytes += bytes;
  }
}
