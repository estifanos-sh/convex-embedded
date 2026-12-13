import { requireNativeModule, type EventSubscription } from "expo";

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
  /**
   * The launch argument after `-drill`, as given, on iOS: `UserDefaults` reads it as a property
   * list, which turns `<page>:<text>` into a key path and drops it.
   */
  drill(): string | null;
  /**
   * Writes a drill's line to the system log, which a Release build keeps where React Native drops
   * `console.info`: iOS's unified log (subsystem `dev.convex.embedded.notes`, category `drill`, as
   * the Swift app's), Android's logcat (tag `drill`).
   */
  log(line: string): void;
  /** Whether a field can offer passkeys among its suggestions: iOS, and Android 15 and later. */
  autofillAvailable(): boolean;
  /**
   * Offers a passkey assertion on these WebAuthn request options (JSON) in the focused username
   * field's suggestions: iOS's keyboard bar, Android's autofill. Answers the chosen passkey's
   * WebAuthn JSON, or rejects `E_ABORTED` once `cancelAutofill` or the system ends it.
   */
  autofill(options: string): Promise<string>;
  cancelAutofill(): Promise<void>;
  /**
   * A hardware Backspace with the caret at the start of a text field, on Android: React Native's
   * `onKeyPress` hears only a soft keyboard's, through its input connection, never a key event.
   */
  addListener(event: "backspace", listener: () => void): EventSubscription;
};

export const device = requireNativeModule<DeviceModule>("NotesDevice");
