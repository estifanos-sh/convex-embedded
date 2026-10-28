/* eslint-disable */
/**
 * Generated `api` utility.
 *
 * THIS CODE IS AUTOMATICALLY GENERATED.
 *
 * To regenerate, run `npx convex dev`.
 * @module
 */

import type * as _embedded_blocks from "../_embedded/blocks.js";
import type * as _embedded_documents from "../_embedded/documents.js";
import type * as _embedded_files from "../_embedded/files.js";
import type * as _embedded_meta from "../_embedded/meta.js";
import type * as _embedded_rev from "../_embedded/rev.js";
import type * as _embedded_review from "../_embedded/review.js";
import type * as blocks from "../blocks.js";
import type * as documents from "../documents.js";
import type * as embedded from "../embedded.js";
import type * as embeddedTransport_blocks from "../embeddedTransport/blocks.js";
import type * as embeddedTransport_documents from "../embeddedTransport/documents.js";
import type * as embeddedTransport_files from "../embeddedTransport/files.js";
import type * as embeddedTransport_meta from "../embeddedTransport/meta.js";
import type * as embeddedTransport_rev from "../embeddedTransport/rev.js";
import type * as embeddedTransport_review from "../embeddedTransport/review.js";
import type * as files from "../files.js";
import type * as http from "../http.js";
import type * as lib_attachments from "../lib/attachments.js";
import type * as meta from "../meta.js";
import type * as remote from "../remote.js";
import type * as rev from "../rev.js";
import type * as review from "../review.js";
import type * as time from "../time.js";

import type {
  ApiFromModules,
  FilterApi,
  FunctionReference,
} from "convex/server";
import { anyApi, componentsGeneric } from "convex/server";

const fullApi: ApiFromModules<{
  "_embedded/blocks": typeof _embedded_blocks;
  "_embedded/documents": typeof _embedded_documents;
  "_embedded/files": typeof _embedded_files;
  "_embedded/meta": typeof _embedded_meta;
  "_embedded/rev": typeof _embedded_rev;
  "_embedded/review": typeof _embedded_review;
  blocks: typeof blocks;
  documents: typeof documents;
  embedded: typeof embedded;
  "embeddedTransport/blocks": typeof embeddedTransport_blocks;
  "embeddedTransport/documents": typeof embeddedTransport_documents;
  "embeddedTransport/files": typeof embeddedTransport_files;
  "embeddedTransport/meta": typeof embeddedTransport_meta;
  "embeddedTransport/rev": typeof embeddedTransport_rev;
  "embeddedTransport/review": typeof embeddedTransport_review;
  files: typeof files;
  http: typeof http;
  "lib/attachments": typeof lib_attachments;
  meta: typeof meta;
  remote: typeof remote;
  rev: typeof rev;
  review: typeof review;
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

export const components = componentsGeneric() as unknown as {
  embedded: import("@estifanos-sh/convex-embedded/_generated/component.js").ComponentApi<"embedded">;
  staticHosting: import("@convex-dev/static-hosting/_generated/component.js").ComponentApi<"staticHosting">;
};
