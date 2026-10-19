/**
 * The storage binding's call table: every type that crosses between the package's JavaScript and
 * a store artifact, and every operation of the receiver table, in one declaration.
 * `scripts/generate.ts` evaluates it and generates both sides' types and binary codecs from it
 * (`crates/binding` and `src/storage/call.ts`), and folds it into the `storage` and `mobile`
 * contract identities.
 *
 * A type expression is a scalar (`bool`, `flag`, `u32`, `i64`, `f64`, `bigint`, `str`, `bytes`, `json`,
 * `value`), a declared name, or either followed by `[]` (a list), `{}` (a map keyed by text) or
 * `?` (absent allowed). `json` is text holding JSON the store keeps as JSON; `value` is a JSON
 * value the JavaScript side holds parsed; a `flag` is a
 * boolean JavaScript may leave out for false. A struct is `fields`; a union is `variants` under the
 * discriminant `tag`; an enum is `values`. An operation's `mode` is `store` (a store job, the
 * default), `sync` (answered on the calling thread, never queued behind a store job), `read`
 * (answered on the calling thread by the core's reads, `crates/device/src/reads.rs`, many reads
 * to a call) or `core` (the core pipe's). `remote.next` and `remote.answer` carry the host's calls over a
 * transport that cannot call its host (the mobile bridge), which polls for them instead;
 * `remote.frame`, `remote.closed`, `remote.wake` and `remote.online` hand the client what its
 * host's socket, timers and network produced. `host` operations run the other way: the artifact calls the host and
 * awaits its answer.
 *
 * `core` is the one exchange a host whose thread owns the core makes each turn: its queued inputs
 * (`CoreInput`, each encoded in turn) in, and the effects the core released (`CoreEffect`) out,
 * after the byte that says whether more is owed.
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
        merge: "str[]?",
      },
    },
    CountSpec: { fields: { table: "str", index: "str?", bounds: "Bound[]?" } },
    FilterOp: {
      values: [
        "eq",
        "neq",
        "lt",
        "lte",
        "gt",
        "gte",
        "add",
        "sub",
        "mul",
        "div",
        "mod",
        "neg",
        "not",
        "and",
        "or",
      ],
    },
    FilterExpr: {
      tag: "kind",
      variants: {
        apply: { op: "FilterOp", args: "FilterExpr[]" },
        field: { path: "str" },
        literal: { value: "value?" },
      },
    },
    PlanLimits: { fields: { rows: "u32?", bytes: "u32?", pinned: "flag" } },
    StagedRow: { fields: { id: "str", creationTime: "f64", fields: "value", key: "Scalar[]" } },
    PlanSpec: {
      fields: {
        table: "str",
        index: "str?",
        bounds: "Bound[]?",
        order: "Order",
        after: "Scalar[]?",
        merge: "str[]?",
        filters: "FilterExpr[]",
        declared: "str[]",
        staged: "StagedRow[]",
        shadowed: "str[]",
        take: "u32",
        page: "PlanLimits?",
        end: "Scalar[]?",
        budgetRows: "u32",
        budgetBytes: "u32",
        hosted: "u32",
      },
    },
    PlanPage: {
      fields: {
        page: "Page",
        order: "u32[]",
        staged: "u32",
        read: "u32",
        bytes: "u32",
        scanned: "u32",
        after: "Scalar[]?",
        exhausted: "bool",
        cut: "bool",
        last: "Scalar[]?",
        middle: "Scalar[]?",
        disclosed: "str[]",
      },
    },
    SearchSpec: {
      fields: {
        table: "str",
        index: "str",
        query: "str",
        overlay: "document",
      },
    },
    IdState: { values: ["local", "mapped", "deleted"] },
    IdMapping: {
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
    ScheduledState: { values: ["pending", "running", "complete", "canceled", "failed"] },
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
    JobCompletion: { fields: { jobId: "str", nowMs: "i64" } },
    ChangeOp: { values: ["write", "delete"] },
    // A mutation's run, the handler port (\`crates/storage/src/store/run.rs\`).
    RunStart: {
      fields: { device: "flag", args: "value?", call: "RunCall?", push: "RunPush?" },
    },
    RunCall: { fields: { mutationId: "str", name: "str", owner: "str" } },
    RunPush: {
      fields: {
        mutationId: "str",
        function: "str",
        seed: "str",
        idPaths: "str[]",
        schemaHash: "str",
        moduleGraphHash: "str",
      },
    },
    RunStarted: { fields: { time: "f64", receipt: "MutationRecord?" } },
    RunRow: { fields: { row: "Row", size: "u32" } },
    RunWrite: {
      tag: "kind",
      variants: {
        insert: { table: "str", id: "str", root: "flag" },
        patch: { table: "str", id: "str", unset: "str[]", time: "f64?", root: "flag" },
        replace: { table: "str", id: "str", time: "f64?", root: "flag" },
        delete: { table: "str", id: "str", root: "flag" },
        alias: { table: "str", id: "str", convexId: "str" },
      },
    },
    // What the transaction may still read and write, in bytes: a write past either stages nothing.
    RunRoom: { fields: { read: "u32", written: "u32" } },
    RunWritten: { fields: { read: "u32", written: "u32" } },
    RunCheckpoint: {
      fields: {
        operation: "str",
        table: "str",
        rowId: "str",
        revId: "str?",
        revision: "value?",
        idPaths: "str[]",
      },
    },
    RunEffects: {
      fields: {
        schedules: "ScheduledJob[]",
        cancels: "JobCompletion[]",
        fileDeletes: "str[]",
        completes: "JobCompletion?",
        uploads: "u32",
        checkpoints: "RunCheckpoint[]",
      },
    },
    RunFinish: {
      tag: "kind",
      variants: {
        returned: { result: "value?", commitTs: "flag", effects: "RunEffects", changes: "flag" },
        threw: { error: "str?" },
      },
    },
    RunChange: {
      fields: { op: "ChangeOp", table: "str", id: "str", row: "value?", fields: "str[]?" },
    },
    RunFinished: {
      fields: {
        commitSeq: "i64",
        commitTs: "bigint?",
        changes: "RunChange[]",
        changedTables: "str[]",
        maintenance: "u32",
      },
    },
    Page: {
      fields: {
        shape: "u32",
        records: "records",
        next: "Scalar[]?",
        versions: "i64{}",
      },
    },
    Row: { fields: { shape: "u32", records: "records" } },
    SearchRanked: {
      fields: {
        ids: "str[]",
        scores: "f64[]",
        times: "f64[]",
        capped: "bool",
        version: "i64",
        page: "Page",
      },
    },
    // One read of the core's store. The core answers a call's reads in order, at one state; a
    // read that fails answers \`failed\` and the others still answer.
    Read: {
      tag: "kind",
      variants: {
        // The rows of a table that ids name, one for each id found, in the order given, building
        // the collaborative fields \`merge\` names (all the device holds when absent); \`early\`
        // builds them ahead of a handler's first read of them.
        doc: { table: "str", ids: "str[]", merge: "str[]?", early: "bool?" },
        // The rows ids name with their creation times, a row gone left out.
        rows: { table: "str", ids: "str[]", times: "f64[]", merge: "str[]" },
        names: { shape: "u32" },
        // Whether each row ids name holds each of the collaborative fields.
        held: { table: "str", ids: "str[]", fields: "str[]" },
        version: { table: "str", id: "str" },
        page: { spec: "ReadSpec" },
        plan: { spec: "PlanSpec" },
        filter: { filters: "FilterExpr[]", rows: "value[]" },
        count: { spec: "CountSpec" },
        search: { spec: "SearchSpec", rows: "u32", merge: "str[]?" },
        searchRows: {
          table: "str",
          ids: "str[]",
          times: "f64[]",
          version: "i64",
          merge: "str[]?",
        },
        base: { table: "str", id: "str" },
        // The bytes one bounded step of store work moves.
        step: {},
        // A collaborative field as the deployment renders it at exactly \`seq\`.
        field: { table: "str", id: "str", field: "str", seq: "i64" },
        // Whether any place holds a record of this replica its feed has not brought back.
        ahead: { places: "FieldPlace[]" },
        file: { storageId: "str" },
        files: { walk: "Walk" },
        // Up to \`limit\` of the device's uploads past the upload \`after\`, by local storage id.
        uploads: { after: "str?", limit: "u32" },
        waiting: {},
        counts: {},
        // Whether the store stands where a call needs it, and how many times it has moved.
        stand: { stand: "Stand" },
        // A scheduled job, and a page of them (\`ctx.db.system\`'s \`_scheduled_functions\`).
        job: { jobId: "str" },
        jobs: { walk: "Walk" },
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
        flags: { flags: "bool[]" },
        number: { value: "i64?" },
        plan: { plan: "PlanPage" },
        ranked: { ranked: "SearchRanked" },
        rows: { page: "Page?" },
        value: { value: "value?" },
        flag: { flag: "bool" },
        file: { file: "FileMetadata?" },
        files: { files: "FileMetadata[]" },
        uploads: { uploads: "PendingUpload[]" },
        counts: { counts: "ReadCounts" },
        standing: { serves: "bool", moves: "u32", identity: "value?" },
        job: { job: "ScheduledJob?" },
        jobs: { jobs: "ScheduledJob[]" },
        failed: { error: "str" },
      },
    },
    ColumnDef: { fields: { name: "str", field: "str?" } },
    IndexDef: { fields: { name: "str", fields: "str[]", columns: "str[]?" } },
    Placement: { values: ["replicated", "device"] },
    MergeFieldDef: {
      tag: "kind",
      variants: {
        text: { field: "str", optional: "flag", shape: "value?" },
        count: { field: "str", optional: "flag" },
        doc: { field: "str", optional: "flag", projection: "value", shape: "value?" },
        set: { field: "str", optional: "flag", member: "value" },
      },
    },
    TableDef: {
      fields: {
        name: "str",
        placement: "Placement",
        columns: "ColumnDef[]",
        mergeFields: "MergeFieldDef[]?",
        document: "value?",
        indexes: "IndexDef[]",
        searchIndexes: "str[]?",
      },
    },
    Schema: { fields: { hash: "str", tables: "TableDef[]" } },
    IdentityState: { fields: { identityKey: "str", identity: "value?" } },
    RemoteIdentity: { fields: { identity: "value?", identityKey: "str", contractId: "str" } },
    MigrationCandidate: {
      fields: {
        activeGeneration: "i64",
        candidateGeneration: "i64",
        cleanupGeneration: "i64?",
        deletedGenerations: "i64[]",
        required: "bool",
        resumed: "bool",
      },
    },
    MigrationStep: { fields: { done: "bool", records: "i64" } },
    DispositionWrite: {
      fields: {
        generation: "i64",
        identityKey: "str",
        kind: "i64",
        recordKey: "bytes",
        migrationId: "str",
        reason: "str",
        discard: "bool",
      },
    },
    OriginCursor: { fields: { identityKey: "str", kind: "i64", recordKey: "bytes" } },
    OriginRecord: {
      fields: {
        identityKey: "str",
        kind: "i64",
        recordKey: "bytes",
        flags: "i64",
        payload: "bytes",
        payloadHash: "bytes",
      },
    },
    OriginPage: { fields: { records: "OriginRecord[]", cursor: "OriginCursor?" } },
    QueueThreshold: { fields: { identityKey: "str", commitSeq: "i64" } },
    QueuePolicy: {
      fields: {
        collectComplete: "bool",
        cursor: "OriginCursor?",
        thresholds: "QueueThreshold[]",
      },
    },
    QueuePolicyState: { fields: { done: "bool", state: "str", cursor: "OriginCursor?" } },
    MutationStatus: { values: ["accepted", "committed", "failed", "rejected"] },
    MutationRecord: {
      fields: {
        data: "value?",
        error: "str?",
        mutationId: "str",
        result: "value?",
        status: "MutationStatus",
      },
    },
    ResultRow: { fields: { path: "str", table: "str", rowId: "str" } },
    FieldPlace: { fields: { table: "str", id: "str", field: "str" } },
    /** A collaborative value a retained result names: the field's value at `at`, rendered at `seq`. */
    ResultField: {
      fields: { path: "str", table: "str", rowId: "str", field: "str", seq: "i64", at: "str" },
    },
    ResultMember: { fields: { table: "str", rowId: "str" } },
    ResultEntry: {
      fields: {
        key: "str",
        skeleton: "value",
        rows: "ResultRow[]",
        fields: "ResultField[]",
        members: "ResultMember[]",
        skeletonHash: "str",
      },
    },
    /** A retained result's digest, and its entry unless that digest was the one known. */
    ResultSince: { fields: { digest: "bytes", entry: "ResultEntry?" } },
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
    // \`transfer.append\`), their size when it reads, and the bytes one append or chunk carries.
    Transfer: { fields: { op: "u32", size: "i64", chunk: "u32" } },
    UploadState: { values: ["pending", "claimed"] },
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
        provider: "u32?",
      },
    },
    Reroot: { fields: { table: "str", id: "str", revId: "str" } },
    ChangedRow: { fields: { table: "str", id: "str", fields: "str[]" } },
    Cursor: { fields: { path: "str", boundary: "value" } },
    Subscription: {
      fields: {
        fn: "str",
        args: "value",
        resultCacheKey: "str",
        cursor: "Cursor?",
        end: "value?",
      },
    },
    Scope: { fields: { hold: "Subscription[]", release: "Subscription[]" } },
    // What a watched query's run read, in the terms a commit's rows are matched against: a table
    // read whole, the rows read by id, the collaborative fields disclosed, the scans with a
    // leading equality and the windows of index keys a page or range read covered. An end stands
    // `after` every key extending its prefix, or before them all. A match holds the bounds a row
    // must meet on the index fields to hit the read.
    ReadEnd: { fields: { key: "Scalar[]", after: "bool" } },
    ReadMatch: { fields: { fields: "str[]", bounds: "Bound[]" } },
    ReadDocs: { fields: { table: "str", ids: "str[]" } },
    ReadFields: { fields: { table: "str", fields: "str[]" } },
    ReadPoint: {
      fields: { table: "str", field: "str", value: "Scalar", match: "ReadMatch" },
    },
    ReadWindow: {
      fields: {
        table: "str",
        index: "str",
        fields: "str[]",
        lower: "ReadEnd?",
        upper: "ReadEnd?",
        match: "ReadMatch",
      },
    },
    ReadSet: {
      fields: {
        whole: "str[]",
        docs: "ReadDocs[]",
        disclosed: "ReadFields[]",
        points: "ReadPoint[]",
        windows: "ReadWindow[]",
      },
    },
    // A row a commit changed: its after image when one is known, and the collaborative fields
    // that alone changed when it moved none of its index keys.
    WatchedDoc: {
      fields: { table: "str", id: "str", doc: "value?", fields: "str[]?" },
    },
    // What one commit changed: the tables it changed wholesale, and the rows it changed.
    WatchChange: { fields: { tables: "str[]", rows: "WatchedDoc[]" } },
    // A watch whose run is out, with what that run has read so far: a commit hits the run only
    // through these, since a read the run makes after the commit sees it.
    Running: { fields: { watch: "u32", reads: "ReadSet" } },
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
    Pending: {
      fields: {
        inflight: "u32",
        mutations: "u32",
        refused: "u32",
        scope: "u32",
        settlements: "u32",
        uploads: "u32",
      },
    },
    // What the actor's turns did that a host acts on, in the order they did it.
    TickEvent: {
      tag: "kind",
      variants: {
        row: { row: "ChangedRow" },
        result: { key: "str" },
        refusal: { refusal: "QueryRefusal" },
        revision: { reroot: "Reroot" },
        settlement: { settlement: "Settlement" },
        diagnostic: { error: "str" },
        pushError: { cause: "str" },
      },
    },
    // Events in order, counters summed, and the state (connectivity, pending, the latest turn's
    // diagnostics) current.
    Tick: {
      fields: {
        events: "TickEvent[]",
        connected: "bool?",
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
        reconnected: "bool",
        sent: "u32",
        storeJobs: "u32",
        storeWrites: "u32",
        pushHostedMsMax: "f64",
        stale: "u32",
        pending: "Pending?",
      },
    },
    // A call's `id` is what `remote.answer` names.
    // The host reads the bytes it POSTs a chunk at a time, `transfer.chunk` of the effect's `op`.
    Upload: {
      fields: { size: "i64", contentType: "str?", uploadUrl: "str" },
    },
    UploadReply: { fields: { status: "u32", body: "str" } },
    // What the host hands the core on its thread (\`Core::exchange\`): the replication client's
    // calls, each answered by a \`settle\` effect under its \`call\`; the completions of the effects
    // it performed, each by the id the effect named, a failure as its message; and the events it
    // observes.
    ScheduleEdit: {
      tag: "kind",
      variants: {
        write: { job: "ScheduledJob" },
        cancel: { jobId: "str", local: "bool" },
      },
    },
    // How a job handed out ended: a mutation's commit completed it, an action returned, or it
    // threw.
    JobOutcome: {
      tag: "kind",
      variants: { committed: {}, completed: {}, failed: { error: "str" } },
    },
    CoreInput: {
      tag: "kind",
      variants: {
        start: { call: "u32", options: "RemoteOptions" },
        stop: { call: "u32" },
        // The store's own calls. \`flush\` is answered once every commit before it is synced, one
        // sync for every flush and fence of a drained queue; \`fence\` writes the browser leader's
        // next fence, past \`floor\`; \`reset\` deletes the active partition's data; \`close\` stops the
        // client, fences the log, folds toward its end in bounded steps and finishes the merges
        // under way, and is answered once the store has closed.
        flush: { call: "u32" },
        fence: { call: "u32", floor: "str?" },
        reset: { call: "u32" },
        close: { call: "u32" },
        pull: { call: "u32", localProgress: "bool" },
        identity: { call: "u32" },
        scope: { call: "u32", scope: "Scope" },
        // A watched query opens and closes. A host asks watches to run again with \`rerun\`; a
        // run it was handed (\`rerun\` effect, by \`run\`) ends with \`ran\`, its reads and whether
        // it holds an answer for the watch's subscribers (\`answered\`). A \`commit\` reports what
        // a write changed and what each run out has read so far; its call is answered once every
        // watch it changed has published, never before.
        watch: { watch: "u32", provider: "u32" },
        unwatch: { watch: "u32" },
        rerun: { watches: "u32[]" },
        ran: { watch: "u32", run: "u32", reads: "ReadSet", answered: "bool" },
        commit: { call: "u32", change: "WatchChange", running: "Running[]" },
        // The application's calls. A \`call\` waits for the store to stand where its \`stand\` says
        // and, if \`exclusive\`, for the one exclusive call before it; it is answered \`granted\`
        // with the store's moves so far and the identity it stands in, and the host runs it and
        // ends it with \`done\`. A \`call\` after a \`close\` is refused. \`abandon\`: its caller is
        // gone, so a shared call not yet granted never runs; an exclusive one runs, for a write is
        // never lost.
        call: { call: "u32", exclusive: "bool", stand: "Stand" },
        done: { call: "u32" },
        abandon: { call: "u32" },
        // A token provider the application installs (Convex's \`setAuth\`, or \`clearAuth\` when it
        // has no \`source\`), numbered by the host and replacing \`replaces\`. The core reads its
        // token, admits the identity it names, and reports \`identity\` once. \`hosted\`: a
        // deployment can accept the identity the store does not yet hold.
        auth: { provider: "u32", source: "bool", replaces: "u32?", hosted: "bool" },
        // The host dropped \`provider\`: its page is gone. What waited on it is left.
        retire: { provider: "u32" },
        // The scheduler. \`jobs\`: the host runs scheduled jobs, of the device's own functions
        // alone with \`local\`; the core leases the next due job in the partition it stands in and
        // hands it out as a \`job\` effect, one at a time. \`scheduled\`: a commit the host made
        // wrote or canceled jobs. \`schedule\`: a job written or canceled under the exclusive call
        // that held the partition, answered \`done\` or \`canceled\`. \`finished\`: the job handed
        // out ran to its end.
        jobs: { local: "bool" },
        scheduled: {},
        schedule: { call: "u32", edit: "ScheduleEdit" },
        finished: { job: "str", outcome: "JobOutcome" },
        // The application's files. \`url\` mints an upload URL's token in the partition the store
        // stands in; \`stage\` opens a stage the host appends to by the transfer it answers,
        // first spending the token \`url\` it names, which must have been minted in the partition
        // the store stands in; \`write\` publishes the stage as the file \`input\` names and ends
        // its transfer; \`open\` answers a transfer to read the bytes the digest \`sha256\` names,
        // none when the store holds none; \`delete\` removes a file; \`release\` lets go of a
        // transfer (a stage not written is dropped).
        url: { call: "u32" },
        stage: { call: "u32", url: "str?" },
        write: { call: "u32", op: "u32", input: "FileStoreInput" },
        open: { call: "u32", sha256: "str" },
        delete: { call: "u32", storageId: "str" },
        release: { op: "u32" },
        connected: { socket: "u32", failure: "str?" },
        frame: { socket: "u32", text: "str" },
        closed: { socket: "u32", reason: "str" },
        token: { op: "u32", token: "str?", failure: "str?" },
        uploaded: { op: "u32", reply: "UploadReply?", failure: "str?" },
        downloaded: { op: "u32", status: "u32?", failure: "str?" },
        notified: { op: "u32" },
        network: { online: "bool" },
        retry: {},
      },
    },
    CoreAnswer: {
      tag: "kind",
      variants: {
        done: {},
        tick: { tick: "Tick" },
        fenced: { fence: "str" },
        canceled: { canceled: "bool" },
        committed: { at: "i64" },
        granted: { moves: "u32", identity: "value?" },
        // A call that needs one partition found the store in another.
        left: {},
        url: { url: "str" },
        transfer: { transfer: "Transfer?" },
        written: { file: "FileMetadata" },
        identity: { identity: "RemoteIdentity" },
        failed: { message: "str" },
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
        // The client took the oldest frame the host gave it, on the credit it grants: a host that
        // can hold its socket back reads the next only then.
        taken: {},
        close: { socket: "u32" },
        auth: { op: "u32", provider: "u32", forceRefreshToken: "bool" },
        upload: { op: "u32", upload: "Upload" },
        // The host appends the response body by \`transfer.append\` of \`op\`, in appends of at
        // most \`chunk\` bytes.
        download: { op: "u32", url: "str", chunk: "u32" },
        // The identity a token provider's \`onChange\` reports: \`authenticated\` when it names an
        // identity, once per provider.
        identity: { provider: "u32", authenticated: "bool" },
        // The store moved to the identity partition \`key\`: what the runtime scopes to it is read
        // again.
        moved: { key: "str" },
        // The watch is to run its query again as run \`run\`; its answer, if it holds one, is
        // released by \`publish\` of that run, at the commit sequence \`at\`.
        rerun: { watch: "u32", run: "u32" },
        publish: { watch: "u32", run: "u32", at: "i64" },
        // The host runs this leased job, which the core leased in \`partition\`: a mutation's own
        // commit completes it, an action is completed by \`finished\`. Its calls are fenced to
        // \`partition\`.
        job: { job: "ScheduledJob", partition: "str" },
        // A wait on the reconnect clock began: arm it, unless it is armed; it fires as \`retry\`.
        backoff: {},
        // Everything that failed has succeeded since the clock last fired: its failures start over.
        synced: {},
        // What the replication client's turns did since the host's last \`notified\`.
        notify: { op: "u32", tick: "Tick" },
        // The replication client ended: closed, or by the failure it names.
        ended: { failure: "str?" },
      },
    },
  },
  core: { input: "CoreInput", effect: "CoreEffect" },
  operations: {
    setup: { args: { schema: "Schema" } },
    "clock.read": { mode: "sync", returns: "f64" },
    "clock.commitRead": { mode: "sync", returns: "bigint" },
    "identity.read": { returns: "IdentityState" },
    "deployment.read": { returns: "value?" },
    "migration.prepare": { args: { schema: "Schema" }, returns: "MigrationCandidate" },
    "migration.copy": { args: { generation: "i64" }, returns: "MigrationStep" },
    "migration.bind": { args: { schema: "Schema", generation: "i64" } },
    "migration.materialize": { args: { generation: "i64" }, returns: "MigrationStep" },
    "migration.unbind": {},
    "migration.finalize": { args: { schema: "Schema", generation: "i64" } },
    "migration.cutover": { args: { schema: "Schema", generation: "i64" } },
    "migration.delete": { args: { generation: "i64" }, returns: "MigrationStep" },
    "migration.policyRead": { args: { generation: "i64" }, returns: "QueuePolicyState" },
    "migration.policyWrite": {
      args: { generation: "i64", policy: "QueuePolicy" },
      returns: "bool",
    },
    "migration.dispositionWrite": { args: { write: "DispositionWrite" } },
    "origin.pageRead": {
      args: { generation: "i64", cursor: "OriginCursor?", pageSize: "u32" },
      returns: "OriginPage",
    },
    "mutation.receiptDelete": { args: { owner: "str", mutationIds: "str[]" } },
    "mutation.receiptClear": { args: { owner: "str" } },
    "mutation.ownersRead": { returns: "str[]" },
    read: { mode: "read", args: { reads: "Read[]" }, returns: "ReadAnswer[]" },
    "run.start": { args: { start: "RunStart" }, returns: "RunStarted" },
    "run.read": {
      mode: "sync",
      args: { table: "str", id: "str", tracked: "flag" },
      returns: "RunRow?",
    },
    // The written value's encoding (\`Writer.document\`), checked, staged and measured by the store.
    "run.write": {
      mode: "sync",
      args: { write: "RunWrite", room: "RunRoom", value: "bytes" },
      returns: "RunWritten",
    },
    "run.mark": { mode: "sync", returns: "u32" },
    "run.rewind": { mode: "sync", args: { mark: "u32" } },
    "run.finish": { mode: "sync", args: { finish: "RunFinish" }, returns: "RunFinished" },
    "result.read": { args: { key: "str" }, returns: "ResultEntry?" },
    "result.since": { args: { key: "str", known: "bytes?" }, returns: "ResultSince?" },
    "result.delete": { args: { key: "str" } },
    "id.write": { args: { mapping: "IdMapping" } },
    "id.read": { args: { table: "str", localId: "str" }, returns: "IdMapping?" },
    "id.pending": { args: { table: "str", localId: "str" }, returns: "bool" },
    "id.hostedRead": { args: { table: "str", convexId: "str" }, returns: "IdMapping?" },
    "id.hostedPeek": {
      mode: "sync",
      args: { table: "str", convexId: "str" },
      returns: "IdMapping?",
    },
    "id.hostedAny": { mode: "sync", args: { table: "str" }, returns: "str?" },
    "id.hostedLength": { mode: "sync", args: { table: "str" }, returns: "u32" },
    "id.list": { args: { table: "str", after: "str?", limit: "u32" }, returns: "IdMapping[]" },
    // A transfer reads and writes by its operation, which names the content a POST sends or a host
    // reads and the stage a download or a host's write appends to while the operation is
    // outstanding.
    "transfer.chunk": { mode: "core", args: { op: "u32", index: "u32" }, returns: "bytes?" },
    "transfer.append": { mode: "core", args: { op: "u32", piece: "bytes" } },
    "core.give": { mode: "core", args: { inputs: "bytes" } },
    "core.next": { mode: "core", returns: "bytes?" },
  },
} as const;
