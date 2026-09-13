export function callSafely(call: () => void): void {
  try {
    call();
  } catch {}
}
