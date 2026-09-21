/**
 * Text: ordered Unicode scalars, and the marks that span them.
 *
 * A mark names the scalars it was authored over, and then extends — or does not — over content
 * inserted later at its boundaries. Which way it extends is the affinity the author chose, and the
 * decision is made against the topology that author could see, never the one that exists now.
 */

import { byBytes, comparePriority, ordinal } from "./located.js";
import type { Located, OperationOf } from "./model.js";
import type { Mark, Observation } from "./observe.js";
import type { State } from "./state.js";

type TextMark = Located<OperationOf<"textMarkAssign" | "textMarkRetract">>;

export type Scalar = {
  readonly id: string;
  readonly value: string;
  readonly after: string | null;
  readonly priority: Located["priority"];
  readonly contributor: string;
  readonly operation: string;
};

export class Text {
  readonly #state: State;

  constructor(state: State) {
    this.#state = state;
  }

  /** One insertion contributes one scalar per code point, chained so each anchors the next. */
  static topology(operations: readonly Located[]): Scalar[] {
    const scalars: Scalar[] = [];
    for (const item of operations) {
      if (item.operation.type !== "textInsert") continue;
      let after = item.operation.afterScalarId;
      let offset = 0;
      for (const value of item.operation.text) {
        const id = `${item.operation.id}/${offset}`;
        scalars.push({
          id,
          value,
          after,
          priority: item.priority,
          contributor: item.group.id,
          operation: item.operation.id,
        });
        after = id;
        offset += 1;
      }
    }
    const children = new Map<string | null, Scalar[]>();
    for (const scalar of scalars) {
      const bucket = children.get(scalar.after) ?? [];
      bucket.push(scalar);
      children.set(scalar.after, bucket);
    }
    for (const bucket of children.values()) {
      bucket.sort((left, right) => comparePriority(right.priority, left.priority));
    }
    const ordered: Scalar[] = [];
    const visit = (anchor: string | null): void => {
      for (const scalar of children.get(anchor) ?? []) {
        ordered.push(scalar);
        visit(scalar.id);
      }
    };
    visit(null);
    return ordered;
  }

  /**
   * Whether one mark covers one scalar.
   *
   * A scalar the mark explicitly named is always covered. Beyond that a scalar is covered only if
   * it was *unknown* to the author — content that arrived after the fact — and falls inside the
   * span the author's own anchors describe. A scalar the author could already see and chose not to
   * name is never swept in later.
   */
  covers(mark: TextMark, scalar: Scalar, topology: readonly Scalar[]): boolean {
    const { scalarIds, affinity } = mark.operation;
    if (new Set(scalarIds).has(scalar.id)) return true;

    const authorOperations = this.#state.authorView(mark);
    const seen = new Set(authorOperations.map(({ operation }) => operation.id));
    const authorTopology = Text.topology(authorOperations.filter((i) => seen.has(i.operation.id)));

    const known =
      this.#state.dependencies(mark.group).has(scalar.contributor) ||
      (scalar.contributor === mark.group.id &&
        BigInt(scalar.operation.slice(scalar.operation.lastIndexOf(":") + 1)) <
          ordinal(mark.operation));
    if (known) return false;

    const authorRetracted = new Set(
      authorOperations.flatMap(({ operation }) =>
        operation.type === "textRetract" ? operation.scalarIds : [],
      ),
    );
    const authorVisible = authorTopology.filter(({ id }) => !authorRetracted.has(id));
    const first = authorVisible.findIndex(({ id }) => id === scalarIds[0]);
    const last = authorVisible.findIndex(({ id }) => id === scalarIds.at(-1));
    const firstScalar = authorVisible[first];
    const lastScalar = authorVisible[last];
    if (firstScalar === undefined || lastScalar === undefined || last < first) {
      throw new Error(`invalid text mark range ${mark.operation.id}`);
    }

    const before = affinity.start === "expand" ? authorVisible[first - 1]?.id : undefined;
    const after = affinity.end === "expand" ? authorVisible[last + 1]?.id : undefined;
    const startAnchor = affinity.start === "fixed" ? firstScalar.id : before;
    const endAnchor = affinity.end === "fixed" ? lastScalar.id : after;
    const index = topology.findIndex(({ id }) => id === scalar.id);
    const startIndex =
      affinity.start === "fixed"
        ? topology.findIndex(({ id }) => id === startAnchor)
        : startAnchor === undefined
          ? 0
          : topology.findIndex(({ id }) => id === startAnchor) + 1;
    const endIndex =
      affinity.end === "fixed"
        ? topology.findIndex(({ id }) => id === endAnchor) + 1
        : endAnchor === undefined
          ? topology.length
          : topology.findIndex(({ id }) => id === endAnchor);
    return index >= startIndex && index < endIndex;
  }

  observe(all: readonly Located[], visible: readonly Located[]): Observation {
    // Ordered over every scalar, including hidden ones: they still anchor what came after them.
    const topology = Text.topology(all);
    const retracted = new Set(
      visible.flatMap(({ operation }) =>
        operation.type === "textRetract" ? operation.scalarIds : [],
      ),
    );
    const contributors = new Set(visible.map(({ group }) => group.id));
    const shown = topology.filter(
      ({ id, contributor }) => contributors.has(contributor) && !retracted.has(id),
    );

    const winners = new Map<string, Map<string, TextMark>>();
    for (const item of visible) {
      const { operation } = item;
      if (operation.type !== "textMarkAssign" && operation.type !== "textMarkRetract") continue;
      const mark = { ...item, operation };
      for (const scalar of topology) {
        if (!this.covers(mark, scalar, topology)) continue;
        const keys = winners.get(scalar.id) ?? new Map<string, TextMark>();
        const previous = keys.get(operation.key);
        if (previous === undefined || comparePriority(previous.priority, mark.priority) < 0) {
          keys.set(operation.key, mark);
        }
        winners.set(scalar.id, keys);
      }
    }

    const shownIds = new Set(shown.map(({ id }) => id));
    const marks = [...winners.entries()]
      .flatMap(([scalar, keys]) =>
        [...keys.entries()].flatMap(([key, { operation }]): Mark[] =>
          operation.type === "textMarkAssign"
            ? [{ item: scalar, key, value: operation.value }]
            : [],
        ),
      )
      .filter(({ item }) => shownIds.has(item))
      .sort((left, right) => {
        const l = shown.findIndex(({ id }) => id === left.item);
        const r = shown.findIndex(({ id }) => id === right.item);
        return l - r || byBytes(left.key, right.key);
      });

    return {
      kind: "text",
      text: shown.map(({ value }) => value).join(""),
      scalars: shown.map(({ id }) => id),
      marks,
    };
  }
}
