/* tslint:disable */
/* eslint-disable */

export class Counter {
  free(): void;
  [Symbol.dispose](): void;
  bump(by: number): number;
  constructor(label: string);
  readonly label: string;
}

export function big(n: bigint): bigint;

export function biggest(values: Float64Array): number;

export function call(callback: any, x: number): number;

export function checksum(bytes: Uint8Array): number;

export function fail(message: string): void;

export function greet(name: string): string;

export function parse(text: string): number;

export function repeat(text: string, times: number): string;

export type InitInput = RequestInfo | URL | Response | BufferSource | WebAssembly.Module;

export interface InitOutput {
  readonly memory: WebAssembly.Memory;
  readonly __wbg_counter_free: (a: number, b: number) => void;
  readonly big: (a: bigint) => bigint;
  readonly biggest: (a: number, b: number) => number;
  readonly call: (a: any, b: number) => number;
  readonly checksum: (a: number, b: number) => number;
  readonly counter_bump: (a: number, b: number) => number;
  readonly counter_label: (a: number) => [number, number];
  readonly counter_new: (a: number, b: number) => number;
  readonly fail: (a: number, b: number) => void;
  readonly greet: (a: number, b: number) => [number, number];
  readonly parse: (a: number, b: number) => [number, number, number];
  readonly repeat: (a: number, b: number, c: number) => [number, number];
  readonly __wbindgen_externrefs: WebAssembly.Table;
  readonly __wbindgen_malloc: (a: number, b: number) => number;
  readonly __wbindgen_free: (a: number, b: number, c: number) => void;
  readonly __wbindgen_realloc: (a: number, b: number, c: number, d: number) => number;
  readonly __externref_table_dealloc: (a: number) => void;
  readonly __wbindgen_start: () => void;
}

export type SyncInitInput = BufferSource | WebAssembly.Module;

/**
 * Instantiates the given `module`, which can either be bytes or
 * a precompiled `WebAssembly.Module`.
 *
 * @param {{ module: SyncInitInput }} module - Passing `SyncInitInput` directly is deprecated.
 *
 * @returns {InitOutput}
 */
export function initSync(module: { module: SyncInitInput } | SyncInitInput): InitOutput;

/**
 * If `module_or_path` is {RequestInfo} or {URL}, makes a request and
 * for everything else, calls `WebAssembly.instantiate` directly.
 *
 * @param {{ module_or_path: InitInput | Promise<InitInput> }} module_or_path - Passing `InitInput` directly is deprecated.
 *
 * @returns {Promise<InitOutput>}
 */
export default function __wbg_init(
  module_or_path?:
    | { module_or_path: InitInput | Promise<InitInput> }
    | InitInput
    | Promise<InitInput>,
): Promise<InitOutput>;
