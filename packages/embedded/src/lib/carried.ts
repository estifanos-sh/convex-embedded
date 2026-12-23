export class Carried<T extends object> {
  readonly #key: symbol;

  constructor(
    name: string,
    private readonly type: abstract new (...args: never[]) => T,
  ) {
    this.#key = Symbol(name);
  }

  decode(ctx: object): T | undefined {
    const held: unknown = Reflect.get(ctx, this.#key);
    return held instanceof this.type ? held : undefined;
  }

  on<Ctx extends object>(ctx: Ctx, held: T): Ctx {
    return Object.assign(ctx, { [this.#key]: held });
  }
}
