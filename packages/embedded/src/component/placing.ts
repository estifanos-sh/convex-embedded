import { decodeNamed } from "../sequence/room/scope";
import type { Placement } from "../schema/embedded";
import { type Rendered, Room } from "./room";
import { UnitRow } from "./unitrow";
import type { Inserted, Housed } from "../../../../docs/spec/sync/peers.yaml";

interface Frame {
  readonly room: string;
  readonly bytes: ArrayBuffer;
}

/** {@link Housed} */
export class UnitPlacement {
  readonly #rooms = new Map<string, Frame>();
  readonly #account: Frame | undefined;
  readonly #sole: Frame | undefined;

  constructor(
    private readonly writer: string,
    private readonly counter: number,
    frames: readonly Frame[],
    carried = frames.length,
  ) {
    let account: Frame | undefined;
    for (const frame of frames) {
      const { room } = frame;
      if (!this.#rooms.has(room)) this.#rooms.set(room, frame);
      if (account === undefined && decodeNamed(room).kind === "account") account = frame;
    }
    this.#account = account;
    // {@link Housed}
    this.#sole = carried === 1 ? frames[0] : undefined;
  }

  /** {@link Housed} */
  get accounted(): boolean {
    return this.#account !== undefined;
  }

  /** {@link Housed} */
  #frame(room: string | undefined): Frame | undefined {
    return room === undefined ? (this.#account ?? this.#sole) : this.#rooms.get(room);
  }

  /** {@link Housed} */
  at(room: string | undefined): ArrayBuffer | undefined {
    const frame = this.#frame(room);
    return frame === undefined ? undefined : Room.framed(frame);
  }

  /** {@link Housed} */
  rendered(room: string | undefined): Rendered {
    const { writer, counter } = this;
    const framed = this.at(room);
    return framed === undefined
      ? { writer, counter }
      : { writer, counter, frame: Room.frame(framed) };
  }

  /** {@link Inserted} */
  born(room: string | undefined, cells: readonly string[]): Placement {
    return new UnitRow({
      unit: "",
      ...(room === undefined ? {} : { room: UnitRow.room(room) }),
    }).unit(null, undefined, [this.rendered(room)], cells);
  }
}
