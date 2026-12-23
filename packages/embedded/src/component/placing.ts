import { Cells } from "../lib/cells";
import { decodeNamed } from "../sequence/room/scope";
import type { Placement } from "../schema/embedded";
import { type Rendered, Room } from "./room";
import { UnitRow } from "./unitrow";
import type { Departed, Ranked } from "../../../../docs/spec/sync/peers.yaml";

interface Frame {
  readonly room: string;
  readonly bytes: ArrayBuffer;
}

/** {@link Ranked} */
export class UnitPlacement {
  readonly #arrived = new Cells();
  readonly #rooms = new Map<string, Frame>();
  readonly #account: Frame | undefined;
  readonly #sole: Frame | undefined;

  constructor(
    private readonly writer: string,
    private readonly counter: number,
    frames: readonly (Frame & {
      readonly arrivals?: readonly { readonly table: string; readonly rowId: string }[];
    })[],
  ) {
    let account: Frame | undefined;
    for (const frame of frames) {
      const { room, arrivals } = frame;
      if (!this.#rooms.has(room)) this.#rooms.set(room, frame);
      if (account === undefined && decodeNamed(room).kind === "account") account = frame;
      for (const { table, rowId } of arrivals ?? []) this.#arrived.add(table, rowId, room);
    }
    this.#account = account;
    this.#sole = frames.length === 1 ? frames[0] : undefined;
  }

  /** {@link Ranked} */
  get accounted(): boolean {
    return this.#account !== undefined;
  }

  /** {@link Ranked} */
  #frame(room: string | undefined): Frame | undefined {
    return room === undefined ? (this.#account ?? this.#sole) : this.#rooms.get(room);
  }

  /** {@link Ranked} */
  at(room: string | undefined): ArrayBuffer | undefined {
    const frame = this.#frame(room);
    return frame === undefined ? undefined : Room.framed(frame);
  }

  /** {@link Ranked}, {@link Departed} */
  rendered(table: string, rowId: string, room: string | undefined): Rendered {
    const frame = this.#frame(room);
    return this.#rendered(
      frame,
      frame !== undefined && this.#arrived.has(table, rowId, frame.room),
    );
  }

  /** {@link Ranked}, {@link Departed} */
  #rendered(frame: Frame | undefined, arrives: boolean): Rendered {
    const { writer, counter } = this;
    return frame === undefined
      ? { writer, counter }
      : { writer, counter, frame: Room.frame(Room.framed(frame), arrives) };
  }

  /** {@link Ranked} */
  born(room: string | undefined, cells: readonly string[]): Placement {
    return new UnitRow({
      unit: "",
      ...(room === undefined ? {} : { room: UnitRow.room(room) }),
    }).unit(null, undefined, [this.#rendered(this.#frame(room), false)], cells);
  }
}
