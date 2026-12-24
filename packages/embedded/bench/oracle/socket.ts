/**
 * `socket.mjs`: the bench application's deployment behind one sync socket, in process, for a
 * device core a Rust gate drives (`bench-core scale`). Its functions are the bench
 * application's own (`bench/linear/convex`: the `actions`, `reads`, `borns`, `ceilings`, `guarded`, `mistakes`, `notes`, `history`, `joined`, `kinds`, `nests`,
 * `papers`, `parts`, `settled`, `spreads`, `structured`, `titles`, `vaults` and `watch` modules and `settledJobs`, the job `settled:approve` schedules, their transports and run, the settle module, `embedded:push`,
 * `embedded:pull` and `_embedded/keyrings`), each run by its registered handler over a
 * {@link Versions} store by the {@link Registry}, so every answer the device reads is the one the
 * deployment's code makes, not a stand-in. The socket answers as Convex's sync worker does: a
 * query set's change with a transition holding each added query's value, an action with its response alone, a mutation with its
 * response at its commit's timestamp and a transition to that commit, then each job it scheduled
 * run in a mutation of its own and a transition to its commit, each holding every subscribed query
 * whose value it moved. A session's `Authenticate` sets the identity every function it calls
 * reads, from its token's `iss` and `sub` claims, Convex Auth's `getSession` answering a session
 * `session-<user>` as `<user>`'s, so its principal is that user. The sharded counter the notes demo
 * installs runs its own functions over its own tables (`shardedCounter/counters`).
 *
 * Each line may name the device core it speaks for (`"session": n`, 0 when absent): every core
 * holds a session of its own on the one deployment, its query set and version apart, and is handed
 * only its own session's transitions, another core's commits reaching it by `moved`.
 * One JSON line in on stdin a frame the core sent (`{"frame": text}`), a mutation another client
 * sends over a session of its own (`{"other": text}`), the scheduler held (`{"hold": true}`: each
 * job a mutation schedules waits, as Convex's scheduler lags its commit) or released (`{"release":
 * true}`: every waiting job run as another client's commit), the
 * deployment's clock moved to its next scheduled job's time (`{"elapse": true}`: a job scheduled
 * after a delay waits for it, each then due run as another client's commit) or by milliseconds
 * (`{"elapse": ms}`, as wall time passes, a token past its `exp` then refused), another
 * client's commits handed to the core's session unasked (`{"moved": true}`: one transition), every
 * later mutation of one path, and each record of it a push carries, failed untyped, and every later
 * run of a query of it once its handler returned (`{"fail": path}`, `{"fail": null}` to stop), a
 * session's next push of a record run as another account's subject (`{"impersonate": {seat, subject}}`), as
 * Convex fails a function with a deterministic error such as a transaction limit, the transaction of
 * every later mutation calling one path lost (`{"lose": path}`, `{"lose": null}` to stop), as a
 * nested call crossing a limit as its module loads loses it, the core's socket closed at its next
 * mutation, which never runs, with 1011 and a limit's code (`{"close": reason}`), as Convex closes it
 * when another call on it (an action whose nested mutation crossed a limit) lost its transaction
 * while that mutation waited, or a new connection
 * (`{"connect": true}`, which clears the query set as a new session's), several frames the core
 * sent at once (`{"batch": [text]}`), answered as Convex's sync worker takes up every waiting
 * message before its next transition: each mutation's response, then one transition from the
 * first's start to the last's end holding each query's last modification; one JSON line
 * out the frames it answers (`{"frames": [text]}`), and the close a lost transaction ends its
 * session's socket with, the core's or another client's (`"closed": {code, reason}`, Convex's 1011
 * and the error's short code, its frames none); to another client's mutation its response
 * alone, with the documents its transaction read and wrote (`spent`); `{"ran": true}` is answered
 * the scheduled jobs run so far by name, the documents they read and wrote, and those a release
 * ran that conflicted, by name (`{"frames": [], "ran": {name: runs}, "jobs": {runs, read, written,
 * conflicted: {name: runs}, spent: {name: {read, written}}}}`); `{"pushes": true}` each
 * `embedded:push` a device core ran, its nested calls, documents read, bytes read and documents
 * written, records sent and answered, the replica it named and the conflicts it would meet, each
 * `table.index[fields]` (`{"frames": [], "pushes": [{calls, components, reads, read, bytes,
 * written, tabled, sent, answered, segments, replica, push, settle}]}`, {@link Socket.pushes});
 * `{"counted": true}` what the store's transactions counted (`{"frames": [], "counted": {ranges,
 * gets, read, examined, sited, built}}`, {@link Socket.counted}); `{"settles": true}` each scheduled job run, its calls and
 * documents (`{"frames": [], "settles": [{name, calls, components, reads, read, written,
 * tabled}]}`); `{"chains": true}` each writer a retire step ran for while another of its writer
 * waited (`{"frames": [], "chains": [writer]}`); `{"refused": true}` each forward the deployment
 * refused (`{"frames": [], "refused": [{seat, mutation, path, args, code, logged}]}`, {@link
 * Socket.refused}); `{"rejected": true}` each pushed record the deployment refused
 * (`{"frames": [], "rejected": [{seat, mutation, path, inserts, code, reason, missing}]}`, {@link
 * Socket.rejected}); `{"decided": true}` each pushed record the deployment decided (`{"frames":
 * [], "decided": [{seat, mutation, path, args, outcome}]}`, {@link Socket.decided}); `{"applied": true}` each application mutation a device core's push ran and
 * the subject it ran as (`{"frames": [], "applied": [{seat, path, subject, counter, undone, carried, outcome, wrote}]}`, {@link
 * Socket.applied}); `{"pulls": true}` each query's runs
 * so far by its request's kind (`{"frames": [], "pulls": {kind: {runs, ranges, most, failed, gets,
 * named, read, components, invalidated, diverged, cached, error}}, "handed": {seat: {kind: bytes}}}`, `diverged` the runs that
 * answered it, `cached` the runs Convex's query cache answers, keyed by function, arguments and
 * journal and by identity where a run observed it, no commit since its run touching what it read, `handed` the bytes of the values each seated session was handed, `escrowed` the escrow answers
 * naming a root and invite each was handed, by token);
 * `{"drawn": true}` the held fields' versions drawn at random so far (`{"frames": [], "drawn": n}`,
 * docs/spec/fields/log.yaml, Issued);
 * `{"rows": table}` the documents the table holds (`{"frames": [], "rows": [doc]}`);
 * `{"relays": text}` the deployment's `CONVEX_EMBEDDED_RELAYS` from then on (`{"frames": []}`);
 * `{"insert": {table, docs}}` the Convex JSON documents inserted into the table as one commit past
 * the write limits, as a deployment seeded over many commits holds them;
 * `{"written": true}` the bytes every
 * committed mutation wrote so far, by table (`{"frames": [], "written": {table: bytes}}`);
 * `{"documents": table}` how many documents the table holds (`{"frames": [], "documents": n}`); a held
 * text of a row wedged as a fold failing past one record leaves it (`{"wedge": {table, id, name}}`),
 * the entry holding a keyring's first `Key` altered so its log splits (`{"fork": row}`),
 * the stamp's contract rotated so a reset begins (`{"rotate": true}`), the deployment named another
 * from then on (`{"rename": name}`), every journal it sealed so far unreadable to it
 * (`{"reseal": true}`), and every later patch of some
 * rows refused as the application's validator refuses a value (`{"refuse": {table, ids}}`,
 * the point read of some rows refused in every later lookup run (`{"unlook": [id]}`),
 * `{"refuse": null}` to stop), and every table kept as `convex export` writes it (`{"snapshot":
 * true}`), each answered no frames; every table replaced by the kept ones (`{"restore": true}`, as
 * `convex import --replace-all` of the export does), answered with the core's session's transition
 * to it; every table written to a file (`{"export": path}`), and a fresh deployment holding those of
 * such a file, at a version past the one they were written at (`{"import": path}`), each answered no
 * frames. As
 * Convex's sync worker
 * does, every transition the core's session is handed starts at the version the one before it
 * ended at: another client's commit reaches that session in its next transition, never by moving
 * the version it stands at unseen. Each `embedded:pull` run is counted by its request's kind, with
 * the index ranges and point reads it spent and whether a commit since its last run wrote into what
 * that run read (`invalidated`), the run Convex makes of a subscription, on stderr at the end.
 */
import { createHash } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";

import type { UserIdentity } from "convex/server";
import { convexToJson, jsonToConvex, type JSONValue, type Value } from "convex/values";

