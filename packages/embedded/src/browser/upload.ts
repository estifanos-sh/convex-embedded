import { record, text } from "../lib/record";
import type { Runner } from "../runtime/runner";
import { UploadToken } from "../runtime/upload-token";

/**
 * Where an upload's bytes go: an embedded upload URL hands them to the runner; any other URL is
 * posted to the hosted storage endpoint that issued it.
 */
export class Upload {
  constructor(
    private readonly runner: Pick<Runner, "upload">,
    private readonly fetch: typeof globalThis.fetch = globalThis.fetch.bind(globalThis),
  ) {}

  async push(args: {
    uploadUrl: string;
    bytes: Uint8Array;
    contentType?: string;
  }): Promise<{ storageId: string }> {
    const { uploadUrl, bytes, contentType } = args;
    const owned = new Uint8Array(bytes.byteLength);
    owned.set(bytes);
    const blob = new Blob([owned], contentType ? { type: contentType } : undefined);
    if (UploadToken.decode(uploadUrl) !== undefined) return this.runner.upload(uploadUrl, blob);
    const response = await this.fetch(uploadUrl, {
      body: blob,
      headers: contentType ? { "content-type": contentType } : undefined,
      method: "POST",
      signal: AbortSignal.timeout(60_000),
    });
    const body = await response.text();
    if (!response.ok) {
      throw new Error(`upload POST failed with status ${response.status}: ${body}`);
    }
    let parsed: unknown;
    try {
      parsed = JSON.parse(body);
    } catch (cause) {
      throw Object.assign(new Error("upload response was not JSON"), { cause });
    }
    const storageId = text(record(parsed)?.storageId);
    if (storageId === undefined) throw new Error("upload response missing storageId");
    return { storageId };
  }
}
