export interface RuntimeFailureRecovery {
  kind: "artifact-contract" | "local-data" | "runtime";
  retry: boolean;
  reset: boolean;
  summary: string;
  title: string;
}

const artifactContractMismatch = /storage artifact (?:binding|wire) contract mismatch at /i;
const recoverableLocalData =
  /(?:incompatible (?:local )?store|corrupt database|file is not a database|short read on page|store[^\n]*is corrupt)/i;

export function runtimeFailureRecovery(message: string | null): RuntimeFailureRecovery {
  if (message !== null && artifactContractMismatch.test(message)) {
    return {
      kind: "artifact-contract",
      retry: false,
      reset: false,
      summary:
        "Rebuild or reinstall the browser WASM storage artifact, restart the development build if needed, then reload this page. The local store is not the cause and should not be deleted.",
      title: "Browser storage artifact is out of date",
    };
  }
  if (message !== null && recoverableLocalData.test(message)) {
    return {
      kind: "local-data",
      retry: true,
      reset: true,
      summary:
        "The local store is corrupt or incompatible. Retry, or delete only the device-local store and reopen.",
      title: "Local store is incompatible",
    };
  }
  return {
    kind: "runtime",
    retry: true,
    reset: false,
    summary: "The local runtime could not provide a snapshot.",
    title: "Runtime unavailable",
  };
}
