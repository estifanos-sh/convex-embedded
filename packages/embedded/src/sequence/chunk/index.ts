import { ItemId } from "./items";
import { indexed } from "./names";
import { Slots } from "./slots";
import type { Directory, Edge } from "./directory";

export const itemEdge: Edge<ItemId, ItemId> = {
  order: (first, id) => first.order(id),
  write: (out, first) => first.write(out, indexed()),
  read: (reader) => ItemId.read(reader, indexed()),
};

export const keyEdge: Edge<Uint8Array, Uint8Array> = {
  order: Slots.order,
  write: (out, first) => out.bytes(first),
  read: (reader) => reader.bytes(),
};

export type Index = Directory<ItemId, ItemId>;

export type Keyed = Directory<Uint8Array, Uint8Array>;
