import { Id, WRITER, Writer } from "../../sequence/id";
import type { Change, Edit, Path, Step } from "../../sequence/op";

/**
 * A Head record's edits are the run's compile, made at its push before the sequencer has minted
 * its ids: they mint under a placeholder writer from clock 0, and the sequencer renames each id they
 * mint into the deployment writer's clock when it places them (§2.1), so no Head id depends on
 * when the push ran. The placeholder is in the deployment's namespace, and no writer derives its
 * author bytes, all ones.
 */
export class Remap {
  static readonly PLACEHOLDER: Writer = (() => {
    const bytes = new Uint8Array(WRITER).fill(0xff);
    bytes[0] = 0x02;
    return new Writer(bytes);
  })();

  /** `edits` with each placeholder id `(P, c)` named `(deployment, clock + c)`. */
  static head(this: void, edits: readonly Edit[], clock: number): Edit[] {
    const to = Writer.deployment();
    const id = (held: Id): Id =>
      held.writer.equals(Remap.PLACEHOLDER) ? new Id(to, clock + held.clock) : held;
    const parent = (held: Id | undefined): Id | undefined =>
      held === undefined ? undefined : id(held);
    const path = (held: Path): Path =>
      held.map((step): Step => ("item" in step ? { item: id(step.item) } : step));
    const change = (held: Change): Change => {
      switch (held.kind) {
        case "mark":
          return { ...held, covers: held.covers.map(([first, len]) => [id(first), len] as const) };
        case "place":
          return { ...held, parent: parent(held.parent) };
        case "retract":
          return { ...held, parent: parent(held.parent), id: id(held.id) };
        case "move":
          return { ...held, from: parent(held.from), to: parent(held.to), id: id(held.id) };
        default:
          return held;
      }
    };
    return edits.map((edit) => ({ path: path(edit.path), change: change(edit.change) }));
  }
}