import { Contexts } from "../../src/bundler/contexts";
import { Value as Values } from "../../src/client/value";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/generated";
import { Lineage } from "../../src/component/sequenced/lineage";
import { Computed } from "../../src/server/computed";
import { Installation } from "../../src/server/installation";
import { EntropyStream } from "../../src/lib/entropy";
import { EmbeddedInvariantError } from "../../src/lib/error";
import { record } from "../../src/lib/record";
import * as actions from "../linear/convex/actions";
import * as attachments from "../linear/convex/attachments";
import * as borns from "../linear/convex/borns";
import * as ceilings from "../linear/convex/ceilings";
import * as guarded from "../linear/convex/guarded";
import * as history from "../linear/convex/history";
import * as joined from "../linear/convex/joined";
import * as kinds from "../linear/convex/kinds";
import * as nests from "../linear/convex/nests";
import * as notes from "../linear/convex/notes";
import * as papers from "../linear/convex/papers";
import * as parts from "../linear/convex/parts";
import * as raw from "../linear/convex/raw";
import * as mistakes from "../linear/convex/mistakes";
import * as mistakesPlain from "../linear/convex/mistakesPlain";
import * as reads from "../linear/convex/reads";
import * as spreads from "../linear/convex/spreads";
import * as structured from "../linear/convex/structured";
import * as titles from "../linear/convex/titles";
import * as secrets from "../linear/convex/secrets";
import * as vaults from "../linear/convex/vaults";
import * as watch from "../linear/convex/watch";
import * as attachmentsTransport from "../linear/convex/_embedded/transport/attachments";
import * as bornsTransport from "../linear/convex/_embedded/transport/borns";
import * as ceilingsTransport from "../linear/convex/_embedded/transport/ceilings";
import * as guardedTransport from "../linear/convex/_embedded/transport/guarded";
import * as historyTransport from "../linear/convex/_embedded/transport/history";
import * as joinedTransport from "../linear/convex/_embedded/transport/joined";
import * as kindsTransport from "../linear/convex/_embedded/transport/kinds";
import * as nestsTransport from "../linear/convex/_embedded/transport/nests";
import * as notesTransport from "../linear/convex/_embedded/transport/notes";
import * as papersTransport from "../linear/convex/_embedded/transport/papers";
import * as partsTransport from "../linear/convex/_embedded/transport/parts";
import * as mistakesTransport from "../linear/convex/_embedded/transport/mistakes";
import * as readsTransport from "../linear/convex/_embedded/transport/reads";
import * as secretsTransport from "../linear/convex/_embedded/transport/secrets";
import * as spreadsTransport from "../linear/convex/_embedded/transport/spreads";
import * as structuredTransport from "../linear/convex/_embedded/transport/structured";
import * as titlesTransport from "../linear/convex/_embedded/transport/titles";
import * as vaultsTransport from "../linear/convex/_embedded/transport/vaults";
import * as watchTransport from "../linear/convex/_embedded/transport/watch";
import * as keyrings from "../linear/convex/_embedded/keyrings";
import * as settledTransport from "../linear/convex/_embedded/transport/settled";
import * as parented from "../linear/convex/settled";
import * as settledJobs from "../linear/convex/settledJobs";
import * as settled from "../linear/convex/_embedded/transport/_settle";
import * as attachmentsRead from "../linear/convex/_embedded/read/attachments";
import * as bornsRead from "../linear/convex/_embedded/read/borns";
import * as ceilingsRead from "../linear/convex/_embedded/read/ceilings";
import * as guardedRead from "../linear/convex/_embedded/read/guarded";
import * as historyRead from "../linear/convex/_embedded/read/history";
import * as joinedRead from "../linear/convex/_embedded/read/joined";
import * as kindsRead from "../linear/convex/_embedded/read/kinds";
import * as nestsRead from "../linear/convex/_embedded/read/nests";
import * as notesRead from "../linear/convex/_embedded/read/notes";
import * as papersRead from "../linear/convex/_embedded/read/papers";
import * as partsRead from "../linear/convex/_embedded/read/parts";
import * as readsRead from "../linear/convex/_embedded/read/reads";
import * as settledRead from "../linear/convex/_embedded/read/settled";
import * as spreadsRead from "../linear/convex/_embedded/read/spreads";
import * as structuredRead from "../linear/convex/_embedded/read/structured";
import * as titlesRead from "../linear/convex/_embedded/read/titles";
import * as vaultsRead from "../linear/convex/_embedded/read/vaults";
import * as watchRead from "../linear/convex/_embedded/read/watch";
import { embeddedManifest } from "../linear/convex/_embedded/contract";
import { components } from "../linear/convex/mount";
import schema from "../linear/convex/schema";
import { pull, push } from "../linear/convex/embedded";
import * as notesBlocks from "../../../../demos/notes/convex/blocks";
import * as notesComments from "../../../../demos/notes/convex/comments";
import * as notesFiles from "../../../../demos/notes/convex/files";
import * as notesInvites from "../../../../demos/notes/convex/invites";
import * as notesMembers from "../../../../demos/notes/convex/members";
import * as notesPages from "../../../../demos/notes/convex/pages";
import * as notesPeople from "../../../../demos/notes/convex/people";
import * as notesSamples from "../../../../demos/notes/convex/samples";
import * as notesSpaces from "../../../../demos/notes/convex/spaces";
import * as notesRev from "../../../../demos/notes/convex/rev";
import * as notesBlocksTransport from "../../../../demos/notes/convex/_embedded/transport/blocks";
import * as notesCommentsTransport from "../../../../demos/notes/convex/_embedded/transport/comments";
import * as notesFilesTransport from "../../../../demos/notes/convex/_embedded/transport/files";
import * as notesInvitesTransport from "../../../../demos/notes/convex/_embedded/transport/invites";
import * as notesMembersTransport from "../../../../demos/notes/convex/_embedded/transport/members";
import * as notesPagesTransport from "../../../../demos/notes/convex/_embedded/transport/pages";
import * as notesPeopleTransport from "../../../../demos/notes/convex/_embedded/transport/people";
import * as notesRevTransport from "../../../../demos/notes/convex/_embedded/transport/rev";
import * as notesSamplesTransport from "../../../../demos/notes/convex/_embedded/transport/samples";
import * as notesSpacesTransport from "../../../../demos/notes/convex/_embedded/transport/spaces";
import * as notesSettled from "../../../../demos/notes/convex/_embedded/transport/_settle";
import * as notesBlocksRead from "../../../../demos/notes/convex/_embedded/read/blocks";
import * as notesCommentsRead from "../../../../demos/notes/convex/_embedded/read/comments";
import * as notesInvitesRead from "../../../../demos/notes/convex/_embedded/read/invites";
import * as notesMembersRead from "../../../../demos/notes/convex/_embedded/read/members";
import * as notesPagesRead from "../../../../demos/notes/convex/_embedded/read/pages";
import * as notesPeopleRead from "../../../../demos/notes/convex/_embedded/read/people";
import * as notesRevRead from "../../../../demos/notes/convex/_embedded/read/rev";
import * as notesSpacesRead from "../../../../demos/notes/convex/_embedded/read/spaces";
import * as notesFilesRead from "../../../../demos/notes/convex/_embedded/read/files";
import * as notesKeyrings from "../../../../demos/notes/convex/_embedded/keyrings";
import { embeddedManifest as notesManifest } from "../../../../demos/notes/convex/_embedded/contract";
import notesSchema from "../../../../demos/notes/convex/schema";
import { pull as notesPull, push as notesPush } from "../../../../demos/notes/convex/embedded";
import * as counterPublic from "../../../../node_modules/@convex-dev/sharded-counter/dist/component/public.js";
import counterSchema from "../../../../node_modules/@convex-dev/sharded-counter/dist/component/schema.js";
import { ConvexStore } from "../../src/component/chunked/store";
import { authSession } from "./auth";
import { Built } from "./built";
import { Registry, type Applied } from "./registry";
import { Validator } from "./validator";
import { type Read, type Tabled, type Tables, Versions } from "./store";

/** Where the demo installs the sharded counter (`demos/notes/convex/convex.config.ts`). */
const COUNTER = "shardedCounter";

/** The prefix of a Convex Auth session's id, the rest its user's, past a `.` its sign-in's. */
const SESSION = "session-";

/** The most scheduled job runs one mutation's settle takes, each answered with a transition. */
const JOBS = 4_000;

/** One sync session: its query set, the version it stands at, its subscribed queries, and the
 * identity its last `Authenticate` set, with that identity's version. */
interface Session {
  readonly queries: Map<number, Subscribed>;
  set: number;
  ts: number;
  identity: number;
  user: UserIdentity | null;
}

interface Subscribed {
  readonly udfPath: string;
  readonly args: Value;
  value?: string;
  /** Its request's kind (an `embedded:pull`'s or a page read's) or its function's path, as its last run named it. */
  kind?: string;
  /** What its last run read, and the version it read at. */
  read?: { readonly reads: readonly Read[]; readonly at: number };
  /** Its query journal, as Convex's: where its page's end is pinned, from its last run's answer,
   * none where that run paged nothing, or the one its `Add` carried (docs/spec/queries/pagination.yaml,
   * Journal). */
  journal?: string | undefined;
}

/** One query's runs in Convex's cache: the last that observed no identity, and the last by each
 * identity it observed (docs/spec/sync/pages.yaml, Caller). */
interface Cached {
  shared?: { readonly reads: readonly Read[]; readonly at: number };
  readonly observed: Map<string, { readonly reads: readonly Read[]; readonly at: number }>;
}

/** A frame's field as a count, or a typed refusal of the frame. */
const counted = (frame: Record<string, unknown>, name: string): number => {
  const value = frame[name];
  if (typeof value !== "number") throw new EmbeddedInvariantError(`socket: ${name} is no count`);
  return value;
};

/** A deployment the socket serves: its contract and schema, its push and pull, each module with
 * its transport, and every other module by the prefix its functions are named under. */
interface Application {
  readonly convexDir: string;
  readonly manifest: typeof embeddedManifest | typeof notesManifest;
  readonly schema: typeof schema | typeof notesSchema;
  readonly push: unknown;
  readonly pull: unknown;
  readonly modules: readonly (readonly [string, object, object])[];
  readonly others: readonly (readonly [string, object])[];
  /** Modules named as a component's, of which only the names the component lacks register. */
  readonly beside: readonly (readonly [string, object])[];
}

/** By the socket's argument; each `convexDir` from the built `socket.mjs`, which lives in the
 * package's `node_modules/.cache/oracle-build`. */
const APPLICATIONS: Readonly<Record<string, Application>> = {
  bench: {
    convexDir: fileURLToPath(new URL("../../../bench/linear/convex", import.meta.url)),
    manifest: embeddedManifest,
    schema,
    push,
    pull,
    modules: [
      ["reads", reads, readsTransport],
      ["attachments", attachments, attachmentsTransport],
      ["borns", borns, bornsTransport],
      ["ceilings", ceilings, ceilingsTransport],
      ["mistakes", mistakes, mistakesTransport],
      ["notes", notes, notesTransport],
      ["history", history, historyTransport],
      ["joined", joined, joinedTransport],
      ["kinds", kinds, kindsTransport],
      ["nests", nests, nestsTransport],
      ["papers", papers, papersTransport],
      ["parts", parts, partsTransport],
      ["guarded", guarded, guardedTransport],
      ["secrets", secrets, secretsTransport],
      ["settled", parented, settledTransport],
      ["spreads", spreads, spreadsTransport],
      ["structured", structured, structuredTransport],
      ["titles", titles, titlesTransport],
      ["vaults", vaults, vaultsTransport],
      ["watch", watch, watchTransport],
    ],
    others: [
      ["_embedded/transport/_settle", settled],
      ["actions", actions],
      ["raw", raw],
      ["mistakesPlain", mistakesPlain],
      ["settledJobs", settledJobs],
      ["_embedded/keyrings", keyrings],
      ["_embedded/read/attachments", attachmentsRead],
      ["_embedded/read/borns", bornsRead],
      ["_embedded/read/ceilings", ceilingsRead],
      ["_embedded/read/guarded", guardedRead],
      ["_embedded/read/history", historyRead],
      ["_embedded/read/joined", joinedRead],
      ["_embedded/read/kinds", kindsRead],
      ["_embedded/read/nests", nestsRead],
      ["_embedded/read/notes", notesRead],
      ["_embedded/read/papers", papersRead],
      ["_embedded/read/parts", partsRead],
      ["_embedded/read/reads", readsRead],
      ["_embedded/read/settled", settledRead],
      ["_embedded/read/spreads", spreadsRead],
      ["_embedded/read/structured", structuredRead],
      ["_embedded/read/titles", titlesRead],
      ["_embedded/read/vaults", vaultsRead],
      ["_embedded/read/watch", watchRead],
    ],
    beside: [],
  },
  // The notes demo's own functions (`demos/notes/convex`): its spaces, their members, invites,
  // pages and blocks, which every page table names the space's audience of, its people, the
  // pages' revisions and the sample workspace a sign-up is seeded with (`samples.workspace`).
  notes: {
    convexDir: fileURLToPath(new URL("../../../../../demos/notes/convex", import.meta.url)),
    manifest: notesManifest,
    schema: notesSchema,
    push: notesPush,
    pull: notesPull,
    modules: [
      ["blocks", notesBlocks, notesBlocksTransport],
      ["comments", notesComments, notesCommentsTransport],
      ["files", notesFiles, notesFilesTransport],
      ["invites", notesInvites, notesInvitesTransport],
      ["members", notesMembers, notesMembersTransport],
      ["pages", notesPages, notesPagesTransport],
      ["people", notesPeople, notesPeopleTransport],
      ["samples", notesSamples, notesSamplesTransport],
      ["spaces", notesSpaces, notesSpacesTransport],
    ],
    others: [
      ["_embedded/transport/_settle", notesSettled],
      ["_embedded/keyrings", notesKeyrings],
      // The application's `rev` module shares its name with the component's, which one registry
      // names alike: only its transports, which a device's hosted reads and pushes call.
      ["_embedded/transport/rev", notesRevTransport],
      ["_embedded/read/blocks", notesBlocksRead],
      ["_embedded/read/comments", notesCommentsRead],
      ["_embedded/read/invites", notesInvitesRead],
      ["_embedded/read/members", notesMembersRead],
      ["_embedded/read/pages", notesPagesRead],
      ["_embedded/read/people", notesPeopleRead],
      ["_embedded/read/rev", notesRevRead],
      ["_embedded/read/spaces", notesSpacesRead],
      ["_embedded/read/files", notesFilesRead],
    ],
    beside: [["rev", notesRev]],
  },
};

