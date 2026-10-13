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
import type * as collection from "../collection.js";
import type * as commit from "../commit.js";
import type * as copies from "../copies.js";
import type * as definitions from "../definitions.js";
import type * as fan from "../fan.js";
import type * as flags from "../flags.js";
import type * as grants from "../grants.js";
import type * as holders from "../holders.js";
import type * as ledger from "../ledger.js";
import type * as local from "../local.js";
import type * as materialize from "../materialize.js";
import type * as merge_admission from "../merge/admission.js";
import type * as merge_arena from "../merge/arena.js";
import type * as merge_depth from "../merge/depth.js";
import type * as merge_edit from "../merge/edit.js";
import type * as merge_effect from "../merge/effect.js";
import type * as merge_engine from "../merge/engine.js";
import type * as merge_field from "../merge/field.js";
import type * as merge_held from "../merge/held.js";
import type * as merge_history from "../merge/history.js";
import type * as merge_image from "../merge/image.js";
import type * as merge_images from "../merge/images.js";
import type * as merge_key from "../merge/key.js";
import type * as merge_live from "../merge/live.js";
import type * as merge_lookup from "../merge/lookup.js";
import type * as merge_marks from "../merge/marks.js";
import type * as merge_measure from "../merge/measure.js";
import type * as merge_nodes from "../merge/nodes.js";
import type * as merge_order from "../merge/order.js";
import type * as merge_packer from "../merge/packer.js";
import type * as merge_pending from "../merge/pending.js";
import type * as merge_projection from "../merge/projection.js";
import type * as merge_rows from "../merge/rows.js";
import type * as merge_tallies from "../merge/tallies.js";
import type * as merge_totals from "../merge/totals.js";
import type * as merge_tree from "../merge/tree.js";
import type * as merge_unpacker from "../merge/unpacker.js";
import type * as merge_view from "../merge/view.js";
import type * as merge_walk from "../merge/walk.js";
import type * as merge_writer from "../merge/writer.js";
import type * as meter from "../meter.js";
import type * as model from "../model.js";
import type * as pages from "../pages.js";
import type * as pass from "../pass.js";
import type * as protocol from "../protocol.js";
import type * as pull from "../pull.js";
import type * as replay from "../replay.js";
import type * as retention from "../retention.js";
import type * as rev from "../rev.js";
import type * as revision from "../revision.js";
import type * as rows from "../rows.js";
import type * as sequenced_answers from "../sequenced/answers.js";
import type * as sequenced_base from "../sequenced/base.js";
import type * as sequenced_batch from "../sequenced/batch.js";
import type * as sequenced_bytes from "../sequenced/bytes.js";
import type * as sequenced_capabilities from "../sequenced/capabilities.js";
import type * as sequenced_claim from "../sequenced/claim.js";
import type * as sequenced_compile from "../sequenced/compile.js";
import type * as sequenced_copy from "../sequenced/copy.js";
import type * as sequenced_driver from "../sequenced/driver.js";
import type * as sequenced_fields from "../sequenced/fields.js";
import type * as sequenced_hosted from "../sequenced/hosted.js";
import type * as sequenced_lineage from "../sequenced/lineage.js";
import type * as sequenced_log from "../sequenced/log.js";
import type * as sequenced_owns from "../sequenced/owns.js";
import type * as sequenced_pages from "../sequenced/pages.js";
import type * as sequenced_placer from "../sequenced/placer.js";
import type * as sequenced_reads from "../sequenced/reads.js";
import type * as sequenced_remap from "../sequenced/remap.js";
import type * as sequenced_render from "../sequenced/render.js";
import type * as sequenced_replicas from "../sequenced/replicas.js";
import type * as sequenced_rows from "../sequenced/rows.js";
import type * as sequenced_secret from "../sequenced/secret.js";
import type * as sequenced_sequencer from "../sequenced/sequencer.js";
import type * as sequenced_snapshots from "../sequenced/snapshots.js";
import type * as sequenced_spans from "../sequenced/spans.js";
import type * as sequenced_states from "../sequenced/states.js";
import type * as sequenced_treewrites from "../sequenced/treewrites.js";
import type * as sequenced_unfold from "../sequenced/unfold.js";
import type * as sequenced_versions from "../sequenced/versions.js";
import type * as sequenced_view from "../sequenced/view.js";
import type * as sequenced_writes from "../sequenced/writes.js";
import type * as sequencer from "../sequencer.js";
import type * as server from "../server.js";
import type * as time from "../time.js";
import type * as uploads from "../uploads.js";

