import type {
  CellObservation,
  ContainerRef,
  ElementId,
  FieldValue,
  MapObservation,
  NodeId,
  Observation,
  ObservationSelector,
  Position,
  SequenceObservation,
  SequenceRangeObservation,
  SetObservation,
  TextRangeObservation,
  TreeObservation,
} from "../merge/binding";
import * as wire from "../merge/wire";
import type { ContainerKind } from "../merge/operation";
import { EmbeddedInvalidArgumentError } from "../lib/error";

/** One materialized read of a field, as the field's own reads answer it. */
export interface FieldReader<S> {
  read<Kind extends ContainerKind, M extends wire.Method<Kind>>(
    request: wire.Request<S, Kind, M>,
  ): Promise<wire.Result<S, Kind, M>>;
}

const captured = <S, K extends ContainerKind>(
  ref: ContainerRef<S, K>,
  kind: K,
): ContainerRef<S, K> => {
  if (ref?.kind !== kind)
    throw new EmbeddedInvalidArgumentError(`An observed ${kind} requires a ${kind} ref`);
  return Object.freeze({
    id: wire.decodeIdentity<S, `container:${K}`>(wire.encodeIdentity(ref.id)),
    kind,
  });
};

/**
 * What a field's slots hold now, as evidence a plan can require: see `PlanGroup.require`. Each
 * observation is read through the field's ordinary read, so it agrees with what a read reports.
 *
 * @typeParam S The field scope.
 */
export class Observations<S> {
  constructor(private readonly field: FieldReader<S>) {}

  get(selector: { readonly cell: ContainerRef<S, "cell"> | null }): Promise<CellObservation<S>>;
  get(selector: {
    readonly map: ContainerRef<S, "map"> | null;
    readonly key: string;
  }): Promise<MapObservation<S>>;
  get(selector: {
    readonly set: ContainerRef<S, "set"> | null;
    readonly member: FieldValue<S>;
  }): Promise<SetObservation<S>>;
  get(selector: {
    readonly tree: ContainerRef<S, "tree"> | null;
    readonly node: NodeId<S>;
  }): Promise<TreeObservation<S>>;
  get(selector: {
    readonly sequence: ContainerRef<S, "sequence"> | null;
    readonly element: ElementId<S>;
  }): Promise<SequenceObservation<S>>;
  get(selector: {
    readonly sequence: ContainerRef<S, "sequence"> | null;
    readonly range: {
      readonly from: Position<S, "sequence">;
      readonly to: Position<S, "sequence">;
    };
  }): Promise<SequenceRangeObservation<S>>;
  get(selector: {
    readonly text: ContainerRef<S, "text"> | null;
    readonly range: { readonly from: Position<S, "text">; readonly to: Position<S, "text"> };
  }): Promise<TextRangeObservation<S>>;
  async get(selector: ObservationSelector<S>): Promise<Observation<S>> {
    if ("range" in selector) {
      const from = wire.decodeIdentity<S, never>(wire.encodeIdentity(selector.range.from));
      const to = wire.decodeIdentity<S, never>(wire.encodeIdentity(selector.range.to));
      if ("text" in selector) {
        const target = selector.text === null ? null : captured(selector.text, "text");
        const members = await this.field.read({
          address: { kind: "text", ref: target },
          method: "range",
          args: { from, to },
        });
        return Object.freeze({ kind: "textRange", target, from, to, members });
      }
      const target = selector.sequence === null ? null : captured(selector.sequence, "sequence");
      const members = await this.field.read({
        address: { kind: "sequence", ref: target },
        method: "range",
        args: { from, to },
      });
      return Object.freeze({ kind: "sequenceRange", target, from, to, members });
    }
    if ("map" in selector) {
      const target = selector.map === null ? null : captured(selector.map, "map");
      const entry = await this.field.read({
        address: { kind: "map", ref: target },
        method: "get",
        args: { key: selector.key },
      });
      return Object.freeze({
        kind: "map",
        target,
        key: selector.key,
        operationId: entry?.operationId ?? null,
      });
    }
    if ("set" in selector) {
      const target = selector.set === null ? null : captured(selector.set, "set");
      const entry = await this.field.read({
        address: { kind: "set", ref: target },
        method: "get",
        args: { value: selector.member },
      });
      return Object.freeze({
        kind: "set",
        target,
        member: selector.member,
        operationId: entry?.operationId ?? null,
      });
    }
    if ("tree" in selector) {
      const target = selector.tree === null ? null : captured(selector.tree, "tree");
      const node = wire.decodeIdentity<S, "node">(wire.encodeIdentity(selector.node));
      const entry = await this.field.read({
        address: { kind: "tree", ref: target },
        method: "get",
        args: { id: node },
      });
      return Object.freeze({ kind: "tree", target, node, positionId: entry?.positionId ?? null });
    }
    if ("sequence" in selector) {
      const target = selector.sequence === null ? null : captured(selector.sequence, "sequence");
      const element = wire.decodeIdentity<S, "element">(wire.encodeIdentity(selector.element));
      const entry = await this.field.read({
        address: { kind: "sequence", ref: target },
        method: "get",
        args: { id: element },
      });
      return Object.freeze({
        kind: "sequence",
        target,
        element,
        positionId: entry?.positionId ?? null,
      });
    }
    const target = selector.cell === null ? null : captured(selector.cell, "cell");
    const entry = await this.field.read({
      address: { kind: "cell", ref: target },
      method: "get",
      args: {},
    });
    return Object.freeze({ kind: "cell", target, operationId: entry?.operationId ?? null });
  }
}
