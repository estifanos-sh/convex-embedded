import type {
  NativeBinding,
  NativeBlob,
  NativeClock,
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
  NativeMaintenance,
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
  close: NativeBinding["close"] = async () => {
    await this.drawn.close?.();
  };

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
      versionRead: undrawn("doc.versionRead"),
      pageRead: undrawn("doc.pageRead"),
      countRead: undrawn("doc.countRead"),
      searchRead: undrawn("doc.searchRead"),
      readBatch: undrawn("doc.readBatch"),
      baseRead: undrawn("doc.baseRead"),
      commit: undrawn("doc.commit"),
      ...this.drawn.doc?.(),
    };
  }

  merge(): NativeMerge {
    return {
      manifestRead: undrawn("merge.manifestRead"),
      changeCursor: undrawn("merge.changeCursor"),
      changeList: undrawn("merge.changeList"),
      materializationRead: undrawn("merge.materializationRead"),
      valueRead: undrawn("merge.valueRead"),
      fieldHas: undrawn("merge.fieldHas"),
      fieldReadBatch: undrawn("merge.fieldReadBatch"),
      fieldWriter: undrawn("merge.fieldWriter"),
      ...this.drawn.merge?.(),
    };
  }

  ledger(): NativeLedger {
    return { delete: undrawn("ledger.delete"), ...this.drawn.ledger?.() };
  }

  wal(): NativeWal {
    return {
      fenceWrite: undrawn("wal.fenceWrite"),
      write: undrawn("wal.write"),
      ...this.drawn.wal?.(),
    };
  }

  maintenance(): NativeMaintenance {
    return {
      wake: undrawn("maintenance.wake"),
      step: undrawn("maintenance.step"),
      due: undrawn("maintenance.due"),
      ...this.drawn.maintenance?.(),
    };
  }

  blob(): NativeBlob {
    return {
      read: undrawn("blob.read"),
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
      hostedRead: undrawn("id.hostedRead"),
      list: undrawn("id.list"),
      ...this.drawn.id?.(),
    };
  }

  file(): NativeFile {
    return {
      write: undrawn("file.write"),
      read: undrawn("file.read"),
      delete: undrawn("file.delete"),
      ...this.drawn.file?.(),
    };
  }

  upload(): NativeUpload {
    return {
      list: undrawn("upload.list"),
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
      scopeWrite: undrawn("remote.scopeWrite"),
      next: undrawn("remote.next"),
      answer: undrawn("remote.answer"),
      frame: undrawn("remote.frame"),
      closed: undrawn("remote.closed"),
      wake: undrawn("remote.wake"),
      ...this.drawn.remote?.(),
    };
  }

  fence(): NativeFence {
    return { write: undrawn("fence.write"), ...this.drawn.fence?.() };
  }
}
