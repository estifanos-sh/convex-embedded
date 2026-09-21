import type {
  NativeBinding,
  NativeBlob,
  NativeClock,
  NativeDebug,
  NativeDoc,
  NativeFence,
  NativeFile,
  NativeId,
  NativeIdentity,
  NativeLedger,
  NativeMerge,
  NativeMigration,
  NativeMutation,
  NativeOrigin,
  NativeRemote,
  NativeResult,
  NativeSchedule,
  NativeUpload,
  NativeWal,
} from "../../../src/storage/native";

type Receiver = Exclude<keyof NativeBinding, "setup" | "commit" | "clear" | "close">;

/** The operations a test draws on each receiver; an operation it never drew fails loudly. */
export type Drawn = Partial<Pick<NativeBinding, "setup" | "commit" | "clear" | "close">> & {
  [K in Receiver]?: () => Partial<ReturnType<NativeBinding[K]>>;
};

const undrawn = (path: string) => (): never => {
  throw new Error(`${path} is not drawn on this fake binding`);
};

/** A native binding drawn piecemeal: each receiver carries only the operations a test exercises. */
export class FakeBinding implements NativeBinding {
  constructor(private readonly drawn: Drawn = {}) {}

  setup: NativeBinding["setup"] = (schema) =>
    this.drawn.setup ? this.drawn.setup(schema) : undrawn("setup")();
  commit: NativeBinding["commit"] = (batch, options) =>
    this.drawn.commit ? this.drawn.commit(batch, options) : undrawn("commit")();
  clear: NativeBinding["clear"] = () =>
    this.drawn.clear ? this.drawn.clear() : undrawn("clear")();
  close: NativeBinding["close"] = () => (this.drawn.close ? this.drawn.close() : undefined);

  clock(): NativeClock {
    return { read: undrawn("clock.read"), ...this.drawn.clock?.() };
  }

  identity(): NativeIdentity {
    return {
      read: undrawn("identity.read"),
      write: undrawn("identity.write"),
      ...this.drawn.identity?.(),
    };
  }

  migration(): NativeMigration {
    return {
      prepare: undrawn("migration.prepare"),
      copy: undrawn("migration.copy"),
      bind: undrawn("migration.bind"),
      materialize: undrawn("migration.materialize"),
      unbind: undrawn("migration.unbind"),
      complete: undrawn("migration.complete"),
      finalize: undrawn("migration.finalize"),
      cutover: undrawn("migration.cutover"),
      delete: undrawn("migration.delete"),
      policyRead: undrawn("migration.policyRead"),
      policyWrite: undrawn("migration.policyWrite"),
      dispositionWrite: undrawn("migration.dispositionWrite"),
      ...this.drawn.migration?.(),
    };
  }

  origin(): NativeOrigin {
    return { pageRead: undrawn("origin.pageRead"), ...this.drawn.origin?.() };
  }

  mutation(): NativeMutation {
    return {
      cacheRead: undrawn("mutation.cacheRead"),
      cacheWrite: undrawn("mutation.cacheWrite"),
      fail: undrawn("mutation.fail"),
      ...this.drawn.mutation?.(),
    };
  }

  doc(): NativeDoc {
    return {
      read: undrawn("doc.read"),
      localFieldsRead: undrawn("doc.localFieldsRead"),
      versionRead: undrawn("doc.versionRead"),
      pageRead: undrawn("doc.pageRead"),
      keysRead: undrawn("doc.keysRead"),
      countRead: undrawn("doc.countRead"),
      baseRead: undrawn("doc.baseRead"),
      ...this.drawn.doc?.(),
    };
  }

  merge(): NativeMerge {
    return {
      manifestRead: undrawn("merge.manifestRead"),
      checkpointRead: undrawn("merge.checkpointRead"),
      effectRead: undrawn("merge.effectRead"),
      effectPageRead: undrawn("merge.effectPageRead"),
      changeCursor: undrawn("merge.changeCursor"),
      changeList: undrawn("merge.changeList"),
      materializationRead: undrawn("merge.materializationRead"),
      valueRead: undrawn("merge.valueRead"),
      observationRead: undrawn("merge.observationRead"),
      fieldHas: undrawn("merge.fieldHas"),
      fieldRead: undrawn("merge.fieldRead"),
      fieldAuthor: undrawn("merge.fieldAuthor"),
      fieldVisibility: undrawn("merge.fieldVisibility"),
      ...this.drawn.merge?.(),
    };
  }

  ledger(): NativeLedger {
    return { delete: undrawn("ledger.delete"), ...this.drawn.ledger?.() };
  }

  wal(): NativeWal {
    return {
      write: undrawn("wal.write"),
      checkpointDue: undrawn("wal.checkpointDue"),
      ...this.drawn.wal?.(),
    };
  }

  blob(): NativeBlob {
    return {
      read: undrawn("blob.read"),
      write: undrawn("blob.write"),
      delete: undrawn("blob.delete"),
      ...this.drawn.blob?.(),
    };
  }

  result(): NativeResult {
    return {
      read: undrawn("result.read"),
      write: undrawn("result.write"),
      delete: undrawn("result.delete"),
      ...this.drawn.result?.(),
    };
  }

  id(): NativeId {
    return {
      write: undrawn("id.write"),
      read: undrawn("id.read"),
      list: undrawn("id.list"),
      delete: undrawn("id.delete"),
      ...this.drawn.id?.(),
    };
  }

  file(): NativeFile {
    return {
      write: undrawn("file.write"),
      metaWrite: undrawn("file.metaWrite"),
      read: undrawn("file.read"),
      delete: undrawn("file.delete"),
      ...this.drawn.file?.(),
    };
  }

  upload(): NativeUpload {
    return {
      write: undrawn("upload.write"),
      list: undrawn("upload.list"),
      leaseWrite: undrawn("upload.leaseWrite"),
      complete: undrawn("upload.complete"),
      delete: undrawn("upload.delete"),
      ...this.drawn.upload?.(),
    };
  }

  schedule(): NativeSchedule {
    return {
      write: undrawn("schedule.write"),
      list: undrawn("schedule.list"),
      wakeRead: undrawn("schedule.wakeRead"),
      leaseWrite: undrawn("schedule.leaseWrite"),
      complete: undrawn("schedule.complete"),
      fail: undrawn("schedule.fail"),
      cancel: undrawn("schedule.cancel"),
      ...this.drawn.schedule?.(),
    };
  }

  remote(): NativeRemote {
    return {
      start: undrawn("remote.start"),
      close: undrawn("remote.close"),
      pull: undrawn("remote.pull"),
      identity: undrawn("remote.identity"),
      docPush: undrawn("remote.docPush"),
      scopeWrite: undrawn("remote.scopeWrite"),
      ...this.drawn.remote?.(),
    };
  }

  fence(): NativeFence {
    return { write: undrawn("fence.write"), ...this.drawn.fence?.() };
  }

  debug(): NativeDebug {
    return {
      headsRead: undrawn("debug.headsRead"),
      docRead: undrawn("debug.docRead"),
      cursorRead: undrawn("debug.cursorRead"),
      memberRead: undrawn("debug.memberRead"),
      ...this.drawn.debug?.(),
    };
  }
}
