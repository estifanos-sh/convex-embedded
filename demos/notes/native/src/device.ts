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
};

export const device = requireNativeModule<DeviceModule>("NotesDevice");
