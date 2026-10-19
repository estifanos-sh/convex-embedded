import { EmbeddedInvariantError } from "../lib/error";
import type { CoreAnswer, FileMetadata, FileStoreInput, Transfer } from "./call";
import type { Performer } from "./performer";

/**
 * The application's files over a host's loop (`crates/device/src/files.rs`): the core mints the
 * upload URLs and lends a transfer for each file's bytes, which the host moves by its operation.
 */
export class CoreFiles {
  constructor(private readonly loop: Performer) {}

  async mint(): Promise<string> {
    const answer = await this.loop.ask({ kind: "url" });
    if (answer.kind !== "url") throw CoreFiles.other();
    return answer.url;
  }

  async stage(url: string | undefined): Promise<Transfer> {
    const answer = await this.loop.ask(
      url === undefined ? { kind: "stage" } : { kind: "stage", url },
    );
    const transfer = CoreFiles.transfer(answer);
    if (transfer === undefined) throw CoreFiles.other();
    return transfer;
  }

  async write(op: number, input: FileStoreInput): Promise<FileMetadata> {
    const answer = await this.loop.ask({ kind: "write", op, input });
    if (answer.kind !== "written") throw CoreFiles.other();
    return answer.file;
  }

  async open(sha256: string): Promise<Transfer | undefined> {
    return CoreFiles.transfer(await this.loop.ask({ kind: "open", sha256 }));
  }

  async delete(storageId: string): Promise<void> {
    await this.loop.ask({ kind: "delete", storageId });
  }

  release(op: number): void {
    this.loop.give({ kind: "release", op });
  }

  private static transfer(answer: CoreAnswer): Transfer | undefined {
    if (answer.kind !== "transfer") throw CoreFiles.other();
    return answer.transfer;
  }

  private static other(): EmbeddedInvariantError {
    return new EmbeddedInvariantError("the core answered another call");
  }
}
