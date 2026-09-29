/* eslint-disable */
/**
 * Generated `api` utility.
 *
 * THIS CODE IS AUTOMATICALLY GENERATED.
 *
 * To regenerate, run `npx convex dev`.
 * @module
 */

import type * as documents from "../documents.js";
import type * as embedded from "../embedded.js";
import type * as files from "../files.js";
import type * as http from "../http.js";
import type * as lib_attachments from "../lib/attachments.js";
import type * as lib_edits from "../lib/edits.js";
import type * as remote from "../remote.js";
import type * as rev from "../rev.js";
import type * as staticHosting from "../staticHosting.js";
import type * as time from "../time.js";

import type {
  ApiFromModules,
  FilterApi,
  FunctionReference,
} from "convex/server";

declare const fullApi: ApiFromModules<{
  documents: typeof documents;
  embedded: typeof embedded;
  files: typeof files;
  http: typeof http;
  "lib/attachments": typeof lib_attachments;
  "lib/edits": typeof lib_edits;
  remote: typeof remote;
  rev: typeof rev;
  staticHosting: typeof staticHosting;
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
  staticHosting: import("@convex-dev/static-hosting/_generated/component.js").ComponentApi<"staticHosting">;
};
