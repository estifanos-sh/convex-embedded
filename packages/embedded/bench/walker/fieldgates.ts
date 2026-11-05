import { makeFunctionReference } from "convex/server";

import { Author, FieldLog } from "./fieldlog";
import type { Unplaced } from "../../../../docs/spec/fields/log.yaml";

const row = makeFunctionReference<"query">("fieldlog:row");

const print = (line: string): void => {
  process.stdout.write(`${line}\n`);
};

/** The field log's gates of lane dcomp3, beside `FieldReview`'s. */
export class FieldGates {
  constructor(private readonly gate: FieldLog) {}

  static sections(gate: FieldLog): readonly (readonly [string, () => Promise<void>])[] {
    const gates = new FieldGates(gate);
    return [["unplaced: two writers, a record built on its own Head", () => gates.unplaced()]];
  }

  /**
   * {@link Unplaced}: a's record built on its own record that went Head deletes its last scalar
   * while another writer's text stands shown and unnamed by a's frontier: the Head deletes a's
   * scalar, never the other writer's.
   */
  async unplaced(): Promise<void> {
    const { gate } = this;
    const a = await gate.note();
    await a.send([a.whole("-+")]);
    await gate.idle();
    await a.catchUp();
    const other = new Author(gate, a.id, a.cap);
    await other.catchUp();
    await other.send([other.edits([{ path: [], change: { kind: "insert", rank: 0, text: "Q" } }])]);
    const headed = a.record(
      "notes:set",
      (written) => ({ id: a.id, plain: written }),
      (frontier, counter, clock) =>
        a.fold.author(
          frontier,
          [a.writer, counter],
          [a.writer, clock],
          [{ path: [], change: { kind: "insert", rank: 2, text: "ab" } }],
        ),
      "a digest no run renders",
    );
    const built = a.edits([{ path: [], change: { kind: "delete", rank: 3, len: 1 } }]);
    const answers = await a.send([headed, built]);
    await gate.idle();
    const held = (await gate.hosted.query(row, { id: a.id })) as { plain?: string } | null;
    print(
      `  answers ${answers.map(({ outcome }) => outcome).join(", ")}; the row holds ${JSON.stringify(held?.plain)}`,
    );
    gate.check(
      held?.plain === "Q-+a",
      `unplaced: the row holds ${JSON.stringify(held?.plain)}, not "Q-+a": the Head deleted another scalar than the run did`,
    );
  }
}
