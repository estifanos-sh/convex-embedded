import { requireNativeModule } from "expo";

export type Picked = {
  uri: string;
  path: string;
  token: string;
  name: string;
  contentType: string;
  width: number;
  height: number;
};

type DeviceModule = {
  pick(): Promise<Picked | null>;
  bytes(path: string): Uint8Array<ArrayBuffer>;
  copy(text: string): void;
  /** ES256 over `input` by the P-256 scalar `key` (base64url): the JWS signature, base64url. */
  sign(input: string, key: string): string;
  /** The name this device last signed in as, kept across launches. */
  name(): string | null;
  remember(name: string | null): void;
};

export const device = requireNativeModule<DeviceModule>("NotesDevice");