import type {
  ApiFromModules,
  FilterApi,
  FunctionReference,
} from "convex/server";
import { anyApi, componentsGeneric } from "convex/server";

const fullApi: ApiFromModules<{
  blob: typeof blob;
  bounds: typeof bounds;
  collection: typeof collection;
  commit: typeof commit;
  copies: typeof copies;
  definitions: typeof definitions;
  fan: typeof fan;
  flags: typeof flags;
  grants: typeof grants;
  holders: typeof holders;
  ledger: typeof ledger;
  local: typeof local;
  materialize: typeof materialize;
  "merge/admission": typeof merge_admission;
  "merge/arena": typeof merge_arena;
  "merge/depth": typeof merge_depth;
  "merge/edit": typeof merge_edit;
  "merge/effect": typeof merge_effect;
  "merge/engine": typeof merge_engine;
  "merge/field": typeof merge_field;
  "merge/held": typeof merge_held;
  "merge/history": typeof merge_history;
  "merge/image": typeof merge_image;
  "merge/images": typeof merge_images;
  "merge/key": typeof merge_key;
  "merge/live": typeof merge_live;
  "merge/lookup": typeof merge_lookup;
  "merge/marks": typeof merge_marks;
  "merge/measure": typeof merge_measure;
  "merge/nodes": typeof merge_nodes;
  "merge/order": typeof merge_order;
  "merge/packer": typeof merge_packer;
  "merge/pending": typeof merge_pending;
  "merge/projection": typeof merge_projection;
  "merge/rows": typeof merge_rows;
  "merge/tallies": typeof merge_tallies;
  "merge/totals": typeof merge_totals;
  "merge/tree": typeof merge_tree;
  "merge/unpacker": typeof merge_unpacker;
  "merge/view": typeof merge_view;
  "merge/walk": typeof merge_walk;
  "merge/writer": typeof merge_writer;
  meter: typeof meter;
  model: typeof model;
  pages: typeof pages;
  pass: typeof pass;
  protocol: typeof protocol;
  pull: typeof pull;
  replay: typeof replay;
  retention: typeof retention;
  rev: typeof rev;
  revision: typeof revision;
  rows: typeof rows;
  "sequenced/answers": typeof sequenced_answers;
  "sequenced/base": typeof sequenced_base;
  "sequenced/batch": typeof sequenced_batch;
  "sequenced/bytes": typeof sequenced_bytes;
  "sequenced/capabilities": typeof sequenced_capabilities;
  "sequenced/claim": typeof sequenced_claim;
  "sequenced/compile": typeof sequenced_compile;
  "sequenced/copy": typeof sequenced_copy;
  "sequenced/driver": typeof sequenced_driver;
  "sequenced/fields": typeof sequenced_fields;
  "sequenced/hosted": typeof sequenced_hosted;
  "sequenced/lineage": typeof sequenced_lineage;
  "sequenced/log": typeof sequenced_log;
  "sequenced/owns": typeof sequenced_owns;
  "sequenced/pages": typeof sequenced_pages;
  "sequenced/placer": typeof sequenced_placer;
  "sequenced/reads": typeof sequenced_reads;
  "sequenced/remap": typeof sequenced_remap;
  "sequenced/render": typeof sequenced_render;
  "sequenced/replicas": typeof sequenced_replicas;
  "sequenced/rows": typeof sequenced_rows;
  "sequenced/secret": typeof sequenced_secret;
  "sequenced/sequencer": typeof sequenced_sequencer;
  "sequenced/snapshots": typeof sequenced_snapshots;
  "sequenced/spans": typeof sequenced_spans;
  "sequenced/states": typeof sequenced_states;
  "sequenced/treewrites": typeof sequenced_treewrites;
  "sequenced/unfold": typeof sequenced_unfold;
  "sequenced/versions": typeof sequenced_versions;
  "sequenced/view": typeof sequenced_view;
  "sequenced/writes": typeof sequenced_writes;
  sequencer: typeof sequencer;
  server: typeof server;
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
