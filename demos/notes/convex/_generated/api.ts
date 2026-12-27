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
import type * as _embedded_comments from "../_embedded/comments.js";
import type * as _embedded_contract from "../_embedded/contract.js";
import type * as _embedded_files from "../_embedded/files.js";
import type * as _embedded_identity from "../_embedded/identity.js";
import type * as _embedded_invites from "../_embedded/invites.js";
import type * as _embedded_keyrings from "../_embedded/keyrings.js";
import type * as _embedded_keys from "../_embedded/keys.js";
import type * as _embedded_local from "../_embedded/local.js";
import type * as _embedded_lookup from "../_embedded/lookup.js";
import type * as _embedded_members from "../_embedded/members.js";
import type * as _embedded_pages from "../_embedded/pages.js";
import type * as _embedded_peers from "../_embedded/peers.js";
import type * as _embedded_people from "../_embedded/people.js";
import type * as _embedded_read_blocks from "../_embedded/read/blocks.js";
import type * as _embedded_read_comments from "../_embedded/read/comments.js";
import type * as _embedded_read_files from "../_embedded/read/files.js";
import type * as _embedded_read_invites from "../_embedded/read/invites.js";
import type * as _embedded_read_members from "../_embedded/read/members.js";
import type * as _embedded_read_pages from "../_embedded/read/pages.js";
import type * as _embedded_read_people from "../_embedded/read/people.js";
import type * as _embedded_read_rev from "../_embedded/read/rev.js";
import type * as _embedded_read_spaces from "../_embedded/read/spaces.js";
import type * as _embedded_rev from "../_embedded/rev.js";
import type * as _embedded_samples from "../_embedded/samples.js";
import type * as _embedded_spaces from "../_embedded/spaces.js";
import type * as _embedded_transport__settle from "../_embedded/transport/_settle.js";
import type * as _embedded_transport_blocks from "../_embedded/transport/blocks.js";
import type * as _embedded_transport_comments from "../_embedded/transport/comments.js";
import type * as _embedded_transport_files from "../_embedded/transport/files.js";
import type * as _embedded_transport_invites from "../_embedded/transport/invites.js";
import type * as _embedded_transport_members from "../_embedded/transport/members.js";
import type * as _embedded_transport_pages from "../_embedded/transport/pages.js";
import type * as _embedded_transport_people from "../_embedded/transport/people.js";
import type * as _embedded_transport_rev from "../_embedded/transport/rev.js";
import type * as _embedded_transport_samples from "../_embedded/transport/samples.js";
import type * as _embedded_transport_spaces from "../_embedded/transport/spaces.js";
import type * as _embedded_wire from "../_embedded/wire.js";
import type * as _embedded_write_blocks from "../_embedded/write/blocks.js";
import type * as _embedded_write_comments from "../_embedded/write/comments.js";
import type * as _embedded_write_files from "../_embedded/write/files.js";
import type * as _embedded_write_invites from "../_embedded/write/invites.js";
import type * as _embedded_write_members from "../_embedded/write/members.js";
import type * as _embedded_write_pages from "../_embedded/write/pages.js";
import type * as _embedded_write_rev from "../_embedded/write/rev.js";
import type * as _embedded_write_spaces from "../_embedded/write/spaces.js";
import type * as _embedded_writer from "../_embedded/writer.js";
import type * as auth from "../auth.js";
import type * as blocks from "../blocks.js";
import type * as comments from "../comments.js";
import type * as embedded from "../embedded.js";
import type * as files from "../files.js";
import type * as http from "../http.js";
import type * as invites from "../invites.js";
import type * as lib_access from "../lib/access.js";
import type * as lib_attachments from "../lib/attachments.js";
import type * as lib_blocks from "../lib/blocks.js";
import type * as lib_order from "../lib/order.js";
import type * as lib_room from "../lib/room.js";
import type * as lib_rows from "../lib/rows.js";
import type * as lib_saved from "../lib/saved.js";
import type * as members from "../members.js";
import type * as pages from "../pages.js";
import type * as people from "../people.js";
import type * as remote from "../remote.js";
import type * as rev from "../rev.js";
import type * as samples from "../samples.js";
import type * as seed from "../seed.js";
import type * as spaces from "../spaces.js";
import type * as telemetry from "../telemetry.js";
import type * as time from "../time.js";

