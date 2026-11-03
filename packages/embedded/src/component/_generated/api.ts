/* eslint-disable */
/**
 * Generated `api` utility.
 *
 * THIS CODE IS AUTOMATICALLY GENERATED.
 *
 * To regenerate, run `npx convex dev`.
 * @module
 */

import type * as audit from "../audit.js";
import type * as bounds from "../bounds.js";
import type * as collection from "../collection.js";
import type * as contracts from "../contracts.js";
import type * as definitions from "../definitions.js";
import type * as jobs from "../jobs.js";
import type * as joins from "../joins.js";
import type * as kept from "../kept.js";
import type * as local from "../local.js";
import type * as meter from "../meter.js";
import type * as model from "../model.js";
import type * as pages from "../pages.js";
import type * as pass from "../pass.js";
import type * as plan from "../plan.js";
import type * as protocol from "../protocol.js";
import type * as receipts from "../receipts.js";
import type * as replicas from "../replicas.js";
import type * as reset from "../reset.js";
import type * as rev from "../rev.js";
import type * as revision from "../revision.js";
import type * as rows from "../rows.js";
import type * as sequenced_ancestry from "../sequenced/ancestry.js";
import type * as sequenced_answers from "../sequenced/answers.js";
import type * as sequenced_audit from "../sequenced/audit.js";
import type * as sequenced_author from "../sequenced/author.js";
import type * as sequenced_base from "../sequenced/base.js";
import type * as sequenced_batch from "../sequenced/batch.js";
import type * as sequenced_branch from "../sequenced/branch.js";
import type * as sequenced_bytes from "../sequenced/bytes.js";
import type * as sequenced_capabilities from "../sequenced/capabilities.js";
import type * as sequenced_claim from "../sequenced/claim.js";
import type * as sequenced_compile from "../sequenced/compile.js";
import type * as sequenced_composite from "../sequenced/composite.js";
import type * as sequenced_descent from "../sequenced/descent.js";
import type * as sequenced_detached from "../sequenced/detached.js";
import type * as sequenced_driver from "../sequenced/driver.js";
import type * as sequenced_drops from "../sequenced/drops.js";
import type * as sequenced_fields from "../sequenced/fields.js";
import type * as sequenced_fieldwise from "../sequenced/fieldwise.js";
import type * as sequenced_floors from "../sequenced/floors.js";
import type * as sequenced_folds from "../sequenced/folds.js";
import type * as sequenced_frame from "../sequenced/frame.js";
import type * as sequenced_framed from "../sequenced/framed.js";
import type * as sequenced_handles from "../sequenced/handles.js";
import type * as sequenced_head from "../sequenced/head.js";
import type * as sequenced_held from "../sequenced/held.js";
import type * as sequenced_hosted from "../sequenced/hosted.js";
import type * as sequenced_ids from "../sequenced/ids.js";
import type * as sequenced_insertions from "../sequenced/insertions.js";
import type * as sequenced_kept from "../sequenced/kept.js";
import type * as sequenced_kinds from "../sequenced/kinds.js";
import type * as sequenced_lineage from "../sequenced/lineage.js";
import type * as sequenced_links from "../sequenced/links.js";
import type * as sequenced_log from "../sequenced/log.js";
import type * as sequenced_manifests from "../sequenced/manifests.js";
import type * as sequenced_named from "../sequenced/named.js";
import type * as sequenced_opening from "../sequenced/opening.js";
import type * as sequenced_overlay from "../sequenced/overlay.js";
import type * as sequenced_owed from "../sequenced/owed.js";
import type * as sequenced_owns from "../sequenced/owns.js";
import type * as sequenced_pins from "../sequenced/pins.js";
import type * as sequenced_place from "../sequenced/place.js";
import type * as sequenced_reach from "../sequenced/reach.js";
import type * as sequenced_reads from "../sequenced/reads.js";
import type * as sequenced_release from "../sequenced/release.js";
import type * as sequenced_rendered from "../sequenced/rendered.js";
import type * as sequenced_replicas from "../sequenced/replicas.js";
import type * as sequenced_retention from "../sequenced/retention.js";
import type * as sequenced_retired from "../sequenced/retired.js";
import type * as sequenced_rope from "../sequenced/rope.js";
import type * as sequenced_rows from "../sequenced/rows.js";
import type * as sequenced_scanned from "../sequenced/scanned.js";
import type * as sequenced_search from "../sequenced/search.js";
import type * as sequenced_secret from "../sequenced/secret.js";
import type * as sequenced_segments from "../sequenced/segments.js";
import type * as sequenced_shown from "../sequenced/shown.js";
import type * as sequenced_snapshots from "../sequenced/snapshots.js";
import type * as sequenced_standing from "../sequenced/standing.js";
import type * as sequenced_store from "../sequenced/store.js";
import type * as sequenced_sweeps from "../sequenced/sweeps.js";
import type * as sequenced_texts from "../sequenced/texts.js";
import type * as sequenced_tops from "../sequenced/tops.js";
import type * as sequenced_tracks from "../sequenced/tracks.js";
import type * as sequenced_unhosted from "../sequenced/unhosted.js";
import type * as sequenced_windowed from "../sequenced/windowed.js";
import type * as sequenced_windows from "../sequenced/windows.js";
import type * as sequenced_writes from "../sequenced/writes.js";
import type * as sequencer from "../sequencer.js";
import type * as server from "../server.js";
import type * as slice from "../slice.js";
import type * as stamp from "../stamp.js";
import type * as steps from "../steps.js";
import type * as time from "../time.js";
import type * as uploads from "../uploads.js";

