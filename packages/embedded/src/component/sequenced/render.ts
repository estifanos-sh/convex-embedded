import type { Value } from "convex/values";

import { EmbeddedInvariantError } from "../../lib/error";
import { Pager } from "../../sequence/digest";
import type { Kind } from "../../sequence/schema";
import type { State } from "../../sequence/state";
import type { QueryCtx } from "../server";
import { Copy } from "./copy";
import type { Head } from "./fields";
import { Versions } from "./versions";

/**
 * A field as a hosted read renders it at a seq: a text's copy, any other kind's canonical state
 * rendered, read from immutable documents only.
 */
export class Render {
  constructor(private readonly db: QueryCtx["db"]) {}

  /** canonical(seq) of a field of a kind other than text. */
  async state(doc: Head, seq: number): Promise<State> {
    const kind: Kind = doc.kind;
    const state = await new Versions(this.db, doc.field, kind).state(seq);
    if (state === undefined) throw new EmbeddedInvariantError("sequencer: a state below the floor");
    return state;
  }

  async value(doc: Head, seq = doc.seq): Promise<Value> {
    const kind: Kind | undefined = doc.kind;
    if (kind === undefined || kind.kind === "text") {
      const text = await new Copy(this.db, doc.field).text(seq);
      if (text === undefined) throw new EmbeddedInvariantError("sequencer: a text below the floor");
      return text;
    }
    return (await this.state(doc, seq)).render([]);
  }

  /** The root of a field of a kind other than text at `seq`. */
  async root(doc: Head, seq = doc.seq): Promise<Uint8Array> {
    return new Pager().root(await this.state(doc, seq));
  }
}
