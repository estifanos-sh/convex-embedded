/* eslint-disable */
/**
 * Generated `api` utility.
 *
 * THIS CODE IS AUTOMATICALLY GENERATED.
 *
 * To regenerate, run `npx convex dev`.
 * @module
 */

import type * as carried from "../carried.js";
import type * as carrier from "../carrier.js";
import type * as changer from "../changer.js";
import type * as changes from "../changes.js";
import type * as chunked_addressed from "../chunked/addressed.js";
import type * as chunked_admit from "../chunked/admit.js";
import type * as chunked_answer from "../chunked/answer.js";
import type * as chunked_applied from "../chunked/applied.js";
import type * as chunked_asks from "../chunked/asks.js";
import type * as chunked_authors from "../chunked/authors.js";
import type * as chunked_bodies from "../chunked/bodies.js";
import type * as chunked_check from "../chunked/check.js";
import type * as chunked_container from "../chunked/container.js";
import type * as chunked_correction from "../chunked/correction.js";
import type * as chunked_dictionary from "../chunked/dictionary.js";
import type * as chunked_draft from "../chunked/draft.js";
import type * as chunked_field from "../chunked/field.js";
import type * as chunked_fold from "../chunked/fold.js";
import type * as chunked_folds from "../chunked/folds.js";
import type * as chunked_free from "../chunked/free.js";
import type * as chunked_further from "../chunked/further.js";
import type * as chunked_head from "../chunked/head.js";
import type * as chunked_heads from "../chunked/heads.js";
import type * as chunked_holder from "../chunked/holder.js";
import type * as chunked_hosted from "../chunked/hosted.js";
import type * as chunked_imprint from "../chunked/imprint.js";
import type * as chunked_kind from "../chunked/kind.js";
import type * as chunked_log from "../chunked/log.js";
import type * as chunked_part from "../chunked/part.js";
import type * as chunked_parts from "../chunked/parts.js";
import type * as chunked_patched from "../chunked/patched.js";
import type * as chunked_push from "../chunked/push.js";
import type * as chunked_reads from "../chunked/reads.js";
import type * as chunked_recorded from "../chunked/recorded.js";
import type * as chunked_records from "../chunked/records.js";
import type * as chunked_runs from "../chunked/runs.js";
import type * as chunked_snapshot from "../chunked/snapshot.js";
import type * as chunked_source from "../chunked/source.js";
import type * as chunked_stale from "../chunked/stale.js";
import type * as chunked_state from "../chunked/state.js";
import type * as chunked_store from "../chunked/store.js";
import type * as chunked_subtrees from "../chunked/subtrees.js";
import type * as chunked_version from "../chunked/version.js";
import type * as chunks from "../chunks.js";
import type * as contract from "../contract.js";
import type * as contracts from "../contracts.js";
import type * as crossing from "../crossing.js";
import type * as definitions from "../definitions.js";
import type * as device from "../device.js";
import type * as directory from "../directory.js";
import type * as engine from "../engine.js";
import type * as fields from "../fields.js";
import type * as filings from "../filings.js";
import type * as first from "../first.js";
import type * as frames from "../frames.js";
import type * as handles from "../handles.js";
import type * as joined from "../joined.js";
import type * as keyring from "../keyring.js";
import type * as keyrings from "../keyrings.js";
import type * as listed from "../listed.js";
import type * as loaded from "../loaded.js";
import type * as loads from "../loads.js";
import type * as meter from "../meter.js";
import type * as model from "../model.js";
import type * as named from "../named.js";
import type * as outcome from "../outcome.js";
import type * as overrun from "../overrun.js";
import type * as pass from "../pass.js";
import type * as peeked from "../peeked.js";
import type * as placing from "../placing.js";
import type * as protocol from "../protocol.js";
import type * as pushed from "../pushed.js";
import type * as reaper from "../reaper.js";
import type * as replicaid from "../replicaid.js";
import type * as replicaname from "../replicaname.js";
import type * as replicas from "../replicas.js";
import type * as replicawriter from "../replicawriter.js";
import type * as reserved from "../reserved.js";
import type * as reset from "../reset.js";
import type * as retirement from "../retirement.js";
import type * as rev from "../rev.js";
import type * as revision from "../revision.js";
import type * as room from "../room.js";
import type * as roots from "../roots.js";
import type * as rows from "../rows.js";
import type * as seal from "../seal.js";
import type * as senders from "../senders.js";
import type * as sequenced_admissions from "../sequenced/admissions.js";
import type * as sequenced_ancestry from "../sequenced/ancestry.js";
import type * as sequenced_answers from "../sequenced/answers.js";
import type * as sequenced_bytes from "../sequenced/bytes.js";
import type * as sequenced_capabilities from "../sequenced/capabilities.js";
import type * as sequenced_claim from "../sequenced/claim.js";
import type * as sequenced_collect from "../sequenced/collect.js";
import type * as sequenced_cut from "../sequenced/cut.js";
import type * as sequenced_dropped from "../sequenced/dropped.js";
import type * as sequenced_insertions from "../sequenced/insertions.js";
import type * as sequenced_judged from "../sequenced/judged.js";
import type * as sequenced_kept from "../sequenced/kept.js";
import type * as sequenced_lineage from "../sequenced/lineage.js";
import type * as sequenced_mentions from "../sequenced/mentions.js";
import type * as sequenced_receipts from "../sequenced/receipts.js";
import type * as sequenced_replicas from "../sequenced/replicas.js";
import type * as sequenced_resumed from "../sequenced/resumed.js";
import type * as sequenced_secret from "../sequenced/secret.js";
import type * as sequenced_skips from "../sequenced/skips.js";
import type * as sequenced_taken from "../sequenced/taken.js";
import type * as server from "../server.js";
import type * as signers from "../signers.js";
import type * as spent from "../spent.js";
import type * as staged from "../staged.js";
import type * as stamp from "../stamp.js";
import type * as stamped from "../stamped.js";
import type * as standings from "../standings.js";
import type * as status from "../status.js";
import type * as steps from "../steps.js";
import type * as time from "../time.js";
import type * as unfiled from "../unfiled.js";
import type * as unitrow from "../unitrow.js";
import type * as uploads from "../uploads.js";
import type * as viewed from "../viewed.js";
import type * as walk from "../walk.js";

