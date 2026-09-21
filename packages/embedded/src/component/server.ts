import type {
  ActionBuilder,
  DataModelFromSchemaDefinition,
  DocumentByName,
  GenericMutationCtx,
  GenericQueryCtx,
  MutationBuilder,
  QueryBuilder,
  TableNamesInDataModel,
} from "convex/server";
import {
  internalActionGeneric,
  internalMutationGeneric,
  internalQueryGeneric,
  mutationGeneric,
  queryGeneric,
} from "convex/server";

import { WIRE_BLOB_CHUNK_BYTES, WIRE_CHECKPOINT_MAX_BYTES } from "../contract/generated";
import schema from "./schema";

export type DataModel = DataModelFromSchemaDefinition<typeof schema>;
export type QueryCtx = GenericQueryCtx<DataModel>;
export type MutationCtx = GenericMutationCtx<DataModel>;
export type Doc<Table extends TableNamesInDataModel<DataModel>> = DocumentByName<DataModel, Table>;
export type Id<Table extends TableNamesInDataModel<DataModel>> = Doc<Table>["_id"];

export const query: QueryBuilder<DataModel, "public"> = queryGeneric;
export const mutation: MutationBuilder<DataModel, "public"> = mutationGeneric;
export const internalQuery: QueryBuilder<DataModel, "internal"> = internalQueryGeneric;
export const internalMutation: MutationBuilder<DataModel, "internal"> = internalMutationGeneric;
export const internalAction: ActionBuilder<DataModel, "internal"> = internalActionGeneric;

/** The bounds one request may ask of the component, sized to what one transaction can read. */
export const MAX_ROWS = 1_024;
export const MAX_MATERIALIZE_ROWS = 128;
export const MAX_MATERIALIZE_FIELDS = 128; // Counted per row: N declared fields cap a table at 128/N rows.
export const MAX_MERGE_FIELDS_PER_ROW = 64;
/** One field's causal base — its checkpoint and the tail past it — as one transaction imports it. */
export const MAX_SOURCE_BYTES = WIRE_CHECKPOINT_MAX_BYTES;
export const MAX_SOURCE_EFFECTS = Math.min(MAX_SOURCE_BYTES / 1024, 8192 - 1);
export const MAX_SOURCE_CHECKPOINT_CHUNKS = WIRE_CHECKPOINT_MAX_BYTES / WIRE_BLOB_CHUNK_BYTES;
export const SEED_ACTOR = "73656564000000000000000000000001";
