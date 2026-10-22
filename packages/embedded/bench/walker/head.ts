/**
 * The v2 engine's per-op cost in TypeScript, the TS half of `crates/bench` `V2` (`v2`): each
 * patch of a sequential trace is a record of one writer resolved at the head (its `B`) and placed
 * there, as the deployment's sequencer places a record whose base is the head. One JSON line per
 * trace: the time per patch, the record bytes, and whether the text reached the trace's end.
 */
import { LIMITS } from "../../src/lib/limits";
import { Writer as Bytes } from "../../src/lib/writer";
import { Writer } from "../../src/sequence/id";
import type { Change } from "../../src/sequence/op";
import { Writers } from "../../src/sequence/v2/codec";
import { Mint } from "../../src/sequence/v2/mint";
import { Edit } from "../../src/sequence/v2/ops";
import { Text } from "../../src/sequence/v2/text";
import { Hashes } from "../../src/sequence/v2/view";

interface Txn {
  readonly patches: readonly (readonly [number, number, string])[];
}

export class Head {
  readonly #text = new Text(0);
  readonly #mint = new Mint(Writer.replica("race"), 0);
  #seq = 0;

  /** Place one patch, `remove` chars at `index` and then `insert` there; answers its record's bytes. */
  apply(index: number, remove: number, insert: string): number {
    const changes: Change[] = [];
    if (remove > 0) changes.push({ kind: "delete", rank: index, len: remove });
    if (insert !== "") changes.push({ kind: "insert", rank: index, text: insert });
    this.#seq += 1;
    const edits = this.#text.resolve(
      changes,
      {
        writer: this.#mint.writer,
        base: this.#seq - 1,
        pin: 0,
        seq: this.#seq,
        own: true,
        names: false,
      },
      this.#mint,
    );
    return Bytes.encode((out) => {
      const ids = new Writers();
      for (const form of edits) if (form.kind === "text") new Edit([], form).write(out, ids);
    }, 64).length;
  }

  get text(): string {
    return this.#text.render();
  }

  /** The field's view root, hashing whatever the patches since the last read left unhashed. */
  root(): Uint8Array {
    return this.#text.root(new Hashes());
  }

  /**
   * Replay the trace `text` read from `path` and answer its line. `roots` is when the view root
   * is read: never (`none`), after every patch (`op`), or after each sequencer batch (`batch`).
   */
  static replay(
    path: string,
    text: string,
    roots: "none" | "op" | "batch",
  ): Record<string, unknown> {
    const loaded = JSON.parse(text) as {
      readonly endContent: string;
      readonly txns: readonly Txn[];
    };
    const race = new Head();
    let patches = 0;
    let bytes = 0;
    const started = performance.now();
    for (const txn of loaded.txns)
      for (const [index, remove, insert] of txn.patches) {
        bytes += race.apply(index, remove, insert);
        patches += 1;
        if (roots === "op" || (roots === "batch" && patches % LIMITS.sequencerBatch === 0))
          race.root();
      }
    if (roots !== "none") race.root();
    const ms = performance.now() - started;
    return {
      trace: path,
      roots,
      patches,
      ms,
      usPerOp: (ms * 1000) / patches,
      recordBytes: bytes,
      end: race.text === loaded.endContent,
    };
  }
}
