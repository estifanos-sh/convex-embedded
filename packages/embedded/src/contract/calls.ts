import type { Online } from "../../../../docs/spec/queries/watches.yaml";
import type { Judge } from "../../../../docs/spec/runtime/tabs.yaml";
import type { Holder } from "../../../../docs/spec/sync/auth/claims.yaml";
/**
 * The storage binding's call table: every type that crosses between the package's JavaScript and
 * a store artifact, and every operation of the receiver table, in one declaration.
 * `tools/generate.ts` evaluates it and generates both sides' types and binary codecs from it
 * (`crates/binding` and `src/storage/call.ts`), and folds it into the `storage` and `host`
 * contract identities.
 *
 * A type expression is a scalar (`bool`, `flag`, `u32`, `i64`, `f64`, `bigint`, `str`, `bytes`, `json`,
 * `value`), a declared name, or either followed by `[]` (a list), `{}` (a map keyed by text) or
 * `?` (absent allowed). `json` is text holding JSON the store keeps as JSON; `value` is a JSON
 * value the JavaScript side holds parsed; a `flag` is a
 * boolean JavaScript may leave out for false. A struct is `fields`; a union is `variants` under the
 * discriminant `tag`; an enum is `values`. An operation's `mode` is `store` (a store job, the
 * default), `read` (answered by the core's reads, `crates/kernel/src/reads.rs`, many reads to a
 * call) or `core` (answered beside the core on a native host's loop thread, a transfer's chunks
 * and appends). Every call answers asynchronously: a host whose caller is
 * not the thread that owns the core posts it there and takes the answer back as an event.
 *
 * `core` is the one exchange a host whose thread owns the core makes each turn: its queued inputs
 * (`CoreInput`, each encoded in turn) in, and the effects the core released (`CoreEffect`) out,
 * after the byte that says whether more is owed.
 *
 * `performer` names the effects a native platform performs itself and the inputs that complete
 * them, and `loop` the effects the native host loop performs on its own poll, never handed to a
 * platform: the endpoint's (`crates/host/src/endpoint`). Every host reads effects and writes inputs in this one encoding; the host library's C ABI
 * hands a platform these effects apart from the rest of a turn (`crates/host/src/abi/c`), and React
 * Native's module reads them and writes their completions through the reader and writers generated
 * for it (`packages/platforms/react-native/cpp/ConvexEmbeddedPerformed.hpp`).
 *
 * A watch answers as {@link Online} states, and the scope's workers are judged as {@link Judge} states.
 * The replication session takes its tokens from the provider {@link Holder} names.
 */