import type {
  ApiFromModules,
  FilterApi,
  FunctionReference,
} from "convex/server";
import { anyApi, componentsGeneric } from "convex/server";

const fullApi: ApiFromModules<{
  carried: typeof carried;
  carrier: typeof carrier;
  changer: typeof changer;
  changes: typeof changes;
  "chunked/addressed": typeof chunked_addressed;
  "chunked/admit": typeof chunked_admit;
  "chunked/answer": typeof chunked_answer;
  "chunked/applied": typeof chunked_applied;
  "chunked/asks": typeof chunked_asks;
  "chunked/authors": typeof chunked_authors;
  "chunked/bodies": typeof chunked_bodies;
  "chunked/check": typeof chunked_check;
  "chunked/container": typeof chunked_container;
  "chunked/correction": typeof chunked_correction;
  "chunked/dictionary": typeof chunked_dictionary;
  "chunked/draft": typeof chunked_draft;
  "chunked/field": typeof chunked_field;
  "chunked/fold": typeof chunked_fold;
  "chunked/folds": typeof chunked_folds;
  "chunked/free": typeof chunked_free;
  "chunked/further": typeof chunked_further;
  "chunked/head": typeof chunked_head;
  "chunked/heads": typeof chunked_heads;
  "chunked/holder": typeof chunked_holder;
  "chunked/hosted": typeof chunked_hosted;
  "chunked/imprint": typeof chunked_imprint;
  "chunked/kind": typeof chunked_kind;
  "chunked/log": typeof chunked_log;
  "chunked/part": typeof chunked_part;
  "chunked/parts": typeof chunked_parts;
  "chunked/patched": typeof chunked_patched;
  "chunked/push": typeof chunked_push;
  "chunked/reads": typeof chunked_reads;
  "chunked/recorded": typeof chunked_recorded;
  "chunked/records": typeof chunked_records;
  "chunked/runs": typeof chunked_runs;
  "chunked/snapshot": typeof chunked_snapshot;
  "chunked/source": typeof chunked_source;
  "chunked/stale": typeof chunked_stale;
  "chunked/state": typeof chunked_state;
  "chunked/store": typeof chunked_store;
  "chunked/subtrees": typeof chunked_subtrees;
  "chunked/version": typeof chunked_version;
  chunks: typeof chunks;
  contract: typeof contract;
  contracts: typeof contracts;
  crossing: typeof crossing;
  definitions: typeof definitions;
  device: typeof device;
  directory: typeof directory;
  engine: typeof engine;
  fields: typeof fields;
  filings: typeof filings;
  first: typeof first;
  frames: typeof frames;
  handles: typeof handles;
  joined: typeof joined;
  keyring: typeof keyring;
  keyrings: typeof keyrings;
  listed: typeof listed;
  loaded: typeof loaded;
  loads: typeof loads;
  meter: typeof meter;
  model: typeof model;
  named: typeof named;
  outcome: typeof outcome;
  overrun: typeof overrun;
  pass: typeof pass;
  peeked: typeof peeked;
  placing: typeof placing;
  protocol: typeof protocol;
  pushed: typeof pushed;
  reaper: typeof reaper;
  replicaid: typeof replicaid;
  replicaname: typeof replicaname;
  replicas: typeof replicas;
  replicawriter: typeof replicawriter;
  reserved: typeof reserved;
  reset: typeof reset;
  retirement: typeof retirement;
  rev: typeof rev;
  revision: typeof revision;
  room: typeof room;
  roots: typeof roots;
  rows: typeof rows;
  seal: typeof seal;
  senders: typeof senders;
  "sequenced/admissions": typeof sequenced_admissions;
  "sequenced/ancestry": typeof sequenced_ancestry;
  "sequenced/answers": typeof sequenced_answers;
  "sequenced/bytes": typeof sequenced_bytes;
  "sequenced/capabilities": typeof sequenced_capabilities;
  "sequenced/claim": typeof sequenced_claim;
  "sequenced/collect": typeof sequenced_collect;
  "sequenced/cut": typeof sequenced_cut;
  "sequenced/dropped": typeof sequenced_dropped;
  "sequenced/insertions": typeof sequenced_insertions;
  "sequenced/judged": typeof sequenced_judged;
  "sequenced/kept": typeof sequenced_kept;
  "sequenced/lineage": typeof sequenced_lineage;
  "sequenced/mentions": typeof sequenced_mentions;
  "sequenced/receipts": typeof sequenced_receipts;
  "sequenced/replicas": typeof sequenced_replicas;
  "sequenced/resumed": typeof sequenced_resumed;
  "sequenced/secret": typeof sequenced_secret;
  "sequenced/skips": typeof sequenced_skips;
  "sequenced/taken": typeof sequenced_taken;
  server: typeof server;
  signers: typeof signers;
  spent: typeof spent;
  staged: typeof staged;
  stamp: typeof stamp;
  stamped: typeof stamped;
  standings: typeof standings;
  status: typeof status;
  steps: typeof steps;
  time: typeof time;
  unfiled: typeof unfiled;
  unitrow: typeof unitrow;
  uploads: typeof uploads;
  viewed: typeof viewed;
  walk: typeof walk;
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