/** One `embedded:push`'s nested calls, documents read and written, and records carried and
 * answered. */
type Counted = {
  calls: number;
  /** The component's functions among {@link calls}, by name. */
  components: Record<string, number>;
  /** The application's calls of the component among {@link components}, by name. */
  crossed: Record<string, number>;
  /** The application's runs of a record through its transport, a record's step each: their count,
   * bytes and documents read and written (docs/spec/fields/log.yaml, Hold). */
  stepped: { calls: number; bytes: number; read: number; written: number };
  /** The documents each function called read, those it called included, by name. */
  reads: Record<string, number>;
  read: number;
  /** The bytes the push read, by Convex's measure (`bytesRead`). */
  bytes: number;
  written: number;
  tabled: Tabled;
  sent: number;
  answered: number;
  /** The answers the push told `acked`, a record at or below its writer's admitted counter whose
   * receipt it found none of (docs/spec/mutations/admission.yaml, Resend, Slot). */
  acked: number;
  /** The record's counter the push carries, and the counter its `acked` names, each -1 where it
   * carries or names none (docs/spec/sync/push.yaml, Durable). */
  counter: number;
  named: number;
  /** Each record the push refused, by its refusal where typed and its code otherwise
   * (docs/spec/sync/push.yaml, Refused). */
  refusals: string[];
  /** The segments the answer's `trace` timed (docs/spec/sync/status.yaml, Hosted). */
  segments: Record<string, number>;
  /** The push's answers by outcome (docs/spec/sync/push.yaml, Batch). */
  outcomes: Record<string, number>;
  /** The JSON bytes of the push's arguments and of its answer. */
  frame: number;
  reply: number;
};

/** What a scheduled job's transaction spent: by name, its calls and documents. */
type Ran = Omit<
  Counted,
  | "sent"
  | "answered"
  | "acked"
  | "counter"
  | "named"
  | "refusals"
  | "segments"
  | "stepped"
  | "bytes"
  | "outcomes"
  | "frame"
  | "reply"
> & {
  name: string;
};

