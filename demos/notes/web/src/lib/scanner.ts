/** The Shape Detection API's barcode reader, where the browser has one. */
interface Detector {
  detect(source: HTMLVideoElement): Promise<readonly { readonly rawValue: string }[]>;
}

declare global {
  var BarcodeDetector: (new (options: { formats: string[] }) => Detector) | undefined;
}

/** Where the camera stands: not asked yet, opening, reading frames, or why it cannot. */
export type ScannerState =
  | { readonly kind: "idle" }
  | { readonly kind: "starting" }
  | { readonly kind: "scanning" }
  | { readonly kind: "unsupported" }
  | { readonly kind: "denied"; readonly message: string };

/**
 * The camera reading QR codes, through `BarcodeDetector` where the browser has it: each video
 * frame is read as it is presented (`requestVideoFrameCallback`), and the first code read is
 * handed on once. Typing the code is the same call, so a browser without a reader types it.
 */
export class Scanner {
  #state: ScannerState = { kind: "idle" };
  #stream: MediaStream | undefined;
  #video: HTMLVideoElement | undefined;
  #frame: number | undefined;
  readonly #listeners = new Set<() => void>();

  constructor(private readonly read: (text: string) => void) {}

  get state(): ScannerState {
    return this.#state;
  }

  readonly subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  /** Shows the camera in `video` and reads codes from its frames until a code is read or closed. */
  async open(video: HTMLVideoElement): Promise<void> {
    const Reader = globalThis.BarcodeDetector;
    if (Reader === undefined || navigator.mediaDevices === undefined) {
      this.#write({ kind: "unsupported" });
      return;
    }
    this.#write({ kind: "starting" });
    try {
      this.#stream = await navigator.mediaDevices.getUserMedia({
        video: { facingMode: "environment" },
        audio: false,
      });
    } catch (error) {
      this.#write({
        kind: "denied",
        message: error instanceof Error ? error.message : String(error),
      });
      return;
    }
    if (this.#state.kind !== "starting") return this.close();
    const reader = new Reader({ formats: ["qr_code"] });
    video.srcObject = this.#stream;
    this.#video = video;
    await video.play();
    this.#write({ kind: "scanning" });
    const next = (): void => {
      this.#frame = video.requestVideoFrameCallback(() => {
        void reader.detect(video).then(
          (codes) => {
            const text = codes[0]?.rawValue;
            if (this.#state.kind !== "scanning") return;
            if (text === undefined) return next();
            this.close();
            this.read(text);
          },
          () => {
            if (this.#state.kind === "scanning") next();
          },
        );
      });
    };
    next();
  }

  close(): void {
    if (this.#frame !== undefined) this.#video?.cancelVideoFrameCallback(this.#frame);
    this.#frame = undefined;
    for (const track of this.#stream?.getTracks() ?? []) track.stop();
    this.#stream = undefined;
    if (this.#video !== undefined) this.#video.srcObject = null;
    this.#video = undefined;
    if (this.#state.kind !== "unsupported") this.#write({ kind: "idle" });
  }

  #write(state: ScannerState): void {
    this.#state = state;
    for (const listener of this.#listeners) listener();
  }
}
