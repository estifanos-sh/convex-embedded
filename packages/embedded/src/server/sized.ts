import type { GenericDataModel, GenericQueryCtx } from "convex/server";

import { inadmissible } from "../lib/error";
import { Limit } from "../lib/limit";
import { LIMITS } from "../lib/limits";
import { DocumentSize } from "../lib/size";
import type { Answered } from "./answer";
import type { Cost } from "../../../../docs/spec/sync/pages.yaml";

type Listed = ["changes", Answered["changes"][number]] | ["files", Answered["files"][number]];

/** {@link Cost} */
export class Sized {
  readonly #answered: Answered = {
    prints: new ArrayBuffer(0),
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

  async set<K extends keyof Answered>(key: K, value: NonNullable<Answered[K]>): Promise<void> {
    const held = this.#answered[key];
    await this.#count(
      DocumentSize.value({ [key]: value }) -
        (held === undefined ? 2 : DocumentSize.value({ [key]: held })),
    );
    this.#answered[key] = value;
  }

  async add(...[key, item]: Listed): Promise<void> {
    await this.#count(DocumentSize.value(item));
    if (key === "changes") this.#answered.changes.push(item);
    else this.#answered.files.push(item);
  }

  async #count(bytes: number): Promise<void> {
    this.#bytes += bytes;
    if (this.#bytes <= LIMITS.functionResultBytes) return;
    const { name } = await this.meta.getFunctionMetadata();
    throw inadmissible("limitExceeded", Limit.result(name, this.#bytes));
  }
}
