import { EmbeddedInvariantError } from "../lib/error";
import type { FieldValue, ScalarRun, ScalarSelector } from "./binding";
import type { Diff } from "./diff";
import type { Editor } from "./editor";

/**
 * A write of one collaborative field, compiled into its editor's verbs. Every splice names base
 * indexes, and the editor's `locate` answers the field as the mutation found it, so the device
 * authoring the group and the deployment verifying it compile the same commands from the same cut.
 */
export class Patch {
  constructor(
    private readonly editor: Editor,
    private readonly located?: ReadonlyMap<number, ScalarSelector<unknown>>,
  ) {}

  /** The base indexes a text diff's splices name: each removed scalar, and each insert's anchor. */
  static indexes(diff: Diff): number[] {
    const indexes = new Set<number>();
    for (const change of diff.changes) {
      if (change.type !== "splice") continue;
      if (change.index > 0 && change.insert !== "") indexes.add(change.index - 1);
      for (let index = change.index; index < change.index + change.remove; index += 1)
        indexes.add(index);
    }
    return [...indexes];
  }

  async write(diff: Diff): Promise<void> {
    const { editor } = this;
    for (const change of diff.changes) {
      switch (change.type) {
        case "splice": {
          if (change.remove > 0) await editor.retract({ scalars: await this.#runs(change) });
          if (change.insert === "") break;
          const before = change.index === 0 ? null : await this.#locate(change.index - 1);
          await editor.insert({
            at: before === null ? { type: "start" } : { type: "after", anchor: before },
            text: change.insert,
          });
          break;
        }
        case "delta":
          await editor.add({ delta: change.delta });
          break;
        case "member": {
          const value = change.value as FieldValue<unknown>;
          await (change.add ? editor.add({ value }) : editor.retract({ value }));
          break;
        }
        case "key":
          await (change.value === undefined
            ? editor.retract({ key: change.key })
            : editor.assign({ key: change.key, value: change.value as FieldValue<unknown> }));
          break;
      }
    }
  }

  async #locate(index: number): Promise<ScalarSelector<unknown>> {
    const located = this.located?.get(index) ?? (await this.editor.locate({ index }))?.id;
    if (located === undefined)
      throw new EmbeddedInvariantError(`A text diff names index ${index} past its base.`);
    return located;
  }

  /** The base scalars a splice removes, as the runs one insertion wrote consecutively. */
  async #runs(change: { index: number; remove: number }): Promise<ScalarRun<unknown>[]> {
    const runs: ScalarRun<unknown>[] = [];
    for (let at = change.index; at < change.index + change.remove; at += 1) {
      const id = await this.#locate(at);
      const open = runs.at(-1);
      if (
        open !== undefined &&
        open.operationId.key === id.operationId.key &&
        open.scalarOffset + open.count === id.scalarOffset
      ) {
        runs[runs.length - 1] = { ...open, count: open.count + 1 };
        continue;
      }
      runs.push({ operationId: id.operationId, scalarOffset: id.scalarOffset, count: 1 });
    }
    return runs;
  }
}
