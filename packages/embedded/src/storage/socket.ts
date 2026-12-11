import type { Sockets } from "../../../../docs/spec/runtime/port.yaml";
/** {@link Sockets} */
export interface Line {
  send(message: string): void;
  close(code?: number, reason?: string): void;
}

/** {@link Sockets} */
export interface LineEvents {
  open(): void;
  /** {@link Sockets} */
  message(text: string): Promise<void>;
  /** {@link Sockets} */
  gone(reason: string, code?: number): void;
}

/** {@link Sockets} */
export function decodeCloseCode(code: number): number | undefined {
  return code === 1006 || code === 1015 ? undefined : code;
}

/** {@link Sockets} */
export interface Dialer {
  dial(socket: number, url: string, headers: Record<string, string>, events: LineEvents): Line;
}
