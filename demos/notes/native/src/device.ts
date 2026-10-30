import { requireNativeModule } from "expo";

/** An image the system picker chose, copied into the app's cache. */
export type Picked = {
  uri: string;
  path: string;
  token: string;
  name: string;
  contentType: string;
  width: number;
  height: number;
};

/** The demo's own native module (`modules/device`): the photo picker and the pasteboard. */
type DeviceModule = {
  pick(): Promise<Picked | null>;
  bytes(path: string): Uint8Array<ArrayBuffer>;
  copy(text: string): void;
};

export const device = requireNativeModule<DeviceModule>("NotesDevice");