import type {
  ApiFromModules,
  FilterApi,
  FunctionReference,
} from "convex/server";
import { anyApi, componentsGeneric } from "convex/server";

const fullApi: ApiFromModules<{
  "_embedded/blocks": typeof _embedded_blocks;
  "_embedded/comments": typeof _embedded_comments;
  "_embedded/contract": typeof _embedded_contract;
  "_embedded/files": typeof _embedded_files;
  "_embedded/identity": typeof _embedded_identity;
  "_embedded/invites": typeof _embedded_invites;
  "_embedded/keyrings": typeof _embedded_keyrings;
  "_embedded/keys": typeof _embedded_keys;
  "_embedded/local": typeof _embedded_local;
  "_embedded/lookup": typeof _embedded_lookup;
  "_embedded/members": typeof _embedded_members;
  "_embedded/pages": typeof _embedded_pages;
  "_embedded/peers": typeof _embedded_peers;
  "_embedded/people": typeof _embedded_people;
  "_embedded/read/blocks": typeof _embedded_read_blocks;
  "_embedded/read/comments": typeof _embedded_read_comments;
  "_embedded/read/files": typeof _embedded_read_files;
  "_embedded/read/invites": typeof _embedded_read_invites;
  "_embedded/read/members": typeof _embedded_read_members;
  "_embedded/read/pages": typeof _embedded_read_pages;
  "_embedded/read/people": typeof _embedded_read_people;
  "_embedded/read/rev": typeof _embedded_read_rev;
  "_embedded/read/spaces": typeof _embedded_read_spaces;
  "_embedded/rev": typeof _embedded_rev;
  "_embedded/samples": typeof _embedded_samples;
  "_embedded/spaces": typeof _embedded_spaces;
  "_embedded/transport/_settle": typeof _embedded_transport__settle;
  "_embedded/transport/blocks": typeof _embedded_transport_blocks;
  "_embedded/transport/comments": typeof _embedded_transport_comments;
  "_embedded/transport/files": typeof _embedded_transport_files;
  "_embedded/transport/invites": typeof _embedded_transport_invites;
  "_embedded/transport/members": typeof _embedded_transport_members;
  "_embedded/transport/pages": typeof _embedded_transport_pages;
  "_embedded/transport/people": typeof _embedded_transport_people;
  "_embedded/transport/rev": typeof _embedded_transport_rev;
  "_embedded/transport/samples": typeof _embedded_transport_samples;
  "_embedded/transport/spaces": typeof _embedded_transport_spaces;
  "_embedded/wire": typeof _embedded_wire;
  "_embedded/write/blocks": typeof _embedded_write_blocks;
  "_embedded/write/comments": typeof _embedded_write_comments;
  "_embedded/write/files": typeof _embedded_write_files;
  "_embedded/write/invites": typeof _embedded_write_invites;
  "_embedded/write/members": typeof _embedded_write_members;
  "_embedded/write/pages": typeof _embedded_write_pages;
  "_embedded/write/rev": typeof _embedded_write_rev;
  "_embedded/write/spaces": typeof _embedded_write_spaces;
  "_embedded/writer": typeof _embedded_writer;
  auth: typeof auth;
  blocks: typeof blocks;
  comments: typeof comments;
  embedded: typeof embedded;
  files: typeof files;
  http: typeof http;
  invites: typeof invites;
  "lib/access": typeof lib_access;
  "lib/attachments": typeof lib_attachments;
  "lib/blocks": typeof lib_blocks;
  "lib/order": typeof lib_order;
  "lib/room": typeof lib_room;
  "lib/rows": typeof lib_rows;
  "lib/saved": typeof lib_saved;
  members: typeof members;
  pages: typeof pages;
  people: typeof people;
  remote: typeof remote;
  rev: typeof rev;
  samples: typeof samples;
  seed: typeof seed;
  spaces: typeof spaces;
  telemetry: typeof telemetry;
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
  auth: import("@convex-dev/auth/_generated/component.js").ComponentApi<"auth">;
  authPasskey: import("@convex-dev/auth/components/passkey/_generated/component.js").ComponentApi<"authPasskey">;
  authUsername: import("@convex-dev/auth/components/username/_generated/component.js").ComponentApi<"authUsername">;
  shardedCounter: import("@convex-dev/sharded-counter/_generated/component.js").ComponentApi<"shardedCounter">;
};
