/* eslint-disable */
/**
 * Generated `api` utility.
 *
 * THIS CODE IS AUTOMATICALLY GENERATED.
 *
 * To regenerate, run `npx convex dev`.
 * @module
 */

import type * as compatibility from "../compatibility.js";
import type * as crdt from "../crdt.js";
import type * as crdt_checkpoint from "../crdt/checkpoint.js";
import type * as crdt_compact from "../crdt/compact.js";
import type * as crdt_compaction from "../crdt/compaction.js";
import type * as crdt_field from "../crdt/field.js";
import type * as crdt_loro from "../crdt/loro.js";
import type * as crdt_scalar from "../crdt/scalar.js";
import type * as crdt_verify from "../crdt/verify.js";
import type * as crdt_wasm from "../crdt/wasm.js";
import type * as file from "../file.js";
import type * as identity from "../identity.js";
import type * as local from "../local.js";
import type * as model from "../model.js";
import type * as mutation from "../mutation.js";
import type * as pagination from "../pagination.js";
import type * as protocol from "../protocol.js";
import type * as remote_client from "../remote/client.js";
import type * as rev from "../rev.js";
import type * as settlement from "../settlement.js";
import type * as time from "../time.js";

import type { ApiFromModules, FilterApi, FunctionReference } from "convex/server";
import { anyApi, componentsGeneric } from "convex/server";

const fullApi: ApiFromModules<{
  compatibility: typeof compatibility;
  crdt: typeof crdt;
  "crdt/checkpoint": typeof crdt_checkpoint;
  "crdt/compact": typeof crdt_compact;
  "crdt/compaction": typeof crdt_compaction;
  "crdt/field": typeof crdt_field;
  "crdt/loro": typeof crdt_loro;
  "crdt/scalar": typeof crdt_scalar;
  "crdt/verify": typeof crdt_verify;
  "crdt/wasm": typeof crdt_wasm;
  file: typeof file;
  identity: typeof identity;
  local: typeof local;
  model: typeof model;
  mutation: typeof mutation;
  pagination: typeof pagination;
  protocol: typeof protocol;
  "remote/client": typeof remote_client;
  rev: typeof rev;
  settlement: typeof settlement;
  time: typeof time;
}> = anyApi as any;

/**
 * A utility for referencing Convex functions in your app's public API.
 *
 * Usage:
 * ```js
 * const myFunctionReference = api.myModule.myFunction;
 * ```
 */
export const api: FilterApi<typeof fullApi, FunctionReference<any, "public">> = anyApi as any;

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
