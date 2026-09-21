/* eslint-disable */
/**
 * Generated `api` utility.
 *
 * THIS CODE IS AUTOMATICALLY GENERATED.
 *
 * To regenerate, run `npx convex dev`.
 * @module
 */

import type * as blob from "../blob.js";
import type * as bounds from "../bounds.js";
import type * as commit from "../commit.js";
import type * as crons from "../crons.js";
import type * as file from "../file.js";
import type * as fold from "../fold.js";
import type * as identity from "../identity.js";
import type * as ledger from "../ledger.js";
import type * as local from "../local.js";
import type * as materialize from "../materialize.js";
import type * as merge from "../merge.js";
import type * as merge_checkpoint from "../merge/checkpoint.js";
import type * as merge_clock from "../merge/clock.js";
import type * as merge_cursor from "../merge/cursor.js";
import type * as merge_effect from "../merge/effect.js";
import type * as merge_engine from "../merge/engine.js";
import type * as merge_field from "../merge/field.js";
import type * as merge_lineage from "../merge/lineage.js";
import type * as model from "../model.js";
import type * as mutation from "../mutation.js";
import type * as pagination from "../pagination.js";
import type * as protocol from "../protocol.js";
import type * as pull from "../pull.js";
import type * as replica from "../replica.js";
import type * as rev from "../rev.js";
import type * as revision from "../revision.js";
import type * as server from "../server.js";
import type * as time from "../time.js";
import type * as witness from "../witness.js";

import type {
  ApiFromModules,
  FilterApi,
  FunctionReference,
} from "convex/server";
import { anyApi, componentsGeneric } from "convex/server";

const fullApi: ApiFromModules<{
  blob: typeof blob;
  bounds: typeof bounds;
  commit: typeof commit;
  crons: typeof crons;
  file: typeof file;
  fold: typeof fold;
  identity: typeof identity;
  ledger: typeof ledger;
  local: typeof local;
  materialize: typeof materialize;
  merge: typeof merge;
  "merge/checkpoint": typeof merge_checkpoint;
  "merge/clock": typeof merge_clock;
  "merge/cursor": typeof merge_cursor;
  "merge/effect": typeof merge_effect;
  "merge/engine": typeof merge_engine;
  "merge/field": typeof merge_field;
  "merge/lineage": typeof merge_lineage;
  model: typeof model;
  mutation: typeof mutation;
  pagination: typeof pagination;
  protocol: typeof protocol;
  pull: typeof pull;
  replica: typeof replica;
  rev: typeof rev;
  revision: typeof revision;
  server: typeof server;
  time: typeof time;
  witness: typeof witness;
}> = anyApi as any;

/**
 * A utility for referencing Convex functions in your app's public API.
 *
 * Usage:
 * ```js
 * const myFunctionReference = api.myModule.myFunction;
 * ```
 */
export const api: FilterApi<
  typeof fullApi,
  FunctionReference<any, "public">
> = anyApi as any;

/**
 * A utility for referencing Convex functions in your app's internal API.
 *
 * Usage:
 * ```js
 * const myFunctionReference = internal.myModule.myFunction;
 * ```
 */
export const internal: FilterApi<
  typeof fullApi,
  FunctionReference<any, "internal">
> = anyApi as any;

export const components = componentsGeneric() as unknown as {};
