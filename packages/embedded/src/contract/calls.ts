import type {
  Table,
  Types,
  Exchange,
  Performed,
  Governed,
} from "../../../../docs/spec/runtime/calls.yaml";
import type { Online } from "../../../../docs/spec/queries/watches.yaml";
import type { Judge } from "../../../../docs/spec/runtime/tabs.yaml";
import type { Holder } from "../../../../docs/spec/sync/auth/claims.yaml";
/** {@link Table}, {@link Types}, {@link Exchange}, {@link Performed}, {@link Governed}, {@link Online}, {@link Judge}, {@link Holder} */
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
    // docs/spec/runtime/calls.yaml, Reads; docs/engineering/lexicon.yaml, Storage
    Read: {
      tag: "kind",
      variants: {
        page: { spec: "ReadSpec" },
        file: { storageId: "str" },
        // docs/spec/runtime/calls.yaml, Reads
        uploads: { after: "str?", limit: "u32" },
        counts: {},
        // docs/spec/runtime/calls.yaml, Reads
        stand: { stand: "Stand" },
        // docs/spec/runtime/calls.yaml, Reads
        jobs: { walk: "Walk" },
        // docs/spec/runtime/calls.yaml, Reads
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
        // docs/spec/runtime/calls.yaml, Reads
        page: { docs: "encoded", next: "Scalar[]?" },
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
    IndexDef: { fields: { name: "str", fields: "str[]" } },
    // docs/spec/search/vector.yaml, Defined
    VectorIndexDef: {
      fields: { name: "str", field: "str", dimensions: "u32", filters: "str[]", staged: "flag" },
    },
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
    // docs/spec/runtime/calls.yaml, Audiences
    SealedFieldDef: {
      fields: { field: "str", audience: "str", table: "str", validator: "str" },
    },
    // docs/spec/runtime/calls.yaml, Audiences
    ReadersDef: {
      fields: { field: "str", audience: "str", table: "str", verified: "flag", sealer: "flag" },
    },
    // docs/spec/runtime/calls.yaml, Audiences
    AudienceDef: { fields: { field: "str", table: "str" } },
    // docs/spec/fields/sealed.yaml, Audience
    KeyedDef: { fields: { field: "str", keyed: "value" } },
    TableDef: {
      fields: {
        name: "str",
        placement: "Placement",
        mergeFields: "MergeFieldDef[]?",
        sealedFields: "SealedFieldDef[]?",
        readers: "ReadersDef?",
        keyed: "KeyedDef?",
        audience: "AudienceDef?",
        // docs/spec/mutations/revisions.yaml, Scope
        scope: "str?",
        document: "str?",
        indexes: "IndexDef[]",
        searchIndexes: "str[]?",
        vectorIndexes: "VectorIndexDef[]?",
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
        createdTime: "i64?",
        updatedTime: "i64",
      },
    },
    // docs/spec/runtime/calls.yaml, Transfer
    FileStoreInput: {
      fields: {
        storageId: "str",
        contentType: "str?",
        sha256: "str?",
        createdTime: "i64",
        updatedTime: "i64",
      },
    },
    // docs/spec/runtime/calls.yaml, Transfer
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
        // docs/spec/sync/auth/switch.yaml, Refetch
        authRefreshTokenLeewaySeconds: "f64?",
        schemaHash: "str",
        moduleGraphHash: "str",
        contractId: "str",
        // docs/spec/runtime/calls.yaml, Label
        label: "str",
      },
    },
    Reroot: { fields: { table: "str", id: "str", revId: "str" } },
    // docs/spec/runtime/calls.yaml, Changed
    WatchedDoc: {
      fields: { table: "str", id: "str", doc: "value?", fields: "str[]?" },
    },
    // docs/spec/runtime/calls.yaml, Changed
    WatchChange: { fields: { tables: "str[]", rows: "WatchedDoc[]" } },
    // docs/spec/runtime/calls.yaml, Edits
    WatchEdit: {
      tag: "kind",
      variants: {
        set: { path: "name[]" },
        remove: { path: "name[]" },
        splice: { path: "name[]", at: "u32", cut: "u32", put: "u32" },
        text: { path: "name[]", at: "u32", cut: "u32", put: "str" },
      },
    },
    // docs/spec/runtime/calls.yaml, Failure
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
    // docs/spec/runtime/calls.yaml, HostFailure
    HostFailureKind: { values: ["network", "refused", "cancelled", "provider"] },
    HostFailure: { fields: { kind: "HostFailureKind", message: "str" } },
    // docs/spec/runtime/calls.yaml, Install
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
    // docs/spec/runtime/calls.yaml, Stand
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
    // docs/spec/runtime/calls.yaml, Paused
    Paused: { values: ["token", "identity"] },
    LogFunction: { values: ["query", "mutation", "action"] },
    // docs/spec/runtime/calls.yaml, Logged
    Logged: { fields: { function: "LogFunction", path: "str", lines: "str[]" } },
    // docs/spec/runtime/calls.yaml, Ticks
    TickEvent: {
      tag: "kind",
      variants: {
        result: { key: "str" },
        refusal: { refusal: "QueryRefusal" },
        revision: { reroot: "Reroot", cause: "str" },
        settlement: { settlement: "Settlement" },
        diagnostic: { cause: "Cause" },
        pushError: { cause: "str" },
      },
    },
    // docs/spec/runtime/calls.yaml, Peers
    PeersLink: { fields: { link: "u32", key: "bytes", dialed: "bool", state: "str" } },
    PeersMember: {
      fields: {
        key: "bytes",
        relay: "str?",
        v4: "u32",
        v6: "u32",
        link: "PeersLink?",
      },
    },
    PeersPlace: { fields: { account: "u32", device: "u32" } },
    PeersRoute: {
      fields: {
        link: "u32?",
        held: "i64",
        heard: "i64",
        room: "str",
        member: "PeersPlace",
      },
    },
    PeersRemoval: { fields: { table: "str", row: "str", account: "u32", holders: "u32" } },
    PeersUser: { fields: { user: "str", held: "i64", heard: "i64", via: "str?" } },
    // docs/spec/runtime/calls.yaml, Peers
    PeersDevice: { fields: { user: "str", device: "str" } },
    PeersRoom: {
      fields: {
        audience: "str",
        members: "PeersUser[]",
        deepest: "PeersDevice?",
        convicted: "PeersDevice[]",
      },
    },
    // docs/spec/runtime/calls.yaml, Peers
    PeersHead: {
      fields: {
        endpoint: "bool",
        key: "bytes?",
        relay: "str?",
        relayed: "bool",
        down: "str?",
        links: "u32",
        refused: "str?",
        members: "PeersMember[]",
        strangers: "PeersLink[]",
      },
    },
    PeersScope: { fields: { table: "str?", row: "str" } },
    PeersPart: {
      fields: {
        scope: "PeersScope",
        routes: "PeersRoute[]",
        removals: "PeersRemoval[]",
        room: "PeersRoom?",
      },
    },
    // docs/spec/runtime/calls.yaml, Peers
    PeersReport: {
      tag: "kind",
      variants: {
        whole: { head: "PeersHead", parts: "PeersPart[]" },
        moved: { head: "PeersHead?", parts: "PeersPart[]", left: "PeersScope[]" },
      },
    },
    // docs/spec/runtime/calls.yaml, Keys
    KeysState: {
      tag: "kind",
      variants: {
        keyless: {},
        loading: {},
        pending: {},
        refused: { code: "str", refusal: "str?" },
        locked: {},
        unlocked: {},
      },
    },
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
        state: "KeysState",
        devices: "KeysDevice[]",
        keyrings: "KeysRing[]",
        waiting: "u32",
        withheld: "u32",
        forged: "i64",
        shape: "i64",
        unopened: "i64",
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
        failed: { end: "f64", events: "SpanEvent[]", failure: "Failure" },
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
    // docs/spec/runtime/calls.yaml, Ticks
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
    // docs/spec/runtime/calls.yaml, Phase
    ReplicationPhase: { values: ["unopened", "online", "offline", "error", "closed"] },
    // docs/spec/sync/upgrade.yaml, Behind
    Upgrade: { values: ["current", "update", "deploy", "rebuild"] },
    // docs/spec/runtime/calls.yaml, Status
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
        upgrade: "Upgrade",
        ended: "Failure?",
        paused: "Paused?",
      },
    },
    // docs/spec/runtime/calls.yaml, Upload
    Upload: {
      fields: { size: "i64", contentType: "str?", uploadUrl: "str" },
    },
    UploadReply: { fields: { status: "u32", body: "str" } },
    // docs/spec/runtime/calls.yaml, Inputs
    CallKind: { values: ["query", "mutation", "action"] },
    Replay: { fields: { mutationId: "str", owner: "str", carried: "flag" } },
    // docs/spec/runtime/calls.yaml, Replays
    Replays: { values: ["safe", "mutation", "unsafe", "reset", "watch", "install"] },
    // docs/spec/runtime/calls.yaml, Carried
    Carried: {
      fields: { kind: "Replays", sent: "bool", mutationId: "str?", fresh: "flag", owner: "str" },
    },
    // docs/spec/runtime/calls.yaml, Carried
    Fate: { values: ["run", "receipt", "done", "indeterminate", "fresh", "carried"] },
    // docs/spec/runtime/kernel.yaml, Admitted
    Sourced: { values: ["none", "opening", "again"] },
    // docs/spec/runtime/kernel.yaml, Admitted
    Reported: {
      tag: "kind",
      variants: {
        signed: { authenticated: "bool" },
        account: { waits: "bool" },
      },
    },
    // docs/spec/runtime/calls.yaml, Request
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
    // docs/spec/runtime/calls.yaml, Inputs
    FetchResult: {
      tag: "kind",
      variants: { replied: { reply: "FetchReply" }, failed: { failure: "HostFailure" } },
    },
    UploadResult: {
      tag: "kind",
      variants: { replied: { reply: "UploadReply" }, failed: { failure: "HostFailure" } },
    },
    DownloadResult: {
      tag: "kind",
      variants: { replied: { status: "u32" }, failed: { failure: "HostFailure" } },
    },
    CoreInput: {
      tag: "kind",
      variants: {
        // docs/spec/runtime/calls.yaml, Replication
        start: { call: "u32", options: "RemoteOptions" },
        stop: { call: "u32" },
        // docs/spec/runtime/calls.yaml, Store
        flush: { call: "u32" },
        fence: { call: "u32", floor: "str?", leader: "str" },
        reset: { call: "u32" },
        close: { call: "u32" },
        // docs/spec/runtime/calls.yaml, Watch
        watch: { watch: "u32", provider: "u32", request: "CallRequest", hosted: "bool" },
        unwatch: { watch: "u32" },
        unheld: { watch: "u32" },
        // docs/spec/queries/watches.yaml, Urls
        shown: { watch: "u32", owed: "u32" },
        // docs/spec/runtime/calls.yaml, Commit
        commit: { call: "u32", change: "WatchChange" },
        // docs/spec/runtime/calls.yaml, Call
        call: { call: "u32", request: "CallRequest" },
        abandon: { call: "u32" },
        // docs/spec/runtime/calls.yaml, Install
        install: {
          call: "u32",
          root: "str",
          files: "PackFile[]",
          icu: "str?",
          key: "str?",
          cache: "str?",
        },
        // docs/spec/runtime/calls.yaml, Fetch
        fetched: { op: "u32", result: "FetchResult" },
        // docs/spec/runtime/calls.yaml, Providers
        arrive: { call: "u32", hosted: "bool" },
        // docs/spec/runtime/tabs.yaml, Superseded
        attach: {
          call: "u32",
          worker: "str",
          client: "str",
          generation: "i64",
          hosted: "bool",
          carries: "flag",
          held: "flag",
          reset: "flag",
          // docs/spec/runtime/kernel.yaml, Acked
          landed: "i64?",
          carried: "Carried[]",
        },
        ack: { client: "str", mutationIds: "str[]" },
        keep: { client: "str", mutationIds: "str[]" },
        gone: { worker: "str" },
        ended: { client: "str" },
        heard: { fence: "str", leader: "str" },
        auth: { call: "u32", provider: "u32", source: "Sourced", fresh: "bool" },
        retire: { provider: "u32" },
        // docs/spec/runtime/kernel.yaml, Acked
        applied: { provider: "u32", landed: "i64" },
        // docs/spec/runtime/calls.yaml, Scheduler
        jobs: { local: "bool" },
        // docs/spec/runtime/calls.yaml, Files
        stage: { call: "u32", url: "str?" },
        write: { call: "u32", op: "u32", input: "FileStoreInput" },
        open: { call: "u32", storageId: "str" },
        release: { op: "u32" },
        connected: { socket: "u32", failure: "HostFailure?" },
        frame: { socket: "u32", text: "text" },
        // docs/spec/runtime/calls.yaml, Socket
        closed: { socket: "u32", reason: "str", code: "u32?" },
        token: { op: "u32", token: "str?", failure: "HostFailure?" },
        uploaded: { op: "u32", result: "UploadResult" },
        downloaded: { op: "u32", result: "DownloadResult" },
        network: { online: "bool" },
        // docs/spec/runtime/calls.yaml, Book
        found: { key: "bytes", addresses: "bytes" },
        browsed: {},
        // docs/spec/runtime/calls.yaml, Endpoint
        endpoint: { open: "bool", relay: "str?", failure: "HostFailure?" },
        // docs/spec/runtime/calls.yaml, Links
        dialed: { key: "bytes", link: "u32?" },
        linked: { link: "u32", key: "bytes", dialed: "bool" },
        received: { link: "u32", channel: "u32", bytes: "bytes" },
        writable: { link: "u32", channel: "u32" },
        channeled: { link: "u32", channel: "u32?", opened: "bool" },
        unlinked: { link: "u32", ended: "str" },
        // docs/spec/runtime/calls.yaml, Slots
        slotted: { op: "u32", secret: "bytes?", failure: "HostFailure?", marker: "bool" },
        filled: { op: "u32", failure: "HostFailure?" },
        emptied: { op: "u32", failure: "HostFailure?" },
        marked: { op: "u32", failure: "HostFailure?" },
        // docs/spec/runtime/calls.yaml, Observed
        observe: { peers: "bool", keys: "bool", spans: "bool" },
        // docs/spec/runtime/calls.yaml, Relay
        relay: { down: "str?" },
        // docs/spec/runtime/calls.yaml, Visible
        visibility: { provider: "u32", visible: "bool" },
        // docs/spec/search/vector.yaml, Pressure
        pressed: {},
      },
    },
    CoreAnswer: {
      tag: "kind",
      variants: {
        done: {},
        fenced: { fence: "str" },
        canceled: { canceled: "bool" },
        // docs/spec/runtime/calls.yaml, Answer
        committed: { at: "i64" },
        returned: { value: "bytes" },
        threw: { failure: "Failure" },
        // docs/spec/runtime/calls.yaml, Stand
        left: {},
        // docs/spec/runtime/calls.yaml, Providers
        provider: { provider: "u32" },
        // docs/spec/runtime/calls.yaml, Carried
        attached: { provider: "u32", fates: "Fate[]" },
        transfer: { transfer: "Transfer?" },
        written: { file: "FileMetadata" },
        failed: { failure: "Failure" },
      },
    },
    // docs/spec/runtime/calls.yaml, Effects
    CoreEffect: {
      tag: "kind",
      variants: {
        settle: { call: "u32", answer: "CoreAnswer" },
        connect: { socket: "u32", url: "str", convexClientHeader: "str" },
        send: { socket: "u32", message: "str" },
        // docs/spec/runtime/calls.yaml, Socket
        taken: { socket: "u32" },
        close: { socket: "u32" },
        auth: { op: "u32", provider: "u32", forceRefreshToken: "bool" },
        upload: { op: "u32", upload: "Upload" },
        // docs/spec/runtime/calls.yaml, Download
        download: { op: "u32", url: "str", chunk: "u32" },
        // docs/spec/runtime/calls.yaml, Download
        cancel: { op: "u32" },
        // docs/spec/runtime/calls.yaml, Providers
        identity: { provider: "u32", reported: "Reported" },
        // docs/spec/runtime/calls.yaml, Providers
        holder: { provider: "u32?" },
        attend: { client: "str" },
        // docs/spec/runtime/calls.yaml, Deposed
        deposed: { failure: "Failure" },
        // docs/spec/runtime/calls.yaml, Moved
        moved: { key: "str" },
        // docs/spec/runtime/calls.yaml, Trace
        trace: { span: "str", failure: "Failure" },
        // docs/spec/sync/status.yaml, Emitted
        span: { span: "Span" },
        // docs/spec/runtime/calls.yaml, Landed
        landed: { at: "i64" },
        // docs/spec/runtime/calls.yaml, Publish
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
        // docs/spec/runtime/calls.yaml, Fetch
        fetch: { op: "u32", request: "FetchRequest" },
        // docs/spec/runtime/calls.yaml, Logged
        log: { provider: "u32?", logged: "Logged" },
        // docs/spec/runtime/calls.yaml, Ticks
        tick: { tick: "Tick" },
        // docs/spec/runtime/calls.yaml, Status
        status: { status: "Status" },
        // docs/spec/runtime/calls.yaml, Migrated
        migrated: { phase: "str", records: "u32" },
        // docs/spec/runtime/calls.yaml, Ended
        ended: { failure: "Failure" },
        // docs/spec/runtime/calls.yaml, Terminal
        terminal: { failure: "Failure" },
        // docs/spec/runtime/calls.yaml, Took
        took: { writes: "u32" },
        // docs/spec/runtime/calls.yaml, Book
        browse: { add: "bytes", drop: "bytes" },
        // docs/spec/runtime/calls.yaml, Slots
        slot: { op: "u32", name: "str", synced: "bool", count: "u32?" },
        fill: { op: "u32", name: "str", secret: "bytes", synced: "bool", count: "u32?" },
        empty: { op: "u32", name: "str", synced: "bool" },
        mark: { op: "u32", name: "str", count: "u32" },
        keyed: { key: "bytes?" },
        // docs/spec/runtime/calls.yaml, Share
        share: { link: "str", token: "str" },
        // docs/spec/runtime/calls.yaml, Listen
        listen: { contract: "str", schema: "str", relay: "str?" },
        unlisten: {},
        dial: { key: "bytes", addresses: "bytes", relay: "bool" },
        transmit: { link: "u32", channel: "u32", bytes: "bytes" },
        channel: { link: "u32" },
        unlink: { link: "u32", refusal: "str?" },
        // docs/spec/runtime/calls.yaml, Listen
        advertise: { key: "bytes", port: "u32" },
        // docs/spec/runtime/calls.yaml, Observed
        peers: { report: "PeersReport" },
        keys: { report: "KeysReport" },
      },
    },
  },
  // docs/spec/runtime/calls.yaml, Schema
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
    // docs/spec/runtime/calls.yaml, Book
    "book.read": { mode: "core", args: { key: "bytes" }, returns: "bytes" },
    // docs/spec/runtime/calls.yaml, Transfer
    "transfer.chunk": { mode: "core", args: { op: "u32", index: "u32" }, returns: "bytes?" },
    "transfer.append": { mode: "core", args: { op: "u32", piece: "bytes" } },
  },
} as const;