import type {
  ApiFromModules,
  FilterApi,
  FunctionReference,
} from "convex/server";
import { anyApi, componentsGeneric } from "convex/server";

const fullApi: ApiFromModules<{
  audit: typeof audit;
  bounds: typeof bounds;
  collection: typeof collection;
  contracts: typeof contracts;
  definitions: typeof definitions;
  jobs: typeof jobs;
  joins: typeof joins;
  kept: typeof kept;
  local: typeof local;
  meter: typeof meter;
  model: typeof model;
  pages: typeof pages;
  pass: typeof pass;
  plan: typeof plan;
  protocol: typeof protocol;
  receipts: typeof receipts;
  replicas: typeof replicas;
  reset: typeof reset;
  rev: typeof rev;
  revision: typeof revision;
  rows: typeof rows;
  "sequenced/ancestry": typeof sequenced_ancestry;
  "sequenced/answers": typeof sequenced_answers;
  "sequenced/audit": typeof sequenced_audit;
  "sequenced/author": typeof sequenced_author;
  "sequenced/base": typeof sequenced_base;
  "sequenced/batch": typeof sequenced_batch;
  "sequenced/branch": typeof sequenced_branch;
  "sequenced/bytes": typeof sequenced_bytes;
  "sequenced/capabilities": typeof sequenced_capabilities;
  "sequenced/claim": typeof sequenced_claim;
  "sequenced/compile": typeof sequenced_compile;
  "sequenced/composite": typeof sequenced_composite;
  "sequenced/descent": typeof sequenced_descent;
  "sequenced/detached": typeof sequenced_detached;
  "sequenced/driver": typeof sequenced_driver;
  "sequenced/drops": typeof sequenced_drops;
  "sequenced/fields": typeof sequenced_fields;
  "sequenced/fieldwise": typeof sequenced_fieldwise;
  "sequenced/floors": typeof sequenced_floors;
  "sequenced/folds": typeof sequenced_folds;
  "sequenced/frame": typeof sequenced_frame;
  "sequenced/framed": typeof sequenced_framed;
  "sequenced/handles": typeof sequenced_handles;
  "sequenced/head": typeof sequenced_head;
  "sequenced/held": typeof sequenced_held;
  "sequenced/hosted": typeof sequenced_hosted;
  "sequenced/ids": typeof sequenced_ids;
  "sequenced/insertions": typeof sequenced_insertions;
  "sequenced/kept": typeof sequenced_kept;
  "sequenced/kinds": typeof sequenced_kinds;
  "sequenced/lineage": typeof sequenced_lineage;
  "sequenced/links": typeof sequenced_links;
  "sequenced/log": typeof sequenced_log;
  "sequenced/manifests": typeof sequenced_manifests;
  "sequenced/named": typeof sequenced_named;
  "sequenced/opening": typeof sequenced_opening;
  "sequenced/overlay": typeof sequenced_overlay;
  "sequenced/owed": typeof sequenced_owed;
  "sequenced/owns": typeof sequenced_owns;
  "sequenced/pins": typeof sequenced_pins;
  "sequenced/place": typeof sequenced_place;
  "sequenced/reach": typeof sequenced_reach;
  "sequenced/reads": typeof sequenced_reads;
  "sequenced/release": typeof sequenced_release;
  "sequenced/rendered": typeof sequenced_rendered;
  "sequenced/replicas": typeof sequenced_replicas;
  "sequenced/retention": typeof sequenced_retention;
  "sequenced/retired": typeof sequenced_retired;
  "sequenced/rope": typeof sequenced_rope;
  "sequenced/rows": typeof sequenced_rows;
  "sequenced/scanned": typeof sequenced_scanned;
  "sequenced/search": typeof sequenced_search;
  "sequenced/secret": typeof sequenced_secret;
  "sequenced/segments": typeof sequenced_segments;
  "sequenced/shown": typeof sequenced_shown;
  "sequenced/snapshots": typeof sequenced_snapshots;
  "sequenced/standing": typeof sequenced_standing;
  "sequenced/store": typeof sequenced_store;
  "sequenced/sweeps": typeof sequenced_sweeps;
  "sequenced/texts": typeof sequenced_texts;
  "sequenced/tops": typeof sequenced_tops;
  "sequenced/tracks": typeof sequenced_tracks;
  "sequenced/unhosted": typeof sequenced_unhosted;
  "sequenced/windowed": typeof sequenced_windowed;
  "sequenced/windows": typeof sequenced_windows;
  "sequenced/writes": typeof sequenced_writes;
  sequencer: typeof sequencer;
  server: typeof server;
  slice: typeof slice;
  stamp: typeof stamp;
  steps: typeof steps;
  time: typeof time;
  uploads: typeof uploads;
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
