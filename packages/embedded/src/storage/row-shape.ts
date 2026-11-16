import { DocumentSize } from "../lib/size";

export const ID = "_id";
export const CREATION_TIME = "_creationTime";
/** A plan step that places the id or the creation time instead of a shape's field. */
export const PLACE_ID = -1;
export const PLACE_CREATION_TIME = -2;

/**
 * The names a table's rows carry their fields under (`Shape` in `crates/value`), with what reading
 * a row under them needs, built once for every page that names it: the order a row's fields are
 * placed in (the shape's, with the id and creation time among them), each name's part of a
 * document's Convex size, and the names joined by NULs as a native walk takes them.
 */
export class RowShape {
  readonly plan: readonly number[];
  readonly sizes: readonly number[];
  readonly joined: string;
  readonly held: ReadonlySet<string>;

  constructor(readonly names: readonly string[]) {
    const plan: number[] = [];
    const system: [string, number][] = [
      [CREATION_TIME, PLACE_CREATION_TIME],
      [ID, PLACE_ID],
    ];
    let next = 0;
    for (let index = 0; index < names.length; index++) {
      while (next < system.length && system[next][0] < names[index]) plan.push(system[next++][1]);
      plan.push(index);
    }
    while (next < system.length) plan.push(system[next++][1]);
    this.plan = plan;
    const size = new DocumentSize();
    this.sizes = names.map((name) => size.utf8(name) + 1);
    this.joined = names.join("\0");
    this.held = new Set(names);
  }
}