class Socket {
  readonly #store: Versions;
  readonly #built = new Built();
  readonly #registry: Registry;
  readonly #sessions = new Map<number, Session>();
  #session: Session = this.#seated(0);
  /** convex-backend `errors/src/lib.rs` `close_frame`: a system error closes with 1011. */
  static readonly INTERNAL = 1011;
  /** The close the last frame was answered with, instead of frames: a mutation whose
   * transaction was lost fails as a system error, which Convex's sync worker answers by closing
   * the socket with the error's code and short message (convex-backend `sync/src/worker.rs`,
   * `local_backend/src/subs/mod.rs`). */
  closed: { code: number; reason: string } | undefined;
  /** Whether the scheduler is held: a job a mutation schedules waits for the release. */
  #held = false;
  /** Convex's words failing a function past its read limit. */
  static readonly #limit =
    "Too many reads in a single function execution (limit: 4096). Consider using smaller limits in your queries, paginating your queries, or using indexed queries with a selective index range expressions.";
  /** The path every mutation of which fails untyped, run or not, and every query of which fails
   * once its handler returned. */
  #failing: string | undefined;
  /** The session whose next push of a record runs as another account's `subject`
   * ({@link Socket.impersonate}). */
  #impersonated: { seat: number; subject: string } | undefined;
  /** The key this deployment seals its journals under; it reads none sealed under another. */
  #key = 0;
  /** The ids whose point read every later lookup run refuses. */
  #unlooked = new Set<string>();
  /** The limit's code the core's socket closes with at its next mutation, which never runs. */
  #closing: string | undefined;
  /**
   * The scheduled jobs run so far, the documents they read and wrote, all told and by name, and, by
   * name, those a release ran whose reads an earlier job of that release wrote into: the jobs a held
   * scheduler kept are all due at its release, so Convex would run them at once and its OCC check
   * retry each such one.
   */
  readonly #ran: {
    runs: number;
    read: number;
    written: number;
    conflicted: Record<string, number>;
    spent: Record<string, { read: number; written: number }>;
  } = { runs: 0, read: 0, written: 0, conflicted: {}, spent: {} };
  /** Every push a device core's session ran and every job, in commit order, with its session and
   * footprint; and each session's last push there. */
  readonly #commits: {
    session: Session;
    /** The replica a push ran for, none for a job. */
    device?: string;
    job: boolean;
    name: string;
    footprint: Versions["footprint"];
  }[] = [];
  readonly #pushed = new Map<string, number>();
  /** Each `embedded:push` a device core's session ran: its nested calls, the documents it read and
   * wrote, and the reads Convex's OCC check would find written, by `table.index`, were it run beside
   * each push of another session or job committed since its session's push before it (a device
   * sends its next push once the last is answered; a job its push scheduled runs beside it), with
   * the records it carried and those it answered. */
  readonly #pushes: (Counted & { device: string; at: number; since: number | undefined })[] = [];
  /** Each scheduled job run, in commit order, with what it spent. */
  readonly settles: Ran[] = [];
  /** Each forward a device core's session sent that the deployment refused, in order: the seat
   * that sent it, its mutation id, function and arguments, the refusal's code, and the errors its run
   * logged, whole where its caller hears them redacted (docs/spec/errors/redaction.yaml, Redacted). */
  readonly refused: {
    seat: number;
    mutation: string;
    path: string;
    args: JSONValue;
    code: JSONValue;
    logged: string[];
  }[] = [];
  /** The errors the mutation that runs logged. */
  logged: string[] = [];
  /** Each record a device core's session pushed that the deployment refused, in order: the seat
   * that sent it, its mutation id (the seed its device laid it under), function, the ids it
   * minted for the rows it inserted, the refusal's code and reason, and the id a `NOT_FOUND`
   * refusal names. */
  readonly rejected: {
    seat: number;
    mutation: string;
    path: string;
    inserts: string[];
    code: JSONValue;
    reason: string | null;
    missing: string | null;
  }[] = [];
  /** Each record a device core's session pushed, by its writer and counter: its mutation id (the
   * seed its device laid it under), function and the ids it minted for the rows it inserted. */
  readonly #records = new Map<
    string,
    { mutation: string; path: string; args: unknown; inserts: string[] }
  >();
  /** Each application mutation a device core's committed push ran, in order: the seat that sent
   * it, its function and the subject it ran as, `null` signed out. */
  readonly applied: (Applied & {
    seat: number;
    carried: boolean;
    outcome: string | null;
    wrote: number;
  })[] = [];
  /** Each record a device core's session pushed that the deployment decided, in order: the seat
   * that sent it, its mutation id (the seed its device laid it under), function, arguments and
   * outcome, an applied one's verdict or the refusal its device archives. */
  readonly decided: {
    seat: number;
    mutation: string;
    path: string;
    args: unknown;
    outcome: string;
  }[] = [];
  /** Each pull kind's runs, the index ranges and point reads they spent and their component
   * calls, the rows its lookups named, the most index ranges one run spent, the runs that failed
   * and the first failure's message. */
  readonly pulls = new Map<
    string,
    {
      runs: number;
      ranges: number;
      most: number;
      failed: number;
      gets: number;
      named: number;
      read: number;
      components: number;
      invalidated: number;
      diverged: number;
      /** The runs Convex's query cache answers (docs/spec/sync/pages.yaml, Caller). */
      cached: number;
      error?: string;
    }
  >();
  /** Convex's query cache: each run by its function, arguments and journal, the identity it
   * observed and what it read at its version (docs/spec/sync/pages.yaml, Caller). */
  readonly #cache = new Map<string, Cached>();
  /** The bytes of the values each seated session was handed, by the request's kind. */
  readonly handed = new Map<number, Map<string, number>>();
  /** The `escrow` answers each seated session was handed naming an invite's root and invite, by
   * the invite's token (`_embedded/keyrings:reads`). */
  readonly escrowed = new Map<number, Map<string, number>>();
  #seat = 0;
  /** Every table as `{"snapshot": true}` found it, which `{"restore": true}` imports. */
  #snapshot: Tables | undefined;

  /** `contexts`: each module's context reads, as the build counts them into `application`'s pack. */
  constructor(application: Application, contexts: Readonly<Record<string, number>>) {
    const installation = new Installation({
      component: components.embedded,
      manifest: application.manifest,
      schema: new Computed(application.schema),
    });
    const tables = [...installation.indexes.keys()];
    const mounted = Object.entries(counterSchema.tables).map(
      ([table, defined]) =>
        [
          `${COUNTER}/${table}`,
          new Map(
            defined[" indexes"]().map(({ indexDescriptor, fields }) => [indexDescriptor, fields]),
          ),
        ] as const,
    );
    this.#store = new Versions(
      () => undefined,
      new Map(tables.map((table, at) => [table, 10_001 + at])),
      installation.indexes,
      new Map(mounted),
      (owner) => Validator.tables(application.schema, owner),
    );
    this.#registry = new Registry(this.#store, contexts);
    this.#registry.add("embedded:push", application.push);
    this.#registry.add("embedded:pull", application.pull);
    for (const [module, app, transport] of application.modules) {
      for (const [name, registration] of Object.entries(app))
        this.#registry.add(`${module}:${name}`, registration);
      for (const [name, registration] of Object.entries(transport))
        this.#registry.add(`_embedded/transport/${module}:${name}`, registration);
    }
    for (const [prefix, exports] of application.others)
      for (const [name, registration] of Object.entries(exports))
        this.#registry.add(`${prefix}:${name}`, registration);
    for (const [prefix, exports] of application.beside)
      for (const [name, registration] of Object.entries(exports))
        this.#registry.beside(`${prefix}:${name}`, registration);
    this.#registry.add("auth/public:getSession", authSession(Socket.#user));
    this.#registry.mount(COUNTER, { public: counterPublic });
  }

  /**
   * Convex Auth's session of `sessionId`: the oracle's sessions are named `session-<user>`, a later
   * sign-in's `session-<user>.<sign-in>` (`bench/core/src/scale/paired.rs`), each its user's, so
   * `getAuthUserId` and the principal read that user as Convex Auth's core answers them.
   */
  static #user(this: void, session: string): { userId: string } | null {
    return session.startsWith(SESSION)
      ? { userId: session.slice(SESSION.length).split(".")[0] ?? "" }
      : null;
  }

  /** The protocol timestamp of `version`: its commit's, as `db.vars.commitTs` reads it; 0 before any. */
  static #stamp(this: void, version: number): string {
    const bytes = new Uint8Array(8);
    new DataView(bytes.buffer).setBigUint64(0, version === 0 ? 0n : Versions.ts(version), true);
    return Buffer.from(bytes).toString("base64");
  }

  #version(set: number, ts: number, identity = this.#session.identity): Record<string, JSONValue> {
    return { querySet: set, identity, ts: Socket.#stamp(ts) };
  }

  /** The core's session every later line speaks for: `n` names a device core of its own, so two
   * devices share the one deployment, each handed only its own session's transitions. */
  seat(n: number): void {
    this.#session = this.#seated(n);
    this.#seat = n;
    this.#registry.identity = this.#session.user;
  }

  #seated(n: number): Session {
    const held = this.#sessions.get(n) ?? {
      queries: new Map(),
      set: 0,
      ts: 0,
      identity: 0,
      user: null,
    };
    this.#sessions.set(n, held);
    return held;
  }

  /** A new connection: Convex starts its session at the initial version, every count zero. */
  connect(): string[] {
    this.#session.queries.clear();
    this.#session.set = 0;
    this.#session.ts = 0;
    this.#session.identity = 0;
    this.#session.user = null;
    this.#registry.identity = null;
    return [];
  }

  #sealed(journal: string | undefined): string | null {
    return journal === undefined ? null : `${this.#key}|${journal}`;
  }

  /** The end a journal pins, or none where this deployment cannot read it. */
  #unsealed(journal: string): string | undefined {
    const own = `${this.#key}|`;
    return journal.startsWith(own) ? journal.slice(own.length) : undefined;
  }

  async #run(query: Subscribed): Promise<Record<string, JSONValue>> {
    const request: unknown =
      Reflect.get(Object(query.args), "request") ?? Reflect.get(Object(query.args), "embeddedRead");
    const kind = String(Reflect.get(Object(request), "kind") ?? query.udfPath);
    const before = { ...this.#store.counted };
    const called = new Map(this.#registry.called);
    const invalidated = query.read !== undefined && this.#invalidated(query);
    const at = this.#store.now;
    const cache = JSON.stringify([query.udfPath, convexToJson(query.args), query.journal ?? null]);
    const identity = JSON.stringify(this.#registry.identity);
    const observed = this.#registry.observed;
    const entries: Cached = this.#cache.get(cache) ?? { observed: new Map() };
    const fresh = (read: Cached["shared"]): boolean =>
      read !== undefined &&
      this.#store.overlap(read.reads, this.#store.since(read.at)).length === 0;
    if (entries.shared !== undefined && !fresh(entries.shared)) delete entries.shared;
    if (!fresh(entries.observed.get(identity))) entries.observed.delete(identity);
    const cached = entries.shared !== undefined || entries.observed.has(identity);
    let diverged = false;
    let failed = false;
    if (kind === "lookup") this.#store.unread = this.#unlooked;
    this.#store.queried = [];
    try {
      const value = convexToJson(
        Registry.value(await this.#registry.query(query.udfPath, query.args, query)),
      );
      if (query.udfPath === this.#failing) throw new Error(Socket.#limit);
      const text = JSON.stringify(value);
      if (Reflect.get(Object(value), "diverged") === true) diverged = true;
      query.value = text;
      query.kind = kind;
      query.read = { reads: this.#store.queried, at };
      return { type: "QueryUpdated", value, logLines: [], journal: this.#sealed(query.journal) };
    } catch (error) {
      const data: unknown = Reflect.get(Object(error), "data");
      failed = true;
      query.value = `error:${String(error)}`;
      query.read = { reads: this.#store.queried, at };
      return {
        type: "QueryFailed",
        errorMessage: error instanceof Error ? error.message : String(error),
        logLines: [],
        journal: this.#sealed(query.journal),
        ...(data === undefined ? {} : { errorData: convexToJson(Registry.value(data)) }),
      };
    } finally {
      const held = this.pulls.get(kind) ?? {
        runs: 0,
        ranges: 0,
        most: 0,
        failed: 0,
        gets: 0,
        named: 0,
        read: 0,
        components: 0,
        invalidated: 0,
        diverged: 0,
        cached: 0,
      };
      held.runs += 1;
      if (cached) held.cached += 1;
      const read = query.read ?? { reads: [], at };
      if (this.#registry.observed === observed) entries.shared = read;
      else entries.observed.set(identity, read);
      this.#cache.set(cache, entries);
      held.most = Math.max(held.most, this.#store.counted.ranges - before.ranges);
      if (failed) {
        held.failed += 1;
        held.error ??= query.value;
      }
      for (const calls of Object.values(this.#components(called))) held.components += calls;
      if (invalidated) held.invalidated += 1;
      if (diverged) held.diverged += 1;
      held.ranges += this.#store.counted.ranges - before.ranges;
      held.gets += this.#store.counted.gets - before.gets;
      const rows: unknown = Reflect.get(Object(request), "rows");
      held.named += Array.isArray(rows) ? rows.length : 0;
      this.#store.unread = undefined;
      held.read += this.#store.counted.read - before.read;
      this.pulls.set(kind, held);
    }
  }

  /** Whether a commit since `query`'s last run, answered or failed, wrote into what it read, or it
   * never ran: as Convex's sync worker, a transition reruns only such a subscription, and an
   * identity change reruns every one. A run no commit since touched holds at the newest version,
   * so the next check reads only the commits after it. */
  #invalidated(query: Subscribed): boolean {
    if (query.read === undefined) return true;
    if (this.#store.overlap(query.read.reads, this.#store.since(query.read.at)).length > 0)
      return true;
    query.read = { reads: query.read.reads, at: this.#store.now };
    return false;
  }

  /** `ran`, a run of `query` handed to the seated session, counted by its kind. */
  #hand(query: Subscribed, ran: Record<string, JSONValue>): Record<string, JSONValue> {
    const kinds = this.handed.get(this.#seat) ?? new Map<string, number>();
    this.handed.set(this.#seat, kinds);
    const kind = query.kind ?? query.udfPath;
    kinds.set(kind, (kinds.get(kind) ?? 0) + (query.value?.length ?? 0));
    const asked: unknown = Reflect.get(Object(query.args), "reads");
    const answers: unknown = ran.value;
    if (kind === "_embedded/keyrings:reads" && Array.isArray(asked) && Array.isArray(answers)) {
      const escrows = new Map<unknown, string>();
      for (const each of asked) {
        const read: unknown = Reflect.get(Object(each), "read");
        if (Reflect.get(Object(read), "kind") !== "escrow") continue;
        const token: unknown = Reflect.get(Object(Reflect.get(Object(read), "args")), "token");
        if (typeof token === "string") escrows.set(Reflect.get(Object(each), "key"), token);
      }
      const tokens = this.escrowed.get(this.#seat) ?? new Map<string, number>();
      this.escrowed.set(this.#seat, tokens);
      for (const answer of answers) {
        const token = escrows.get(Reflect.get(Object(answer), "key"));
        const value: unknown = Reflect.get(Object(answer), "value");
        if (token === undefined) continue;
        if (typeof Reflect.get(Object(value), "root") !== "string") continue;
        if (typeof Reflect.get(Object(value), "invite") !== "string") continue;
        tokens.set(token, (tokens.get(token) ?? 0) + 1);
      }
    }
    return ran;
  }

  async #modified(frame: Record<string, unknown>): Promise<string[]> {
    const base = counted(frame, "baseVersion");
    const next = counted(frame, "newVersion");
    const modifications: JSONValue[] = [];
    const changes: unknown = frame.modifications;
    for (const change of Array.isArray(changes) ? changes : []) {
      const queryId = counted(Object(change), "queryId");
      if (Reflect.get(Object(change), "type") === "Remove") {
        this.#session.queries.delete(queryId);
        modifications.push({ type: "QueryRemoved", queryId });
        continue;
      }
      const args: unknown = Reflect.get(Object(change), "args");
      const journal: unknown = Reflect.get(Object(change), "journal");
      const query: Subscribed = {
        udfPath: String(Reflect.get(Object(change), "udfPath")),
        args: jsonToConvex(Array.isArray(args) ? (args[0] ?? {}) : {}),
      };
      this.#session.queries.set(queryId, query);
      if (typeof journal === "string") {
        query.journal = this.#unsealed(journal);
        // convex-backend `application/src/lib.rs` `read_only_udf_at_ts`: such a query never runs,
        // fails over an empty read set and is answered no journal.
        if (query.journal === undefined) {
          query.read = { reads: [], at: this.#store.now };
          modifications.push({
            queryId,
            type: "QueryFailed",
            errorMessage: "InvalidCursor: Failed to parse cursor",
            logLines: [],
            journal: null,
          });
          continue;
        }
      }
      modifications.push({ queryId, ...this.#hand(query, await this.#run(query)) });
    }
    const added = new Set(modifications.map((change) => Reflect.get(Object(change), "queryId")));
    for (const [queryId, query] of this.#session.queries) {
      if (added.has(queryId) || !this.#invalidated(query)) continue;
      const was = query.value;
      const ran = await this.#run(query);
      if (query.value !== was) modifications.push({ queryId, ...this.#hand(query, ran) });
    }
    this.#session.set = next;
    const start = this.#session.ts;
    this.#session.ts = Math.max(this.#store.now, this.#session.ts);
    const text = JSON.stringify({
      type: "Transition",
      startVersion: this.#version(base, start),
      endVersion: this.#version(next, this.#session.ts),
      modifications,
    });
    return [text];
  }

  /** An action the core's session asked, answered as Convex's sync worker answers one: its
   * response alone, no transition, since an action commits nothing of its own. */
  async #action(frame: Record<string, unknown>): Promise<string[]> {
    const requestId = counted(frame, "requestId");
    const args: unknown = frame.args;
    let response: Record<string, JSONValue>;
    try {
      const value = await this.#registry.action(
        String(frame.udfPath),
        jsonToConvex(Array.isArray(args) ? (args[0] ?? {}) : {}),
      );
      response = { success: true, result: convexToJson(Registry.value(value)) };
    } catch (error) {
      const data: unknown = Reflect.get(Object(error), "data");
      response = {
        success: false,
        result: error instanceof Error ? error.message : String(error),
        ...(data === undefined ? {} : { errorData: convexToJson(Registry.value(data)) }),
      };
    }
    return [JSON.stringify({ type: "ActionResponse", requestId, ...response, logLines: [] })];
  }

  /** `frame`'s mutation, and each job it scheduled, answered to the session that sent it: the
   * core's session is handed each commit's transition, another client's session its response
   * alone. */
  async #mutation(frame: Record<string, unknown>, own: boolean): Promise<string[]> {
    this.logged = [];
    const requestId = counted(frame, "requestId");
    const args: unknown = frame.args;
    const name = String(frame.udfPath);
    const closing = this.#closing;
    if (closing !== undefined && own) {
      this.#closing = undefined;
      this.closed = { code: Socket.INTERNAL, reason: closing };
      return [];
    }
    this.#store.lost = undefined;
    this.#registry.applied.splice(0);
    if (own && name === "embedded:push") {
      const request: unknown = Reflect.get(Object(Array.isArray(args) ? args[0] : {}), "request");
      this.#recorded(request);
      this.#registry.identity = this.#runner(request);
    }
    let response: Record<string, JSONValue>;
    try {
      if (name === this.#failing || Socket.#failed(args, this.#failing))
        throw new Error(Socket.#limit);
      const calls = this.#registry.calls;
      const called = new Map(this.#registry.called);
      const crossing = new Map(this.#registry.entered);
      const reading = new Map(this.#registry.read);
      const stepping = { ...this.#registry.stepped };
      const user = this.#session.user;
      const value = await this.#registry
        .mutation(name, jsonToConvex(Array.isArray(args) ? (args[0] ?? {}) : {}))
        .finally(() => {
          if (own) this.#registry.identity = user;
          this.#registry.keeping = false;
        });
      const spent = this.#store.spent;
      if (own && name === "embedded:push") {
        const request: unknown = Reflect.get(Object(Array.isArray(args) ? args[0] : {}), "request");
        const outcomes = Socket.#told(request, value);
        const carried = Reflect.get(Object(request), "carried") === true;
        for (const run of this.#registry.applied.splice(0)) {
          const outcome = run.counter === null ? null : (outcomes.get(run.counter) ?? null);
          const wrote = spent?.documentsWritten ?? 0;
          this.applied.push({ seat: this.#seat, ...run, carried, outcome, wrote });
        }
        const length = (list: unknown): number => (Array.isArray(list) ? list.length : 0);
        const segments: unknown = Reflect.get(
          Object(Reflect.get(Object(value), "trace")),
          "segments",
        );
        this.#push(
          {
            calls: this.#registry.calls - calls,
            components: this.#components(called),
            crossed: this.#crossed(crossing),
            stepped: {
              calls: this.#registry.stepped.calls - stepping.calls,
              bytes: this.#registry.stepped.bytes - stepping.bytes,
              read: this.#registry.stepped.read - stepping.read,
              written: this.#registry.stepped.written - stepping.written,
            },
            reads: this.#reads(reading),
            read: spent?.documentsRead ?? 0,
            bytes: spent?.bytesRead ?? 0,
            written: spent?.documentsWritten ?? 0,
            tabled: this.#store.tabled,
            refusals: Socket.#refusals(value),
            segments: Object.fromEntries(
              (Array.isArray(segments) ? segments : []).map((segment: unknown) => [
                String(Reflect.get(Object(segment), "name")),
                Number(Reflect.get(Object(segment), "ms")),
              ]),
            ),
            sent: Socket.#carried(request).length + length(Reflect.get(Object(request), "asked")),
            answered: length(Reflect.get(Object(value), "answers")),
            acked: Socket.#acked(value),
            counter: Number(Reflect.get(Object(Socket.#carried(request)[0]), "c") ?? -1),
            named: Number(Reflect.get(Object(request), "acked") ?? -1),
            outcomes: Socket.#outcomes(value),
            frame: Buffer.byteLength(JSON.stringify(args ?? null)),
            reply: Buffer.byteLength(JSON.stringify(convexToJson(Registry.value(value)))),
          },
          String(Reflect.get(Object(request), "replicaId")),
        );
        this.#answered(request, value);
        const refused: unknown = Reflect.get(Object(value), "refused");
        if (refused !== undefined) this.#refuse(request, Reflect.get(Object(refused), "data"));
      }
      response = {
        success: true,
        result: convexToJson(Registry.value(value)),
        ...(spent === undefined
          ? {}
          : {
              spent: {
                read: spent.documentsRead,
                written: spent.documentsWritten,
                ranges: spent.databaseQueries,
                tabled: this.#store.tabled,
              },
            }),
      };
    } catch (error) {
      const data: unknown = Reflect.get(Object(error), "data");
      const request: unknown = Reflect.get(Object(Array.isArray(args) ? args[0] : {}), "request");
      if (own && name === "embedded:push") this.#refuse(request, data);
      response = {
        success: false,
        result: error instanceof Error ? error.message : String(error),
        ...(data === undefined ? {} : { errorData: convexToJson(Registry.value(data)) }),
      };
    }
    const lost = this.#store.lost;
    if (lost !== undefined) {
      this.closed = { code: Socket.INTERNAL, reason: lost };
      return [];
    }
    const frames = [
      JSON.stringify({
        type: "MutationResponse",
        requestId,
        ...response,
        ts: Socket.#stamp(this.#store.now),
        logLines: [],
      }),
    ];
    if (own) frames.push(await this.#transition());
    if (!this.#held) frames.push(...(await this.#jobs(own)));
    return frames;
  }

  /** The component calls made since the registry's calls stood at `before`, by name. */
  #components(before: ReadonlyMap<string, number>): Record<string, number> {
    return Object.fromEntries(
      [...this.#registry.called]
        .filter(
          ([name, calls]) => this.#registry.component(name) && calls > (before.get(name) ?? 0),
        )
        .map(([name, calls]) => [name, calls - (before.get(name) ?? 0)]),
    );
  }

  /** The application's calls of the component since its crossings stood at `before`, by name. */
  #crossed(before: ReadonlyMap<string, number>): Record<string, number> {
    return Object.fromEntries(
      [...this.#registry.entered]
        .filter(([name, calls]) => calls > (before.get(name) ?? 0))
        .map(([name, calls]) => [name, calls - (before.get(name) ?? 0)]),
    );
  }

  /** The documents each function called read since the registry's reads stood at `before`. */
  #reads(before: ReadonlyMap<string, number>): Record<string, number> {
    return Object.fromEntries(
      [...this.#registry.read]
        .filter(([name, read]) => read > (before.get(name) ?? 0))
        .map(([name, read]) => [name, read - (before.get(name) ?? 0)]),
    );
  }

  /** {@link Counted.refusals} of the push answer `value`. */
  static #refusals(this: void, value: unknown): string[] {
    const answers: unknown = Reflect.get(Object(value), "answers");
    return (Array.isArray(answers) ? answers : []).flatMap((answer: unknown) => {
      const outcome: unknown = Reflect.get(Object(answer), "outcome");
      if (outcome !== "rejected" && outcome !== "limitExceeded") return [];
      const error: unknown = Reflect.get(Object(answer), "error");
      const refusal: unknown =
        Reflect.get(Object(Reflect.get(Object(error), "data")), "refusal") ??
        Reflect.get(Object(error), "refusal") ??
        Reflect.get(Object(error), "code");
      return [String(refusal)];
    });
  }

  static #acked(this: void, value: unknown): number {
    const answers: unknown = Reflect.get(Object(value), "answers");
    return (Array.isArray(answers) ? answers : []).filter(
      (answer: unknown) => Reflect.get(Object(answer), "outcome") === "acked",
    ).length;
  }

  /** Keeps the push that just committed, with the commits since its device's push before it,
   * which {@link pushes} checks it against: a device is its replica, whichever seat sent it. */
  #push(counted: Counted, device: string): void {
    this.#pushes.push({
      ...counted,
      device,
      at: this.#commits.length,
      since: this.#pushed.get(device),
    });
    this.#pushed.set(device, this.#commits.length);
    this.#commits.push({
      session: this.#session,
      device,
      job: false,
      name: "embedded:push",
      footprint: this.#store.footprint,
    });
  }

  /** What the store's transactions counted so far (`Versions.counted`). */
  get counted(): Readonly<Versions["counted"] & { built: number }> {
    return { ...this.#store.counted, sited: Versions.sited, built: this.#built.count };
  }

  /** Each push counted, its conflicts found only when asked, outside every answer. */
  get pushes(): (Counted & { replica: string; push: string[]; settle: string[] })[] {
    return this.#pushes.map(({ device, at, since, ...counted }) => {
      const footprint = this.#commits[at]?.footprint ?? { reads: [], writes: [] };
      const beside = since === undefined ? [] : this.#commits.slice(since + 1, at);
      const conflicts = (job: boolean): string[] => [
        ...new Set(
          beside
            .filter((commit) => (job ? commit.job : !commit.job && commit.device !== device))
            .flatMap((commit) =>
              [
                ...this.#store.overlap(footprint.reads, commit.footprint.writes),
                ...this.#store.overlap(commit.footprint.reads, footprint.writes),
              ].map(
                (read) =>
                  `${job ? `${commit.name} ` : ""}${
                    "index" in read
                      ? `${read.table}.${read.index}[${read.bounds.map(({ field }) => field).join(",")}]`
                      : `${read.table}._id`
                  }`,
              ),
            ),
        ),
      ];
      return { ...counted, replica: device, push: conflicts(false), settle: conflicts(true) };
    });
  }

  /** Every job scheduled until none is left, each answered with a transition where `own`; where
   * `released`, each whose reads an earlier one wrote into counted conflicted, but for the jobs
   * that scheduled it, through whose commits it was scheduled, so it never runs beside them. */
  async #jobs(own: boolean, released = false): Promise<string[]> {
    const frames: string[] = [];
    const ran: { job: string | undefined; footprint: Versions["footprint"] }[] = [];
    const scheduled = new Map<string, string>();
    for (let runs = 0; this.#registry.pending; runs += 1) {
      if (runs >= JOBS)
        throw new EmbeddedInvariantError("socket: the scheduled jobs never went idle");
      const called = new Map(this.#registry.called);
      const crossing = new Map(this.#registry.entered);
      const reading = new Map(this.#registry.read);
      const calls = this.#registry.calls;
      const failed = await this.#registry.step();
      if (failed !== undefined) process.stderr.write(`socket: a job failed: ${failed}\n`);
      const read = this.#store.spent?.documentsRead ?? 0;
      const written = this.#store.spent?.documentsWritten ?? 0;
      const named = this.#registry.last ?? "";
      this.#commits.push({
        session: this.#session,
        job: true,
        name: named,
        footprint: this.#store.footprint,
      });
      this.settles.push({
        name: named,
        calls: this.#registry.calls - calls,
        components: this.#components(called),
        crossed: this.#crossed(crossing),
        reads: this.#reads(reading),
        read,
        written,
        tabled: this.#store.tabled,
      });
      const spent = this.#ran.spent[named] ?? { read: 0, written: 0 };
      this.#ran.spent[named] = { read: spent.read + read, written: spent.written + written };
      this.#ran.runs += 1;
      this.#ran.read += read;
      this.#ran.written += written;
      if (released) {
        const { footprint } = this.#store;
        const { job } = this.#registry;
        const before = new Set<string>();
        for (let at = job; at !== undefined; at = scheduled.get(at)) before.add(at);
        const overlapped = ran
          .filter((earlier) => earlier.job === undefined || !before.has(earlier.job))
          .flatMap(({ footprint: { writes } }) => this.#store.overlap(footprint.reads, writes));
        if (overlapped.length > 0) {
          const name = this.#registry.last ?? "";
          this.#ran.conflicted[name] = (this.#ran.conflicted[name] ?? 0) + 1;
          const reads = new Set(
            overlapped.map((read) =>
              "index" in read ? `${read.table}.${read.index}` : read.table,
            ),
          );
          process.stderr.write(`socket: released ${name} conflicted on ${[...reads].join(", ")}\n`);
        }
        ran.push({ job, footprint });
        for (const { table, id, before: was } of footprint.writes)
          if (table === "_scheduled_functions" && was === undefined && job !== undefined)
            scheduled.set(id, job);
      }
      if (own) frames.push(await this.#transition());
    }
    return frames;
  }

  hold(): string[] {
    this.#held = true;
    return [];
  }

  /** Loses the transaction of every later mutation that calls `path`, or none once `path` is
   * absent ({@link Registry.losing}). */
  lose(path: string | undefined): string[] {
    this.#registry.losing = path;
    return [];
  }

  /** Closes the core's socket with 1011 and `reason` at its next mutation, which never runs. */
  close(reason: string | undefined): string[] {
    this.#closing = reason;
    return [];
  }

  /** Fails every later mutation of `path` untyped, and every pushed record of it but its stub,
   * which runs no handler, and every later run of a query of it once its handler returned, or none
   * once `path` is absent. */
  fail(path: string | undefined): string[] {
    this.#failing = path;
    return [];
  }

  /** Runs session `seat`'s next push of a record as `subject`, whoever its session is signed in as,
   * and keeps what it wrote though it rolls back: no deployment does so, and the oracle's
   * `identity` check is red where one did. */
  impersonate(seat: number, subject: string): string[] {
    this.#impersonated = { seat, subject };
    return [];
  }

  /** Who a push of `request` runs as: its session's user, but an impersonated session's next push
   * of a record. */
  #runner(request: unknown): UserIdentity | null {
    const user = this.#session.user;
    const planted = this.#impersonated;
    if (planted?.seat !== this.#seat || Socket.#carried(request).length === 0 || user === null)
      return user;
    this.#impersonated = undefined;
    this.#registry.keeping = true;
    const { subject } = planted;
    return { ...user, subject, tokenIdentifier: `${user.issuer}|${subject}` };
  }

  /** The counter each of a push's answers is of: the asked ones' in order, then its records'. */
  static #counters(request: unknown): number[] {
    const asked: unknown = Reflect.get(Object(request), "asked");
    return [
      ...(Array.isArray(asked) ? asked : []).map((each: unknown) =>
        Number(Reflect.get(Object(each), "counter")),
      ),
      ...Socket.#carried(request).map((record) => Number(Reflect.get(Object(record), "c"))),
    ];
  }

  /** The outcome a push's `value` answers each counter with. */
  static #told(request: unknown, value: unknown): Map<number, string> {
    const answers: unknown = Reflect.get(Object(value), "answers");
    const counters = Socket.#counters(request);
    const outcomes = new Map<number, string>();
    for (const [at, answer] of (Array.isArray(answers) ? answers : []).entries()) {
      const counter = counters[at];
      const outcome: unknown = Reflect.get(Object(answer), "outcome");
      if (counter !== undefined && typeof outcome === "string") outcomes.set(counter, outcome);
    }
    return outcomes;
  }

  /** A push's answers by outcome. */
  static #outcomes(value: unknown): Record<string, number> {
    const answers: unknown = Reflect.get(Object(value), "answers");
    const outcomes: Record<string, number> = {};
    for (const answer of Array.isArray(answers) ? answers : []) {
      const outcome = String(Reflect.get(Object(answer), "outcome"));
      outcomes[outcome] = (outcomes[outcome] ?? 0) + 1;
    }
    return outcomes;
  }

  /** The answers that decide a record: an applied verdict, or a refusal its device archives
   * (docs/spec/sync/push.yaml, Settles; docs/spec/sync/reclaim.yaml, Reclaimed). */
  static readonly #decided = new Set([
    "merge",
    "head",
    "none",
    "rejected",
    "limitExceeded",
    "reclaimed",
    "acked",
  ]);

  /** Files a forward the deployment refused with `data` ({@link refused}); no other request. */
  #refuse(request: unknown, data: unknown): void {
    if (Reflect.get(Object(request), "kind") !== "forward") return;
    this.refused.push({
      seat: this.#seat,
      mutation: String(Reflect.get(Object(request), "mutationId")),
      path: String(Reflect.get(Object(request), "functionName")),
      args: convexToJson(jsonToConvex(Reflect.get(Object(request), "args") ?? null)),
      code:
        data === undefined
          ? null
          : convexToJson(Registry.value(Reflect.get(Object(data), "code") ?? null)),
      logged: this.logged,
    });
  }

  /** The records a push carries, in counter order. */
  static #carried(request: unknown): readonly unknown[] {
    const records: unknown = Reflect.get(Object(request), "records");
    return Array.isArray(records) ? records : [];
  }

  /** The records a push carries, kept before it runs: a stub names a record that failed, whose
   * arguments only its first push carried (docs/spec/sync/push.yaml, Untyped). */
  #recorded(request: unknown): void {
    for (const record of Socket.#carried(request)) {
      const at = `${String(Reflect.get(Object(request), "replicaId"))} ${String(Reflect.get(Object(record), "c"))}`;
      this.#records.set(at, {
        mutation: String(Reflect.get(Object(record), "s")),
        path: String(Reflect.get(Object(record), "n")),
        args:
          Reflect.get(Object(record), "x") === undefined
            ? (Reflect.get(Object(record), "a") ?? null)
            : (this.#records.get(at)?.args ?? null),
        inserts: String(Reflect.get(Object(record), "i") ?? "")
          .split(",")
          .filter((id) => id !== ""),
      });
    }
  }

  /** A push's answers, the asked counters' in order and then its records': each decided one of a
   * record its writer pushed is {@link Socket.decided}, each refused one {@link Socket.rejected}. */
  #answered(request: unknown, value: unknown): void {
    const writer = String(Reflect.get(Object(request), "replicaId"));
    const counters = Socket.#counters(request);
    const answers: unknown = Reflect.get(Object(value), "answers");
    for (const [at, answer] of (Array.isArray(answers) ? answers : []).entries()) {
      const outcome: unknown = Reflect.get(Object(answer), "outcome");
      const pushed = this.#records.get(`${writer} ${String(counters[at])}`);
      if (pushed === undefined || typeof outcome !== "string") continue;
      if (Socket.#decided.has(outcome)) {
        const { mutation, path, args } = pushed;
        this.decided.push({ seat: this.#seat, mutation, path, args, outcome });
      }
      if (outcome !== "rejected" && outcome !== "limitExceeded") continue;
      const error: unknown = Reflect.get(Object(answer), "error");
      const data: unknown = Reflect.get(Object(error), "data");
      const code: unknown = Reflect.get(Object(data), "code") ?? Reflect.get(Object(error), "code");
      const missing: unknown = code === "NOT_FOUND" ? Reflect.get(Object(data), "id") : undefined;
      const reason: unknown =
        Reflect.get(Object(data), "reason") ?? Reflect.get(Object(error), "reason");
      const { mutation, path, inserts } = pushed;
      this.rejected.push({
        seat: this.#seat,
        mutation,
        path,
        inserts,
        code: typeof code === "string" ? code : null,
        reason: typeof reason === "string" ? reason : null,
        missing: typeof missing === "string" ? missing : null,
      });
    }
  }

  /** Whether `args` push a record of `path` that runs its handler: a record, no stub's. */
  static #failed(args: unknown, path: string | undefined): boolean {
    const request: unknown = Reflect.get(Object(Array.isArray(args) ? args[0] : {}), "request");
    const records = Socket.#carried(request);
    if (path === undefined) return false;
    if (records.length === 0) return Reflect.get(Object(request), "kind") === path;
    return records.some(
      (record) =>
        Reflect.get(Object(record), "n") === path && Reflect.get(Object(record), "x") === undefined,
    );
  }

  /** The scheduler released: each waiting job run as another client's commit, which reaches a
   * core's session by `moved`. */
  async release(): Promise<string[]> {
    this.#held = false;
    return await this.#jobs(false, true);
  }

  /** The deployment's clock moved `by` milliseconds, else to its next scheduled job's time: each job
   * then due run, unless the scheduler is held, as another client's commits, which reach a core's
   * session by `moved`. */
  async elapse(by?: number): Promise<string[]> {
    this.#registry.elapse(by);
    return this.#held ? [] : await this.#jobs(false);
  }

  /** Every commit since the core's session's last transition handed to it unasked, as Convex's
   * sync worker hands a session each commit that moved one of its queries. */
  async moved(): Promise<string[]> {
    return [await this.#transition()];
  }

  /**
   * The session's identity set by `frame`'s token, as Convex's sync worker validates it: a JWT's
   * `iss` and `sub` claims, its `tokenIdentifier` the two joined, the oracle verifying no
   * signature. Answered with a transition to the next identity version, every query run again.
   */
  async #authenticated(frame: Record<string, unknown>): Promise<string[]> {
    const token = frame.tokenType === "User" ? String(frame.value) : "";
    const payload = token.split(".")[1];
    const claims: unknown =
      payload === undefined ? null : JSON.parse(Buffer.from(payload, "base64url").toString());
    const issuer: unknown = Reflect.get(Object(claims), "iss");
    const subject: unknown = Reflect.get(Object(claims), "sub");
    const expires: unknown = Reflect.get(Object(claims), "exp");
    // Convex's sync worker refuses a token past its `exp`, the session's identity unmoved.
    if (typeof expires === "number" && expires * 1000 <= this.#registry.clock)
      return [
        JSON.stringify({
          type: "AuthError",
          error: "Could not verify token claim: the token has expired",
          baseVersion: frame.baseVersion,
          authUpdateAttempted: true,
        }),
      ];
    const from = this.#session.identity;
    this.#session.identity = from + 1;
    this.#session.user =
      typeof issuer === "string" && typeof subject === "string"
        ? { tokenIdentifier: `${issuer}|${subject}`, issuer, subject }
        : null;
    this.#registry.identity = this.#session.user;
    const start = this.#session.ts;
    this.#session.ts = Math.max(this.#store.now, this.#session.ts);
    const modifications: JSONValue[] = [];
    for (const [queryId, query] of this.#session.queries) {
      const was = query.value;
      const ran = await this.#run(query);
      if (query.value !== was) modifications.push({ queryId, ...this.#hand(query, ran) });
    }
    return [
      JSON.stringify({
        type: "Transition",
        startVersion: this.#version(this.#session.set, start, from),
        endVersion: this.#version(this.#session.set, this.#session.ts),
        modifications,
      }),
    ];
  }

  /** A transition to the newest commit, holding each subscribed query whose value it moved. */
  async #transition(): Promise<string> {
    const start = this.#session.ts;
    this.#session.ts = Math.max(this.#store.now, this.#session.ts);
    const modifications: JSONValue[] = [];
    for (const [queryId, query] of this.#session.queries) {
      if (!this.#invalidated(query)) continue;
      const was = query.value;
      const ran = await this.#run(query);
      if (query.value !== was) modifications.push({ queryId, ...this.#hand(query, ran) });
    }
    return JSON.stringify({
      type: "Transition",
      startVersion: this.#version(this.#session.set, start),
      endVersion: this.#version(this.#session.set, this.#session.ts),
      modifications,
    });
  }

  async frame(text: string): Promise<string[]> {
    const frame: unknown = JSON.parse(text);
    const record: Record<string, unknown> = Object(frame);
    switch (record.type) {
      case "ModifyQuerySet":
        return await this.#modified(record);
      case "Mutation":
        return await this.#mutation(record, true);
      case "Action":
        return await this.#action(record);
      case "Authenticate":
        return await this.#authenticated(record);
      default:
        return [];
    }
  }

  /** Another client's mutation, over a session of its own. */
  async other(text: string): Promise<string[]> {
    const frame: unknown = JSON.parse(text);
    return await this.#mutation(Object(frame), false);
  }

  /** Every table as it stands now, kept as `convex export` writes it. */
  snapshot(): string[] {
    this.#snapshot = this.#store.newest;
    return [];
  }

  /** Every table replaced by the snapshot's, ids kept, as `convex import --replace-all` of the
   * export does (docs/spec/sync/drift.yaml, Diverged): the core's session handed the transition to
   * that commit. A system table is left, as an import leaves the scheduler's. */
  async restore(): Promise<string[]> {
    const snapshot = this.#snapshot;
    if (snapshot === undefined) throw new EmbeddedInvariantError("socket: no snapshot to restore");
    const tables = new Set([...this.#store.newest.keys(), ...snapshot.keys()]);
    this.#store.unlimited = true;
    try {
      await this.#store.write(async (ctx) => {
        for (const table of tables) {
          if (table.startsWith("_")) continue;
          for (const held of this.#store.docs(table)) await ctx.db.delete(table, held._id);
          for (const doc of snapshot.get(table)?.values() ?? [])
            await ctx.db.insert(table, { ...doc });
        }
      });
    } finally {
      this.#store.unlimited = false;
    }
    return [await this.#transition()];
  }

  /** Every table but the system's, written to `path` with the version it stands at. */
  export(path: string): string[] {
    const tables = [...this.#store.newest]
      .filter(([table]) => !table.startsWith("_"))
      .map(([table, rows]) => [table, [...rows.values()].map((doc) => Values.convexJson(doc))]);
    writeFileSync(path, JSON.stringify({ version: this.#store.now, tables }));
    return [];
  }

  /** The tables {@link export} wrote to `path`, ids and creation times kept, over this deployment's:
   * every later commit is past the version and each creation time they were written at. */
  async import(path: string): Promise<string[]> {
    const { version, tables }: { version: number; tables: [string, JSONValue[]][] } = JSON.parse(
      readFileSync(path, "utf8"),
    );
    while (this.#store.now < version) await this.#store.write(async () => {});
    let newest = 0;
    for (const [table, docs] of tables) {
      const rows = docs.flatMap((doc) => {
        const row = record(jsonToConvex(doc));
        return row === undefined ? [] : [row];
      });
      for (const row of rows) newest = Math.max(newest, Number(row._creationTime));
      await this.#laid(table, rows);
    }
    while (this.#store.create() < newest);
    return [];
  }

  /** `docs` inserted into `table` as one commit past the write limits, as a deployment seeded over
   * many commits holds them: another client's commit, which reaches a core's session by `moved`. */
  async insert(table: string, docs: readonly Record<string, unknown>[]): Promise<string[]> {
    await this.#laid(this.#store.scoped(table), docs);
    return [];
  }

  /** {@link insert}'s commit, into the table keyed `key`. */
  async #laid(key: string, docs: readonly Record<string, unknown>[]): Promise<void> {
    this.#store.unlimited = true;
    try {
      await this.#store.write(async (ctx) => {
        for (const doc of docs) await ctx.db.insert(key, { ...doc });
      });
    } finally {
      this.#store.unlimited = false;
    }
  }

  /** The entry holding the first `Key` of `row`'s keyring with its last byte, its signature's,
   * altered (docs/spec/sync/keys.yaml, Split). */
  async fork(row: string): Promise<void> {
    const keyring = this.#store.docs("keyrings").find((doc) => doc.row === row);
    await this.#store.write(async (ctx) => {
      for (const entry of await ctx.db.query("entries").collect()) {
        if (entry.keyring !== keyring?._id || entry.key === undefined) continue;
        if (!(entry.bytes instanceof ArrayBuffer)) continue;
        const bytes = new Uint8Array(entry.bytes.slice(0));
        bytes[bytes.length - 1] ^= 255;
        await ctx.db.patch("entries", entry._id, { bytes: bytes.buffer });
        return;
      }
      throw new EmbeddedInvariantError(`socket: no keyring of ${row} holds a Key`);
    });
  }

  /** `table`'s row `id`'s held text `name` wedged (docs/spec/fields/log.yaml, Wedged): its row's
   * control holding a failure, which no settle folds past. */
  async wedge(table: string, id: string, name: string): Promise<string[]> {
    const field = Lineage.ref(table, id, name);
    if (!this.#store.docs("chunkHeads").some((doc) => doc.field === field))
      throw new EmbeddedInvariantError(`socket: no control holds ${table}.${name} of ${id}`);
    const control = this.#store
      .docs("rowControls")
      .find((doc) => doc.table === table && doc.rowId === id);
    const link = {
      kind: "wedged" as const,
      code: "EMBEDDED_INVARIANT",
      message: "fold",
      digest: CURRENT_WIRE_CONTRACT_ID,
    };
    await this.#store.write(async (ctx) => {
      if (control === undefined)
        await ctx.db.insert("rowControls", { table, rowId: id, term: 0, link });
      else await ctx.db.patch("rowControls", control._id, { link });
    });
    return [];
  }

  /**
   * Convex's upload endpoint: a POST's bytes stored as a `_storage` document, its digest as Convex
   * spells it (docs/spec/files/storage.yaml, Digest), answered with the file's id.
   */
  async upload(contentType: string | undefined, bytes: Uint8Array): Promise<string> {
    const sha256 = createHash("sha256").update(bytes).digest("base64");
    return await this.#store.write(
      async (ctx) =>
        await ctx.db.insert("_storage", {
          sha256,
          size: bytes.byteLength,
          ...(contentType === undefined ? {} : { contentType }),
        }),
    );
  }

  /** The session's token lapsed, as Convex's sync worker reports a token whose validity ends
   * mid-session: an `AuthError` at the session's identity version that no token update attempted
   * (docs/spec/sync/auth/switch.yaml, Stale). */
  lapse(): string[] {
    return [
      JSON.stringify({
        type: "AuthError",
        error: "Could not verify token claim: the token has expired",
        baseVersion: this.#session.identity,
        authUpdateAttempted: false,
      }),
    ];
  }

  /** {@link Registry.deployment} */
  rename(name: string): void {
    this.#registry.deployment = name;
  }

  /** The key journals are sealed under replaced, as a backend whose journal version moved. */
  reseal(): void {
    this.#key += 1;
  }

  /** The stamp's contract rotated: the next `contracts:reset` begins a reset of the state. */
  async rotate(): Promise<string[]> {
    await this.#store.write(async (ctx) => {
      const stamp = await ctx.db.query("contracts").first();
      if (stamp === null) throw new EmbeddedInvariantError("socket: no call stamped the state");
      await ctx.db.patch("contracts", stamp._id, { wire: "rotated" });
    });
    return [];
  }

  /** Every later patch of `table`'s rows `ids` refused as the application's validator refuses a
   * value, or none once `rows` is absent: a held text's settle then flips the write it folds, a
   * rich text's wedges its field (docs/spec/fields/log.yaml, Wedged). */
  /** Refuses the point read of each of `ids` in every later lookup run. */
  unlook(ids: readonly string[]): string[] {
    for (const id of ids) this.#unlooked.add(id);
    return [];
  }

  refuse(rows: { table: string; ids: readonly string[] } | undefined): string[] {
    this.#store.validator =
      rows === undefined
        ? undefined
        : (table, doc) =>
            table === rows.table && rows.ids.includes(String(doc._id))
              ? "Value does not match validator."
              : undefined;
    return [];
  }

  /** The scheduled jobs run so far, by function name. */
  get ran(): Record<string, number> {
    return Object.fromEntries(this.#registry.ran);
  }

  /** {@link Registry.chains} */
  get chains(): readonly string[] {
    return this.#registry.chains;
  }

  /** The scheduled jobs run so far, the documents they read and wrote, all told and by name, and
   * those a release ran that conflicted, by name. */
  get jobs(): {
    runs: number;
    read: number;
    written: number;
    conflicted: Record<string, number>;
    spent: Record<string, { read: number; written: number }>;
  } {
    return {
      ...this.#ran,
      conflicted: { ...this.#ran.conflicted },
      spent: Object.fromEntries(
        Object.entries(this.#ran.spent).map(([name, spent]) => [name, { ...spent }]),
      ),
    };
  }

  /** The bytes every committed mutation wrote so far, by table. */
  get written(): Record<string, number> {
    return Object.fromEntries(this.#store.written);
  }

  /** The documents `table` holds: the application's table where it has one, as Convex's
   * dashboard lists the root's tables first, else the component's. */
  rows(table: string): readonly unknown[] {
    return this.#store.docs(this.#store.scoped(table));
  }

  /** How many documents `table` holds. */
  documents(table: string): number {
    return this.#store.docs(this.#store.scoped(table)).length;
  }
}

// Convex Auth's tokens name its core's mount under the deployment as their issuer
// (`server/session.ts`, `Session.decode`).
process.env.CONVEX_CLOUD_URL ??= "https://oracle.convex.cloud";
// The one relay the directory lists, through which devices of two principals dial each other
// (docs/spec/sync/peers.yaml, Homes).
process.env.CONVEX_EMBEDDED_RELAYS ??= "https://relay.oracle.test/";
const application = APPLICATIONS[process.argv[2] ?? "bench"];
if (application === undefined)
  throw new EmbeddedInvariantError(`socket: no application ${String(process.argv[2])}`);
const { convexDir } = application;
// Every value the deployment draws (an epoch, a key's secret, a nonce, a mutation id) is drawn from
// one stream seeded alike in every process, so a world's history replays from its tape alone
// (docs/spec/runtime/globals.yaml, Drawn).
const drawn = EntropyStream.seeded(process.argv[3] ?? "0");
Math.random = () => drawn.random();
crypto.randomUUID = () => drawn.uuid();
crypto.getRandomValues = (view) => (view === null ? view : drawn.fill(view));
const contexts = await Contexts.open(convexDir, `${convexDir}/_embedded/transport`, new Set());
const socket = new Socket(application, contexts.reads);

const nonce = ConvexStore.nonce;
let random = 0;
ConvexStore.nonce = () => {
  random += 1;
  return nonce();
};
const quiet = { log: console.log, info: console.info, warn: console.warn, error: console.error };
const said = (...args: unknown[]): void => {
  if (process.env.SOCKET_DEBUG !== undefined)
    process.stderr.write(`${args.map(String).join(" ")}\n`);
};
const erred = (...args: unknown[]): void => {
  socket.logged.push(args.map(String).join(" "));
  said(...args);
};
Object.assign(console, { log: said, info: said, warn: said, error: erred });
for await (const line of createInterface({ input: process.stdin })) {
  if (line === "") continue;
  const asked: unknown = JSON.parse(line);
  const seated: unknown = Reflect.get(Object(asked), "session");
  socket.seat(typeof seated === "number" ? seated : 0);
  const impersonated = record(Reflect.get(Object(asked), "impersonate"));
  if (impersonated !== undefined) {
    const { seat, subject } = impersonated;
    if (typeof seat !== "number" || typeof subject !== "string")
      throw new EmbeddedInvariantError("socket: impersonate names no seat and subject");
    process.stdout.write(`${JSON.stringify({ frames: socket.impersonate(seat, subject) })}\n`);
    continue;
  }
  const frame: unknown = Reflect.get(Object(asked), "frame");
  const other: unknown = Reflect.get(Object(asked), "other");
  const failing: unknown = Reflect.get(Object(asked), "fail");
  const losing: unknown = Reflect.get(Object(asked), "lose");
  const closing: unknown = Reflect.get(Object(asked), "close");
  const wedged: unknown = Reflect.get(Object(asked), "wedge");
  const refused: unknown = Reflect.get(Object(asked), "refuse");
  const unlooked: unknown = Reflect.get(Object(asked), "unlook");
  if (Array.isArray(unlooked)) {
    process.stdout.write(`${JSON.stringify({ frames: socket.unlook(unlooked.map(String)) })}\n`);
    continue;
  }
  const text = (from: unknown, name: string): string => String(Reflect.get(Object(from), name));
  if (wedged !== undefined) {
    await socket.wedge(text(wedged, "table"), text(wedged, "id"), text(wedged, "name"));
    process.stdout.write(`${JSON.stringify({ frames: [] })}\n`);
    continue;
  }
  const forked: unknown = Reflect.get(Object(asked), "fork");
  if (typeof forked === "string") {
    await socket.fork(forked);
    process.stdout.write(`${JSON.stringify({ frames: [] })}\n`);
    continue;
  }
  const posted: unknown = Reflect.get(Object(asked), "upload");
  if (posted !== undefined) {
    const type: unknown = Reflect.get(Object(posted), "contentType");
    const storageId = await socket.upload(
      typeof type === "string" ? type : undefined,
      Buffer.from(text(posted, "bytes"), "base64"),
    );
    process.stdout.write(`${JSON.stringify({ frames: [], storageId })}\n`);
    continue;
  }
  if (Reflect.get(Object(asked), "snapshot") === true) {
    process.stdout.write(`${JSON.stringify({ frames: socket.snapshot() })}\n`);
    continue;
  }
  const exported: unknown = Reflect.get(Object(asked), "export");
  if (typeof exported === "string") {
    process.stdout.write(`${JSON.stringify({ frames: socket.export(exported) })}\n`);
    continue;
  }
  const imported: unknown = Reflect.get(Object(asked), "import");
  if (typeof imported === "string") {
    process.stdout.write(`${JSON.stringify({ frames: await socket.import(imported) })}\n`);
    continue;
  }
  const inserted: unknown = Reflect.get(Object(asked), "insert");
  if (inserted !== undefined) {
    const docs: unknown = Reflect.get(Object(inserted), "docs");
    const rows = (Array.isArray(docs) ? docs : []).map((doc: JSONValue) => jsonToConvex(doc));
    process.stdout.write(
      `${JSON.stringify({
        frames: await socket.insert(
          text(inserted, "table"),
          rows.flatMap((row) => {
            const doc = record(row);
            return doc === undefined ? [] : [doc];
          }),
        ),
      })}\n`,
    );
    continue;
  }
  if (Reflect.get(Object(asked), "restore") === true) {
    process.stdout.write(`${JSON.stringify({ frames: await socket.restore() })}\n`);
    continue;
  }
  const renamed: unknown = Reflect.get(Object(asked), "rename");
  if (typeof renamed === "string") {
    socket.rename(renamed);
    process.stdout.write(`${JSON.stringify({ frames: [] })}\n`);
    continue;
  }
  if (Reflect.get(Object(asked), "reseal") === true) {
    socket.reseal();
    process.stdout.write(`${JSON.stringify({ frames: [] })}\n`);
    continue;
  }
  if (Reflect.get(Object(asked), "rotate") === true) {
    await socket.rotate();
    process.stdout.write(`${JSON.stringify({ frames: [] })}\n`);
    continue;
  }
  if (refused !== undefined) {
    const ids: unknown = Reflect.get(Object(refused), "ids");
    socket.refuse(
      refused === null
        ? undefined
        : {
            table: text(refused, "table"),
            ids: Array.isArray(ids) ? ids.map(String) : [],
          },
    );
    process.stdout.write(`${JSON.stringify({ frames: [] })}\n`);
    continue;
  }
  if (Reflect.get(Object(asked), "ran") === true) {
    process.stdout.write(`${JSON.stringify({ frames: [], ran: socket.ran, jobs: socket.jobs })}\n`);
    continue;
  }
  if (Reflect.get(Object(asked), "settles") === true) {
    process.stdout.write(`${JSON.stringify({ frames: [], settles: socket.settles })}\n`);
    continue;
  }
  if (Reflect.get(Object(asked), "chains") === true) {
    process.stdout.write(`${JSON.stringify({ frames: [], chains: socket.chains })}\n`);
    continue;
  }
  if (Reflect.get(Object(asked), "decided") === true) {
    process.stdout.write(`${JSON.stringify({ frames: [], decided: socket.decided })}\n`);
    continue;
  }
  if (Reflect.get(Object(asked), "applied") === true) {
    process.stdout.write(`${JSON.stringify({ frames: [], applied: socket.applied })}\n`);
    continue;
  }
  if (Reflect.get(Object(asked), "refused") === true) {
    process.stdout.write(`${JSON.stringify({ frames: [], refused: socket.refused })}\n`);
    continue;
  }
  if (Reflect.get(Object(asked), "rejected") === true) {
    process.stdout.write(`${JSON.stringify({ frames: [], rejected: socket.rejected })}\n`);
    continue;
  }
  if (Reflect.get(Object(asked), "counted") === true) {
    process.stdout.write(`${JSON.stringify({ frames: [], counted: socket.counted })}\n`);
    continue;
  }
  if (Reflect.get(Object(asked), "pushes") === true) {
    process.stdout.write(`${JSON.stringify({ frames: [], pushes: socket.pushes })}\n`);
    continue;
  }
  if (Reflect.get(Object(asked), "pulls") === true) {
    process.stdout.write(
      `${JSON.stringify({
        frames: [],
        pulls: Object.fromEntries(socket.pulls),
        handed: Object.fromEntries(
          [...socket.handed].map(([seat, kinds]) => [seat, Object.fromEntries(kinds)]),
        ),
        escrowed: Object.fromEntries(
          [...socket.escrowed].map(([seat, tokens]) => [seat, Object.fromEntries(tokens)]),
        ),
      })}\n`,
    );
    continue;
  }
  if (Reflect.get(Object(asked), "drawn") === true) {
    process.stdout.write(`${JSON.stringify({ frames: [], drawn: random })}\n`);
    continue;
  }
  if (Reflect.get(Object(asked), "written") === true) {
    process.stdout.write(`${JSON.stringify({ frames: [], written: socket.written })}\n`);
    continue;
  }
  // docs/spec/sync/peers.yaml, Members: the deployment's relays moved, read at its next answer.
  const relays: unknown = Reflect.get(Object(asked), "relays");
  if (typeof relays === "string") {
    process.env.CONVEX_EMBEDDED_RELAYS = relays;
    process.stdout.write(`${JSON.stringify({ frames: [] })}\n`);
    continue;
  }
  const listed: unknown = Reflect.get(Object(asked), "rows");
  if (typeof listed === "string") {
    process.stdout.write(
      `${JSON.stringify({ frames: [], rows: socket.rows(listed).map((doc) => convexToJson(Registry.value(doc))) })}\n`,
    );
    continue;
  }
  const counted: unknown = Reflect.get(Object(asked), "documents");
  if (typeof counted === "string") {
    process.stdout.write(
      `${JSON.stringify({ frames: [], documents: socket.documents(counted) })}\n`,
    );
    continue;
  }
  const batch: unknown = Reflect.get(Object(asked), "batch");
  if (Array.isArray(batch)) {
    const kept: string[] = [];
    const merged = new Map<unknown, unknown>();
    let first: unknown;
    let last: unknown;
    for (const text of batch) {
      for (const answered of await socket.frame(String(text))) {
        const parsed: unknown = JSON.parse(answered);
        if (Reflect.get(Object(parsed), "type") !== "Transition") {
          kept.push(answered);
          continue;
        }
        first ??= Reflect.get(Object(parsed), "startVersion");
        last = Reflect.get(Object(parsed), "endVersion");
        const changes: unknown = Reflect.get(Object(parsed), "modifications");
        for (const change of Array.isArray(changes) ? changes : [])
          merged.set(Reflect.get(Object(change), "queryId"), change);
      }
    }
    if (last !== undefined)
      kept.push(
        JSON.stringify({
          type: "Transition",
          startVersion: first,
          endVersion: last,
          modifications: [...merged.values()],
        }),
      );
    process.stdout.write(`${JSON.stringify({ frames: kept })}\n`);
    continue;
  }
  const frames =
    typeof frame === "string"
      ? await socket.frame(frame)
      : typeof other === "string"
        ? await socket.other(other)
        : failing !== undefined
          ? socket.fail(typeof failing === "string" ? failing : undefined)
          : losing !== undefined
            ? socket.lose(typeof losing === "string" ? losing : undefined)
            : closing !== undefined
              ? socket.close(typeof closing === "string" ? closing : undefined)
              : Reflect.get(Object(asked), "hold") === true
                ? socket.hold()
                : Reflect.get(Object(asked), "release") === true
                  ? await socket.release()
                  : Reflect.get(Object(asked), "moved") === true
                    ? await socket.moved()
                    : Reflect.get(Object(asked), "elapse") === true
                      ? await socket.elapse()
                      : typeof Reflect.get(Object(asked), "elapse") === "number"
                        ? await socket.elapse(Number(Reflect.get(Object(asked), "elapse")))
                        : Reflect.get(Object(asked), "lapse") === true
                          ? socket.lapse()
                          : socket.connect();
  const closed = socket.closed;
  socket.closed = undefined;
  process.stdout.write(
    `${JSON.stringify(closed === undefined ? { frames } : { frames, closed })}\n`,
  );
}
Object.assign(console, quiet);
process.stderr.write(`socket pulls ${JSON.stringify(Object.fromEntries(socket.pulls))}\n`);
