/**
 * Dedicated worker that opens OPFS sync access handles on distinct files until the browser
 * refuses one or `most` are open, then closes and removes them all.
 */
import { replyToWorkerRequest } from "./harness/worker";

interface HandlesRequest {
  most: number;
  prefix: string;
}

export interface HandlesResult {
  opened: number;
  refusal: string | undefined;
}

interface SyncHandle {
  close(): void;
}

interface SyncFile {
  createSyncAccessHandle(): Promise<SyncHandle>;
}

async function open({ most, prefix }: HandlesRequest): Promise<HandlesResult> {
  const root = await navigator.storage.getDirectory();
  const held: SyncHandle[] = [];
  let refusal: string | undefined;
  try {
    while (held.length < most) {
      try {
        const file = (await root.getFileHandle(`${prefix}-${held.length}`, {
          create: true,
        })) as unknown as SyncFile;
        held.push(await file.createSyncAccessHandle());
      } catch (error) {
        refusal = error instanceof Error ? `${error.name}: ${error.message}` : String(error);
        break;
      }
    }
    return { opened: held.length, refusal };
  } finally {
    for (const handle of held) handle.close();
    for (let at = 0; at <= held.length; at += 1) {
      await root.removeEntry(`${prefix}-${at}`).catch(() => undefined);
    }
  }
}

self.onmessage = (event: MessageEvent<HandlesRequest>) => {
  replyToWorkerRequest(open(event.data));
};
