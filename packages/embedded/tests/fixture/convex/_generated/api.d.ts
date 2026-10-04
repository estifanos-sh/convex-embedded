/* eslint-disable */
/**
 * Generated `api` utility.
 *
 * THIS CODE IS AUTOMATICALLY GENERATED.
 *
 * To regenerate, run `npx convex dev`.
 * @module
 */

import type * as auth from "../auth.js";
import type * as benchmark from "../benchmark.js";
import type * as contract from "../contract.js";
import type * as documents from "../documents.js";
import type * as embedded from "../embedded.js";
import type * as files from "../files.js";
import type * as hosted from "../hosted.js";
import type * as invalid from "../invalid.js";
import type * as meta from "../meta.js";
import type * as migrations from "../migrations.js";
import type * as model from "../model.js";
import type * as remote from "../remote.js";
import type * as replay from "../replay.js";
import type * as rev from "../rev.js";
import type * as schedule from "../schedule.js";
import type * as search from "../search.js";
import type * as seed from "../seed.js";
import type * as structured from "../structured.js";
import type * as time from "../time.js";

import type {
  ApiFromModules,
  FilterApi,
  FunctionReference,
} from "convex/server";

declare const fullApi: ApiFromModules<{
  auth: typeof auth;
  benchmark: typeof benchmark;
  contract: typeof contract;
  documents: typeof documents;
  embedded: typeof embedded;
  files: typeof files;
  hosted: typeof hosted;
  invalid: typeof invalid;
  meta: typeof meta;
  migrations: typeof migrations;
  model: typeof model;
  remote: typeof remote;
  replay: typeof replay;
  rev: typeof rev;
  schedule: typeof schedule;
  search: typeof search;
  seed: typeof seed;
  structured: typeof structured;
  time: typeof time;
}>;

/**
 * A utility for referencing Convex functions in your app's public API.
 *
 * Usage:
 * ```js
 * const myFunctionReference = api.myModule.myFunction;
 * ```
 */
export declare const api: FilterApi<
  typeof fullApi,
  FunctionReference<any, "public">
>;

/**
 * A utility for referencing Convex functions in your app's internal API.
 *
 * Usage:
 * ```js
 * const myFunctionReference = internal.myModule.myFunction;
 * ```
 */
export declare const internal: FilterApi<
  typeof fullApi,
  FunctionReference<any, "internal">
>;

export declare const components: {
  embedded: import("@estifanos-sh/convex-embedded/_generated/component.js").ComponentApi<"embedded">;
  migrations: import("@convex-dev/migrations/_generated/component.js").ComponentApi<"migrations">;
};
