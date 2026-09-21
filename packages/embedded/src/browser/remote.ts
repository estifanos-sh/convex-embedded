import type { RemoteInit } from "./protocol";

export function remoteConfigKey(remote: RemoteInit): string {
  return JSON.stringify({
    authFetchToken: remote.authFetchToken,
    moduleGraphHash: remote.moduleGraphHash,
    operationTimeoutMs: remote.operationTimeoutMs ?? null,
    contractId: remote.contractId,
    receiveTimeoutMs: remote.receiveTimeoutMs ?? null,
    schemaHash: remote.schemaHash,
    url: remote.url,
  });
}