export const BINDING_DECLARATION = {
  types: {
    Scalar: {
      tag: "kind",
      variants: {
        null: {},
        undefined: {},
        text: { value: "str" },
        real: { value: "f64" },
        int: { value: "bigint" },
        bool: { value: "bool" },
        commitTs: {},
        // Bytes, an array or an object.
        compound: { value: "value" },
      },
    },
    Bound: {
      tag: "kind",
      variants: {
        eq: { value: "Scalar" },
        range: {
          lower: "Scalar?",
          lowerInclusive: "flag",
          upper: "Scalar?",
          upperInclusive: "flag",
        },
      },
    },
    Order: { values: ["asc", "desc"] },
    ReadSpec: {
      fields: {
        table: "str",
        index: "str?",
        bounds: "Bound[]?",
        order: "Order",
        pageSize: "u32?",
        resumeAfterKey: "Scalar[]?",
      },
    },
    IdState: { values: ["local", "mapped", "deleted"] },
    IdMap: {
      fields: {
        table: "str",
        localId: "str",
        convexId: "str?",
        state: "IdState",
        createdTime: "i64",
        updatedTime: "i64",
      },
    },
    FunctionKind: { values: ["mutation", "action"] },
    ScheduledState: { values: ["pending", "inProgress", "complete", "canceled", "failed"] },
    ScheduledJob: {
      fields: {
        jobId: "str",
        kind: "FunctionKind",
        name: "str",
        args: "value",
        dueTime: "i64",
        state: "ScheduledState",
        createdTime: "i64",
        updatedTime: "i64",
        error: "str?",
      },
    },
    Walk: {
      fields: { created: "bool", order: "Order", time: "i64?", id: "str?", limit: "u32" },
    },
    Page: {
      fields: {
        shape: "u32",
        records: "records",
        next: "Scalar[]?",
      },
    },
    // One read of the core's store. The core answers a call's reads in order, at one state; a
    // read that fails answers \`failed\` and the others still answer.
    Read: {
      tag: "kind",
      variants: {
        // The rows of a table that ids name, one for each id found, in the order given.
        doc: { table: "str", ids: "str[]" },
        names: { shape: "u32" },
        page: { spec: "ReadSpec" },
        file: { storageId: "str" },
        // Up to \`limit\` of the device's uploads past the upload \`after\`, by local storage id.
        uploads: { after: "str?", limit: "u32" },
        counts: {},
        // Whether the store stands where a call needs it, and how many times it has moved.
        stand: { stand: "Stand" },
        // A page of scheduled jobs (\`ctx.db.system\`'s \`_scheduled_functions\`).
        jobs: { walk: "Walk" },
        // The application's functions as its pack describes them: each one's path, kind,
        // visibility, placement and validators.
        functions: {},
      },
    },
    ReadCounts: {
      fields: {
        reads: "i64",
        pages: "i64",
        decoded: "i64",
        operations: "i64",
        steps: "i64",
        hits: "i64",
        misses: "i64",
        rereads: "i64",
      },
    },
    ReadAnswer: {
      tag: "kind",
      variants: {
        page: { page: "Page" },
        names: { names: "str[]" },
        value: { value: "value?" },
        flag: { flag: "bool" },
        file: { file: "FileMetadata?" },
        uploads: { uploads: "PendingUpload[]" },
        counts: { counts: "ReadCounts" },
        stood: { serves: "bool", moves: "u32", identity: "value?" },
        jobs: { jobs: "ScheduledJob[]" },
        failed: { failure: "Failure" },
      },
    },
    ColumnDef: { fields: { name: "str", field: "str?" } },
    IndexDef: { fields: { name: "str", fields: "str[]", columns: "str[]?" } },
    Placement: { values: ["replicated", "device"] },
    MergeFieldDef: {
      tag: "kind",
      variants: {
        text: { field: "str", optional: "flag" },
        rich: { field: "str", optional: "flag" },
        count: { field: "str", optional: "flag" },
        object: { field: "str", optional: "flag", validator: "encoded", shape: "encoded" },
        list: { field: "str", optional: "flag", validator: "encoded", shape: "encoded" },
        tree: { field: "str", optional: "flag", validator: "encoded", shape: "encoded" },
        set: { field: "str", optional: "flag", member: "encoded" },
      },
    },
    // A sealed field: the field naming its audience row, that row's table, and its plaintext's
    // validator as `ValidatorJSON` text (docs/spec/fields/sealed.yaml, Delivered).
    SealedFieldDef: {
      fields: { field: "str", audience: "str", table: "str", validator: "str" },
    },
    // A membership table's `e.readers` field: the field naming its audience row and that row's
    // table (docs/spec/sync/keys.yaml, Added).
    ReadersDef: {
      fields: { field: "str", audience: "str", table: "str", verified: "flag", sealer: "flag" },
    },
    TableDef: {
      fields: {
        name: "str",
        placement: "Placement",
        columns: "ColumnDef[]",
        mergeFields: "MergeFieldDef[]?",
        sealedFields: "SealedFieldDef[]?",
        readers: "ReadersDef?",
        document: "str?",
        indexes: "IndexDef[]",
        searchIndexes: "str[]?",
      },
    },
    Schema: { fields: { hash: "str", tables: "TableDef[]" } },
    IdentityState: { fields: { identityKey: "str", identity: "value?" } },
    FileMetadata: {
      fields: {
        storageId: "str",
        sha256: "str",
        size: "i64",
        contentType: "str?",
        source: "str?",
        createdTime: "i64",
        updatedTime: "i64",
      },
    },
    // What a write names of a file; the store computes its size and digest, and `sha256` is the
    // digest the caller expects, in base64.
    FileStoreInput: {
      fields: {
        storageId: "str",
        contentType: "str?",
        source: "str?",
        sha256: "str?",
        createdTime: "i64",
        updatedTime: "i64",
      },
    },
    // A transfer the host asked for: the operation its bytes move by (\`transfer.chunk\`,
    // \`transfer.append\`), their size when it reads, and the bytes one append or chunk carries;
    // a sealed file's opened bytes also name the content type its envelope holds.
    Transfer: { fields: { op: "u32", size: "i64", chunk: "u32", contentType: "str?" } },
    UploadState: { values: ["unclaimed", "claimed"] },
    PendingUpload: {
      fields: {
        localStorageId: "str",
        sha256: "str",
        size: "i64",
        contentType: "str?",
        state: "UploadState",
        createdTime: "i64",
        updatedTime: "i64",
      },
    },
    RemoteOptions: {
      fields: {
        url: "str",
        convexClientHeader: "str?",
        schemaHash: "str",
        moduleGraphHash: "str",
        contractId: "str",
        // The host's label of this device, sealed to its account (docs/spec/sync/keys.yaml,
        // Labeled): its model or browser and platform, never a host name.
        label: "str",
      },
    },
    Reroot: { fields: { table: "str", id: "str", revId: "str" } },
    // A row a commit changed: its after image when one is known, and the collaborative fields
    // that alone changed when it moved none of its index keys.
    WatchedDoc: {
      fields: { table: "str", id: "str", doc: "value?", fields: "str[]?" },
    },
    // What one commit changed: the tables it changed wholesale, and the rows it changed.
    WatchChange: { fields: { tables: "str[]", rows: "WatchedDoc[]" } },
    // One edit at \`path\` (from the root, in the new answer's positions): set to the next of the
    // publication's \`puts\`, removed, the array window \`[at, at + cut)\` replaced by the next
    // \`put\` of them, or the string window, in UTF-16 units, replaced by \`put\`.
    WatchEdit: {
      tag: "kind",
      variants: {
        set: { path: "name[]" },
        remove: { path: "name[]" },
        splice: { path: "name[]", at: "u32", cut: "u32", put: "u32" },
        text: { path: "name[]", at: "u32", cut: "u32", put: "str" },
      },
    },
    // A failure the core reports: the lexicon code it carries (an application's own error has
    // none), the refusal it names, its words, an application error's \`name\`, the
    // \`ConvexError\` data a handler threw or a rejected write kept (a \`ConvexError\` is data
    // without a code), and the \`path\` of the deployment's query whose refusal it is.
    Failure: {
      fields: {
        code: "str?",
        refusal: "str?",
        message: "str",
        name: "str?",
        data: "value?",
        path: "str?",
      },
    },
    // What a host's effect failed with: the kind of its failure and its words.
    HostFailureKind: { values: ["network", "refused", "cancelled", "provider"] },
    HostFailure: { fields: { kind: "HostFailureKind", message: "str" } },
    // A file of the device pack a development server serves: placed under the name \`file\` from
    // \`url\`.
    PackFile: { fields: { file: "str", url: "str" } },
    QueryRefusal: {
      fields: {
        resultCacheKey: "str",
        message: "str?",
        code: "str?",
        refusal: "str?",
        data: "value?",
      },
    },
    // What a call needs of the store before it runs: nothing; the identity a token provider
    // runs the application as, which it waits for the core to admit; or one partition by its key,
    // which it is refused for \`left\` if the store is not in.
    Stand: {
      tag: "kind",
      variants: {
        any: {},
        provider: { provider: "u32" },
        partition: { key: "str" },
      },
    },
    Cause: { fields: { code: "str?", message: "str" } },
    Outcome: { values: ["applied", "rejected"] },
    Settlement: {
      fields: {
        mutationId: "str",
        functionName: "str",
        outcome: "Outcome",
        code: "str?",
        refusal: "str?",
        cause: "Cause?",
        retainedRevisions: "Reroot[]",
        hostedMs: "f64",
        rows: "u32",
      },
    },
    Backlog: {
      fields: {
        inflight: "u32",
        mutations: "u32",
        refused: "u32",
        scope: "u32",
        settlements: "u32",
        uploads: "u32",
        paused: "Paused?",
      },
    },
    // What the session waits on to sign in (docs/spec/sync/status.yaml, Paused): a token it asked
    // of its holder, or the deployment's answer of whom that token names.
    Paused: { values: ["token", "identity"] },
    LogFunction: { values: ["query", "mutation", "action"] },
    // The console output of one deployment answer, under the function it is printed for.
    Logged: { fields: { function: "LogFunction", path: "str", lines: "str[]" } },
    // What the driver's turns did that a host acts on, in the order they did it.
    TickEvent: {
      tag: "kind",
      variants: {
        result: { key: "str" },
        refusal: { refusal: "QueryRefusal" },
        revision: { reroot: "Reroot" },
        settlement: { settlement: "Settlement" },
        diagnostic: { cause: "Cause" },
        pushError: { cause: "str" },
      },
    },
    // The \`peers\` report (docs/spec/sync/peers.yaml, Observed), each part read from the structure
    // that holds it. A link: its id, whether this end dialed it, and its life's state
    // (\`endpoint::peer::State\`). A member: its key, author index and home relay, how many of the
    // book's addresses of it are IPv4 and IPv6 (never the addresses), and its link. A route: the
    // link an author's frames come over, \`leaving\` while its \`left\` is not yet in, the
    // counter of its last frame held and the greatest a head or \`hello\` named; a room author's
    // also names its room, the audience row's id, and its member, the author's account and device
    // places, its link the one it takes the author from (docs/spec/sync/peers.yaml, Room). A removal: a
    // membership delete pending at this device, its audience row, the room account it removes and
    // how many of the room's member devices' frames show they hold it. The frames: the link
    // machine's counts, the frames waiting on a barrier, and this member's records held back from
    // the deployment. A room: its audience row's id and each member account but this device's
    // alone, by the user its verified log roots: the turns this end holds and has heard of its
    // other devices, summed, and the user whose device it takes them from, none while no link
    // carries them.
    PeersLink: { fields: { link: "u32", key: "bytes", dialed: "bool", state: "str" } },
    PeersMember: {
      fields: {
        key: "bytes",
        index: "u32",
        relay: "str?",
        v4: "u32",
        v6: "u32",
        link: "PeersLink?",
      },
    },
    PeersPlace: { fields: { account: "u32", device: "u32" } },
    PeersRoute: {
      fields: {
        author: "u32",
        link: "u32?",
        leaving: "bool",
        held: "i64",
        heard: "i64",
        room: "str?",
        member: "PeersPlace?",
      },
    },
    PeersRemoval: { fields: { table: "str", row: "str", account: "u32", holders: "u32" } },
    PeersUser: { fields: { user: "str", held: "i64", heard: "i64", via: "str?" } },
    // A device a room's \`peers\` report names: the user its verified account log roots and its key.
    PeersDevice: { fields: { user: "str", device: "str" } },
    PeersRoom: {
      fields: {
        audience: "str",
        members: "PeersUser[]",
        deepest: "PeersDevice?",
        convicted: "PeersDevice[]",
      },
    },
    PeersFrames: {
      fields: {
        frames: "i64",
        frameBytes: "i64",
        duplicates: "i64",
        coalesced: "i64",
        carried: "i64",
        carriedBytes: "i64",
        verdicts: "i64",
        unheld: "i64",
        pending: "i64",
        refused: "i64",
        forged: "i64",
        exiled: "i64",
        strangers: "i64",
        tips: "i64",
        keys: "i64",
        waiting: "u32",
        held: "u32",
      },
    },
    // Where the session and the endpoint stand: \`open\` while a handle is, the endpoint's state
    // and this device's key, author index and home relay, the relay's state (\`relayed\` once its
    // handshake completed, \`down\` the reason it last went down, none since), the members wanted,
    // the links to no member, the routes and the frames, none while no session runs, the
    // removals pending in the device's rooms, and its rooms' members.
    PeersReport: {
      fields: {
        open: "bool",
        endpoint: "bool",
        key: "bytes?",
        index: "u32?",
        relay: "str?",
        relayed: "bool",
        down: "str?",
        links: "u32",
        refused: "str?",
        members: "PeersMember[]",
        strangers: "PeersLink[]",
        routes: "PeersRoute[]",
        frames: "PeersFrames?",
        removals: "PeersRemoval[]",
        rooms: "PeersRoom[]",
      },
    },
    // The \`keys\` report (docs/spec/sync/keys.yaml, Observed), never a code: the device's state
    // (\`keyless\`, \`loading\`, \`pending\`, \`locked\` or \`unlocked\`), its account's devices,
    // each keyring held (an account's, \`principal\` its user, or an audience's, \`table\` and
    // \`principal\` its row), and the sealed reads waiting on an answer and refused since the store
    // opened.
    KeysDevice: { fields: { key: "bytes", label: "str", current: "bool" } },
    KeysRing: {
      fields: {
        principal: "str",
        table: "str?",
        length: "u32",
        tip: "bytes?",
        generations: "u32",
        members: "u32",
        sealers: "u32",
        senders: "u32",
        split: "bool",
        newest: "bool",
      },
    },
    KeysReport: {
      fields: {
        state: "str",
        devices: "KeysDevice[]",
        keyrings: "KeysRing[]",
        waiting: "u32",
        withheld: "u32",
        forged: "i64",
        shape: "i64",
        pending: "i64",
      },
    },
    // docs/spec/sync/status.yaml, Emitted
    SpanValue: {
      tag: "kind",
      variants: {
        text: { value: "str" },
        number: { value: "f64" },
        flag: { value: "bool" },
        texts: { value: "str[]" },
      },
    },
    SpanAttribute: { fields: { key: "str", value: "SpanValue" } },
    SpanEvent: { fields: { name: "str", at: "f64", attributes: "SpanAttribute[]" } },
    // docs/spec/sync/status.yaml, Phase
    SpanPhase: {
      tag: "kind",
      variants: {
        open: {},
        closed: { end: "f64", events: "SpanEvent[]" },
        failed: { end: "f64", events: "SpanEvent[]", error: "str" },
      },
    },
    Span: {
      fields: {
        id: "u32",
        parent: "u32?",
        name: "str",
        start: "f64",
        attributes: "SpanAttribute[]",
        phase: "SpanPhase",
      },
    },
    // What one replication turn did, for the host's trace: its events in order, its counters,
    // and what it left pending.
    Tick: {
      fields: {
        tables: "str[]",
        rowsChanged: "u32",
        events: "TickEvent[]",
        rowsApplied: "u32",
        pullAttempted: "u32",
        pullChangesApplied: "u32",
        pullSnapshots: "u32",
        pullDiagnostics: "u32",
        pushAccepted: "u32",
        pushAttempted: "u32",
        pushRebases: "u32",
        pushFailed: "u32",
        pushed: "u32",
        received: "u32",
        sent: "u32",
        storeJobs: "u32",
        pushHostedMsMax: "f64",
        stale: "u32",
        pending: "Backlog?",
      },
    },
    // Where replication stands, as the core alone derives it: \`starting\` until the session first
    // reaches the deployment, \`online\` while its socket is open and the deployment accepted its
    // identity, \`offline\` while the network is down or the deployment out of reach, \`error\`
    // while a failure the session cannot retry past holds it (\`failure\` says which), and
    // \`closed\` once the host stopped it.
    ReplicationPhase: { values: ["unopened", "online", "offline", "error", "closed"] },
    // The \`status\` effect: the phase, whether anything is queued, in flight or owed, the failure
    // an \`error\` holds, the failure replication ended by until the event that clears it
    // (\`ended\`, its code the connection state's), and Convex's own \`ConnectionState\` facts
    // (\`BaseConvexClient.connectionState\`), the wall instant of the oldest request included.
    Status: {
      fields: {
        phase: "ReplicationPhase",
        queued: "bool",
        failure: "Failure?",
        isWebSocketConnected: "bool",
        hasInflightRequests: "bool",
        timeOfOldestInflightRequest: "f64?",
        hasEverConnected: "bool",
        connectionCount: "u32",
        connectionRetries: "u32",
        inflightMutations: "u32",
        inflightActions: "u32",
        mismatched: "bool",
        ended: "Failure?",
      },
    },
    // A call's `id` is what `remote.answer` names.
    // The host reads the bytes it POSTs a chunk at a time, `transfer.chunk` of the effect's `op`.
    Upload: {
      fields: { size: "i64", contentType: "str?", uploadUrl: "str" },
    },
    UploadReply: { fields: { status: "u32", body: "str" } },
    // What the host hands the core on its thread (\`Core::exchange\`): its calls, each answered
    // by a \`settle\` effect under its \`call\`; the completions of the effects
    // it performed, each by the id the effect named, a failure as its \`HostFailure\`; and the events it
    // observes.
    CallKind: { values: ["query", "mutation", "action"] },
    Replay: { fields: { mutationId: "str", owner: "str", carried: "flag" } },
    // What a request replays as when a worker carries it to a new term: \`safe\` changes nothing
    // a second run would not (a query, a flush, an identity read), a \`mutation\` replays under
    // its id, \`unsafe\` has effects nothing fences, and the rest are the worker's own: its
    // \`reset\`, a \`watch\` it holds open, and the token source it \`install\`ed.
    Replays: { values: ["safe", "mutation", "unsafe", "reset", "watch", "install"] },
    // A request a worker carries to the term it attaches to, unsettled: \`sent\` when it reached
    // a term before this one (a source the core took), \`fresh\` an install the application
    // set now, and \`owner\` the client whose receipt answers it, the attaching worker's own.
    Carried: {
      fields: { kind: "Replays", sent: "bool", mutationId: "str?", fresh: "flag", owner: "str" },
    },
    // What the term does with each carried request, in order: \`run\` it, run it under its
    // \`receipt\`, answer it \`done\` (a reset the term's own reset answered), settle it
    // \`indeterminate\`, or set the source \`fresh\` or \`carried\`.
    Fate: { values: ["run", "receipt", "done", "indeterminate", "fresh", "carried"] },
    // A call of a function of the application's pack: the arguments' value encoding, what the
    // store must stand as, and what the call is beside that (a replay, a job). The core decides
    // where it runs and mints a replicated mutation's push id as it takes the call.
    // \`internal\` names the runtime's own calls, which may name an internal function.
    // \`landed\`: the landing of the last \`landed\` effect the calling client applied, which a
    // write of an argument is diffed from (docs/spec/fields/base.yaml, Device); none for a call
    // no client's answers lead to.
    CallRequest: {
      fields: {
        kind: "CallKind",
        name: "str",
        args: "bytes",
        stand: "Stand",
        internal: "flag",
        replay: "Replay?",
        job: "str?",
        landed: "i64?",
      },
    },
    Header: { fields: { name: "str", value: "str" } },
    FetchRequest: {
      fields: { url: "str", method: "str", headers: "Header[]", body: "bytes?" },
    },
    FetchReply: {
      fields: { status: "u32", statusText: "str", headers: "Header[]", body: "bytes", url: "str" },
    },
    CoreInput: {
      tag: "kind",
      variants: {
        // Replication. \`start\` asks the core to replicate with the deployment \`options\` name, and is
        // answered once it took them: the core starts its client, reads the identity the
        // deployment accepts, pulls, restarts after a failure on its reconnect clock, and starts
        // again under options that differ and after the store moved partition. The session takes
        // its tokens from the provider the core arbitrates (\`holder\`), and the core holds every
        // start while the store holds an identity and no provider holds the session. \`stop\` ends
        // replication, answered once the client has ended.
        start: { call: "u32", options: "RemoteOptions" },
        stop: { call: "u32" },
        // The store's own calls. \`flush\` is answered once every commit before it is synced, one
        // sync for every flush and fence of a drained queue; \`fence\` writes the next fence of
        // the store's leader, the worker \`leader\`, past \`floor\`, which opens its term; \`reset\` deletes the active partition's data; \`close\` stops the
        // client, fences the log, folds toward its end in bounded steps and finishes the merges
        // under way, and is answered once the store has closed.
        flush: { call: "u32" },
        fence: { call: "u32", floor: "str?", leader: "str" },
        reset: { call: "u32" },
        close: { call: "u32" },
        // A watched query opens and closes. The core runs it, again when a commit or a remote
        // turn reaches what it read, and answers it with \`publish\`: while the store replicates
        // and its deployment is reachable, a watch that reads the deployment's copy (\`hosted\`)
        // answers once that copy has landed and loads until then; offline it answers from the
        // store. The core keeps the hosted subscriptions the watches form,
        // where each pinned its paginated reads, and the retained results it answers from.
        // \`watch\` names one subscriber, which the core files under the one watch of its
        // provider and request however many subscribe; that watch reads the deployment's copy
        // while any of its subscribers is \`hosted\`, and closes with its last \`unwatch\`. The
        // call of a commit is answered once every watch it changed has published, never before.
        // \`unheld\`: a subscriber could not land a publication's edits, so the core hands it its
        // watch's last answer whole.
        watch: { watch: "u32", provider: "u32", request: "CallRequest", hosted: "bool" },
        unwatch: { watch: "u32" },
        unheld: { watch: "u32" },
        // docs/spec/queries/watches.yaml, Urls
        shown: { watch: "u32", owed: "u32" },
        // A change the host made to the store itself (the devtools' rows, a file an upload
        // stored, a remote turn's rows): the watches it reaches run again, and its call is
        // answered once every one of them has published.
        commit: { call: "u32", change: "WatchChange" },
        // The application's calls. A \`call\` waits for the store to stand where its \`stand\` says
        // and, if \`exclusive\`, for the one exclusive call before it; it is answered \`granted\`
        // with the store's moves so far and the identity it stands in, and the host runs it and
        // ends it with \`done\`. A \`call\` after a \`close\` is refused. \`abandon\`: its caller is
        // gone, so a shared call not yet granted never runs; an exclusive one runs, for a write is
        // never lost.
        call: { call: "u32", request: "CallRequest" },
        abandon: { call: "u32" },
        // The application's installed pack, which the core runs every handler from: \`root\` is its
        // manifest, a path natively and the OPFS file's name in a browser, beside the sections it
        // names. The manifest's hashes are the ones its calls' pushes name. \`files\`, from a
        // development server, are placed beside \`root\` first: the manifest first, verified
        // before any section is fetched, and sealed last, each file it does not hold yet streamed
        // by a \`download\` effect and verified against its digest name. \`key\` is the Ed25519
        // public key, in hexadecimal, the application's build wrote into its code: the manifest
        // is verified under it, refused \`EMBEDDED_DEFINITION\` unsigned, another key's or
        // changed, before the store is set up or any of the pack runs; an application built
        // without one names none. The store is set up for the schema the pack holds first,
        // migrating it in bounded units when that schema changed, and the install is answered
        // once the store stands on it. \`icu\`, on Node and Bun, is the package's own ICU data
        // file, mapped as the pack's \`icu\` section in place of a copy beside the manifest, so
        // every application shares the one copy. \`cache\`, on iOS and Android natively, is the
        // absolute path of the store's own cache directory, in which the core writes the file a
        // handler's \`getUrl\` names and answers its \`file://\` URL; a host with object URLs, or
        // one whose module mints them, names none and the core answers a URL the host swaps.
        install: {
          call: "u32",
          root: "str",
          files: "PackFile[]",
          icu: "str?",
          key: "str?",
          cache: "str?",
        },
        // What the host's fetch answered for the action effect \`op\`.
        fetched: { op: "u32", reply: "FetchReply?", failure: "HostFailure?" },
        // The token providers: one per client of the store (a page, or the host's one client).
        // \`arrive\`: a client arrives, answered \`provider\` with the number the core gives it,
        // which its calls and watches are made as; until its first \`auth\` they run as the
        // identity the store holds. \`hosted\`: it replicates, so a deployment can accept an
        // identity the store does not yet hold. \`auth\`: the application set its token source
        // (Convex's \`setAuth\`, or \`clearAuth\` when it has no \`source\`), answered once taken:
        // the core reads its token, admits the identity it names, and reports \`identity\`.
        // \`fresh\`: the application set it now, or the page held the replication session before
        // its leader or worker was replaced; a source carried to a new leader otherwise is not.
        // \`retire\`: the client is gone, and what waited on it is left; once no client that
        // replicates is left, replication stops.
        arrive: { call: "u32", hosted: "bool" },
        attach: {
          call: "u32",
          worker: "str",
          client: "str",
          hosted: "bool",
          carries: "flag",
          held: "flag",
          reset: "flag",
          carried: "Carried[]",
        },
        ack: { client: "str", mutationIds: "str[]" },
        keep: { client: "str", mutationIds: "str[]" },
        gone: { worker: "str" },
        ended: { client: "str" },
        heard: { fence: "str", leader: "str" },
        auth: { call: "u32", provider: "u32", source: "bool", fresh: "bool" },
        retire: { provider: "u32" },
        // The scheduler. \`jobs\`: the host runs scheduled jobs, of the device's own functions
        // alone with \`local\`, which a store that replicates sets (its watches then read the
        // deployment's copy); the core leases the next due job in the partition it stands in and
        // hands it out as a \`job\` effect, one at a time. \`scheduled\`: a commit the host made
        // wrote or canceled jobs. \`schedule\`: a job written or canceled under the exclusive call
        // that held the partition, answered \`done\` or \`canceled\`. \`finished\`: the job handed
        // out ran to its end.
        jobs: { local: "bool" },
        // The application's files. \`stage\` opens a stage the host appends to by the transfer it
        // answers, first spending the token \`url\` it names, which a handler minted in the
        // partition the store stands in; \`write\` publishes the stage as the file \`input\` names
        // and ends its transfer; \`open\` answers a transfer to read the bytes of the file
        // \`storageId\` names, a sealed file's opened, none when the store holds none; \`release\`
        // lets go of a transfer (a stage not written is dropped).
        stage: { call: "u32", url: "str?" },
        write: { call: "u32", op: "u32", input: "FileStoreInput" },
        open: { call: "u32", storageId: "str" },
        release: { op: "u32" },
        connected: { socket: "u32", failure: "HostFailure?" },
        frame: { socket: "u32", text: "text" },
        // \`code\` and \`reason\` are the deployment's close frame's; with no \`code\` the socket
        // failed on the device, \`reason\` saying how.
        closed: { socket: "u32", reason: "str", code: "u32?" },
        token: { op: "u32", token: "str?", failure: "HostFailure?" },
        uploaded: { op: "u32", reply: "UploadReply?", failure: "HostFailure?" },
        downloaded: { op: "u32", status: "u32?", failure: "HostFailure?" },
        network: { online: "bool" },
        // The local network's DNS-SD, as the host's resolver reports it (docs/spec/sync/peers.yaml,
        // Book): \`found\`, a resolve of the peer \`key\` (its 32 bytes) at \`addresses\`, each 16
        // bytes of IPv6 (an IPv4 address mapped) and a big-endian port, none being its removal;
        // \`browsed\`, a browse started, so every local address the book holds is from before it.
        found: { key: "bytes", addresses: "bytes" },
        browsed: {},
        // The host's endpoint opened, homed at \`relay\` when it has one, or closed (docs/spec/sync/peers.yaml,
        // Members): while it is open the core wants the directory members of the partition the
        // store stands in, less itself, and each open is answered with \`browse\`.
        endpoint: { open: "bool", relay: "str?" },
        // A session (docs/spec/sync/peers.yaml, Members): \`session\` opens one handle, or closes
        // one, answered once the store's session stands as the handles left say: the first open
        // opens it, so every later write of this device is framed, and the last close closes it,
        // dropping every foreign cell (Closed). The endpoint's links: \`dialed\`, the dial of
        // \`key\` the \`dial\` effect asked made \`link\`, none when it cannot be dialed;
        // \`linked\`, the link's handshake completed with \`key\` proven; \`received\`, bytes of
        // its stream \`channel\`, in order, 0 the principal stream; \`writable\`, that stream takes
        // bytes again; \`channeled\`, a room's stream \`channel\` on the link, \`opened\` when the
        // \`channel\` effect asked it and none when the far end opened it (docs/spec/sync/peers.yaml,
        // Room), none at all when the link took no more; \`unlinked\`, it ended, \`ended\` the
        // endpoint's name for why (a refusal's its reason, docs/spec/sync/peers.yaml, Gated).
        session: { call: "u32", open: "bool" },
        dialed: { key: "bytes", link: "u32?" },
        linked: { link: "u32", key: "bytes", dialed: "bool" },
        received: { link: "u32", channel: "u32", bytes: "bytes" },
        writable: { link: "u32", channel: "u32" },
        channeled: { link: "u32", channel: "u32?", opened: "bool" },
        unlinked: { link: "u32", ended: "str" },
        // The host's secret slots (docs/spec/sync/keys.yaml, Slot): `slotted`, what the slot the
        // `slot` effect `op` named holds, none for an empty slot; `filled`, the `fill` effect
        // `op` wrote it; `emptied`, the `empty` effect `op` removed it; `marked`, `mark`'s.
        slotted: { op: "u32", secret: "bytes?", failure: "HostFailure?" },
        filled: { op: "u32", failure: "HostFailure?" },
        emptied: { op: "u32", failure: "HostFailure?" },
        marked: { op: "u32", failure: "HostFailure?" },
        // The host observes the \`peers\` and \`keys\` reports and the spans, each while a reader is
        // subscribed: the core walks and sends one only while it is observed.
        observe: { peers: "bool", keys: "bool", spans: "bool" },
        // The endpoint's relay: its handshake completed, or, with \`down\`, the link to it went
        // down for that reason (\`endpoint::Down\`).
        relay: { down: "str?" },
        // The page of \`provider\` was shown or hidden (\`visibilitychange\`): a visible page's
        // provider holds the replication session before any hidden one's
        // (docs/spec/sync/auth/claims.yaml, Shown). A client no host tells of is visible.
        visibility: { provider: "u32", visible: "bool" },
      },
    },
    CoreAnswer: {
      tag: "kind",
      variants: {
        done: {},
        fenced: { fence: "str" },
        canceled: { canceled: "bool" },
        // A call's answer: the value's encoding it returned, what its handler threw as the
        // failure the store records, or the settlement of a replay that was never applied.
        committed: { at: "i64" },
        returned: { value: "bytes" },
        threw: { failure: "Failure" },
        // A call that needs one partition found the store in another.
        left: {},
        // The number the core gave a client that arrived.
        provider: { provider: "u32" },
        // A worker attached: its provider, and the fate of each request it carried, in order.
        attached: { provider: "u32", fates: "Fate[]" },
        transfer: { transfer: "Transfer?" },
        written: { file: "FileMetadata" },
        failed: { failure: "Failure" },
      },
    },
    // What the core asks of its host, in order: an answer to one of its calls, or an effect for a
    // performer, each naming the id its completion carries.
    CoreEffect: {
      tag: "kind",
      variants: {
        settle: { call: "u32", answer: "CoreAnswer" },
        connect: { socket: "u32", url: "str", convexClientHeader: "str" },
        send: { socket: "u32", message: "str" },
        // The client took the oldest frame the host gave for \`socket\`, on the credit it grants:
        // a host that can hold that socket back reads its next only then.
        taken: { socket: "u32" },
        close: { socket: "u32" },
        auth: { op: "u32", provider: "u32", forceRefreshToken: "bool" },
        upload: { op: "u32", upload: "Upload" },
        // The host appends the response body by \`transfer.append\` of \`op\`, in appends of any
        // size; \`chunk\` is the store's unit, the buffer that fills without a copy.
        download: { op: "u32", url: "str", chunk: "u32" },
        // The core abandoned the download \`op\`: the host stops it and still answers \`downloaded\`.
        cancel: { op: "u32" },
        // The identity a token provider's \`onChange\` reports: \`authenticated\` when it names an
        // identity, once per source the application set.
        identity: { provider: "u32", authenticated: "bool" },
        // The provider the replication session takes its tokens from now, none while no client
        // that replicates has set one.
        holder: { provider: "u32?" },
        attend: { client: "str" },
        // A newer term, or a second leader of this one, superseded the term: the host fails it.
        deposed: { failure: "Failure" },
        // The store moved to the identity partition \`key\`: what the runtime scopes to it is read
        // again.
        moved: { key: "str" },
        // The core's own work failed in the span \`span\`: the host traces it with \`error\`.
        trace: { span: "str", error: "str" },
        // docs/spec/sync/status.yaml, Emitted
        span: { span: "Span" },
        // Every answer released after it until the next stands at the store's landing \`at\`:
        // released only where no watch owes a run, so a client that applied them holds each of its
        // answers as its query reads at \`at\` (docs/spec/queries/watches.yaml, Landed).
        landed: { at: "i64" },
        // The answer of the watch \`watch\` at the commit sequence \`at\`, encoded once for the
        // \`subscribers\` it reaches: what its query returned or threw, or, with neither, loading;
        // or \`edits\` from the value each holds, \`puts\` the encoded array of what they put.
        publish: {
          watch: "u32",
          subscribers: "u32[]",
          at: "i64",
          answer: "CoreAnswer?",
          edits: "WatchEdit[]?",
          puts: "bytes?",
          // docs/spec/queries/watches.yaml, Urls
          owed: "u32?",
        },
        // docs/spec/queries/watches.yaml, Urls
        urls: { held: "str[]", released: "str[]" },
        // An action awaits the host's fetch; its answer is \`fetched\` of \`op\`.
        fetch: { op: "u32", request: "FetchRequest" },
        // The console output of a deployment answer, for the client of \`provider\` that made the
        // call it answers; a call that named none reaches no client.
        log: { provider: "u32?", logged: "Logged" },
        // What a replication turn did, for the host's trace.
        tick: { tick: "Tick" },
        // Where replication stands, each time it moves.
        status: { status: "Status" },
        // A bounded unit of the store's migration to the installed pack's schema ran: \`phase\`
        // names it and \`records\` counts what it moved, for the host's trace.
        migrated: { phase: "str", records: "u32" },
        // The core ended by a failure no restart outlives: a deployment this build cannot speak
        // to, which ends replication until the next \`start\`, or a store it could not reopen.
        ended: { failure: "Failure" },
        // The turn took \`writes\` mutation calls the host gave, told after its answers by the
        // native host loop, whose application lands a turn's answers on a thread of its own
        // (docs/spec/queries/watches.yaml, Taken).
        took: { writes: "u32" },
        // The wanted set moved, or the endpoint opened (every key added): the host's running
        // DNS-SD browse wants each key of \`add\` and holds nothing more of each key of \`drop\`
        // (each 32 bytes in turn), asking for the addresses of the added keys alone; the browse
        // starts over only on the host's own events (docs/spec/sync/peers.yaml, Book).
        browse: { add: "bytes", drop: "bytes" },
        // The host's secret slots, each `name`d (docs/spec/sync/keys.yaml, Slot, Recovery): `slot`
        // reads one, answered `slotted`; `fill` writes the 32-byte secret `secret` to a slot that
        // held none, answered `filled`, released last in its turn, whose reply its host wipes once
        // read; `empty` removes one, answered `emptied`, an absent slot empty already; `synced`,
        // a `recovery` slot, which a host with an end-to-end encrypted credential sync keeps
        // there, every other slot on this device alone; `keyed`, the Ed25519 public `key` of the
        // partition the store stands in once it holds it, none while it holds none.
        slot: { op: "u32", name: "str", synced: "bool", count: "u32?" },
        fill: { op: "u32", name: "str", secret: "bytes", synced: "bool", count: "u32?" },
        empty: { op: "u32", name: "str", synced: "bool" },
        mark: { op: "u32", name: "str", count: "u32" },
        keyed: { key: "bytes?" },
        // The link `<url>#<text>` an invite this device minted owes its share once the log
        // orders it (docs/spec/sync/keys.yaml, Invited): the platform's share sheet, or, with none,
        // the host's own event; answered nothing. `token` is the one its `keys.invite` call
        // answers, so only the client that made that call presents it.
        share: { link: "str", token: "str" },
        // A session's endpoint and links (docs/spec/sync/peers.yaml, Members, Dialed, Link):
        // \`listen\` opens the host's endpoint under the key \`keyed\` named, speaking wire contract
        // \`contract\` and schema \`schema\` (Gated), and \`unlisten\` closes it, each answered with
        // the \`endpoint\` input; \`dial\` dials \`key\` at \`addresses\`
        // (\`found\`'s encoding) and through this endpoint's relay when \`relay\`, answered
        // \`dialed\`; \`transmit\` writes \`bytes\` to the link's stream \`channel\`, 0 the principal
        // one; \`channel\` opens a room's stream on the link, answered \`channeled\`; \`unlink\` closes the link,
        // with the \`EMBEDDED_PEER_REFUSED\` reason \`refusal\` as its close code when it names one;
        // \`shared\`, where the session stands for its handles, each time it moves.
        listen: { contract: "str", schema: "str", relay: "str?" },
        unlisten: {},
        dial: { key: "bytes", addresses: "bytes", relay: "bool" },
        transmit: { link: "u32", channel: "u32", bytes: "bytes" },
        channel: { link: "u32" },
        unlink: { link: "u32", refusal: "str?" },
        shared: { open: "bool", links: "u32", refused: "str?" },
        // Told by the native host loop, never the core, where the endpoint it opened holds no
        // DNS-SD of its own (Android): the platform advertises \`key\` at the endpoint's UDP
        // \`port\` and browses, reporting \`found\` and \`browsed\` (docs/spec/sync/peers.yaml,
        // Advertised); the loop then hands it each \`browse\` it performed and the \`unlisten\`
        // that ends both.
        advertise: { key: "bytes", port: "u32" },
        // The observed reports, each sent whole when it moved and only while \`observe\` asks it.
        peers: { report: "PeersReport" },
        keys: { report: "KeysReport" },
      },
    },
  },
  // \`pack\`: the store's schema, as the packer writes it into a pack (\`app/schema\`) and the core
  // reads it back to set the store up when the pack is installed.
  core: { input: "CoreInput", effect: "CoreEffect", pack: "Schema" },
  performer: {
    effects: [
      "connect",
      "send",
      "close",
      "upload",
      "download",
      "cancel",
      "fetch",
      "slot",
      "fill",
      "empty",
      "mark",
    ],
    completions: [
      "connected",
      "closed",
      "uploaded",
      "downloaded",
      "fetched",
      "slotted",
      "filled",
      "emptied",
      "marked",
    ],
    loop: ["listen", "unlisten", "dial", "transmit", "channel", "unlink", "browse"],
  },
  operations: {
    "identity.read": { returns: "IdentityState" },
    read: { mode: "read", args: { reads: "Read[]" }, returns: "ReadAnswer[]" },
    "id.read": { args: { table: "str", localId: "str" }, returns: "IdMap?" },
    "id.pending": { args: { table: "str", localId: "str" }, returns: "bool" },
    "id.list": { args: { table: "str", after: "str?", limit: "u32" }, returns: "IdMap[]" },
    // Where the book last found the peer \`key\`, in \`found\`'s encoding: what a dial by key reads.
    "book.read": { mode: "core", args: { key: "bytes" }, returns: "bytes" },
    // A transfer reads and writes by its operation, which names the content a POST sends or a host
    // reads and the stage a download or a host's write appends to while the operation is
    // outstanding.
    "transfer.chunk": { mode: "core", args: { op: "u32", index: "u32" }, returns: "bytes?" },
    "transfer.append": { mode: "core", args: { op: "u32", piece: "bytes" } },
  },
} as const;
