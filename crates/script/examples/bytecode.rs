//! The bytecode the vendored QuickJS-ng writes for a fixed program, which the `script` contract
//! digests (`scripts/contract/surfaces.ts`): QuickJS reads bytecode unchecked, so a change to the
//! engine's bytecode or its version rotates the contract and no pack built before it is read.
#![expect(
    clippy::print_stdout,
    reason = "the harness's output is the digest's input"
)]

use std::fmt::Write as _;
use std::process::ExitCode;

use script::Compiler;

const ENTRY: &str = r#"
import { Shape, area } from "./shape.js";

export class Square extends Shape {
  #side;
  static count = 0;
  constructor(side) {
    super("square");
    this.#side = side;
    Square.count += 1;
  }
  get area() {
    return area(this.#side, this.#side);
  }
}

export async function* sides(squares) {
  for await (const square of squares) yield square.area ?? 0n;
}

export const run = async ({ text = "", ...rest }, ...more) => {
  const { default: lazy } = await import("./shape.js");
  const matched = /(?<word>\p{L}+)/u.exec(text)?.groups.word;
  return [`${matched}`, lazy, rest, more.length, 2n ** 64n, [1, 2].at(-1), { [Symbol.iterator]: null }];
};
"#;

const SHAPE: &str = r#"
export class Shape {
  constructor(name) {
    this.name = name;
  }
}
export const area = (a, b) => a * b;
export default function lazy() {
  try {
    throw new TypeError("lazy", { cause: 1 });
  } catch ({ message }) {
    return message;
  } finally {
    label: for (;;) break label;
  }
}
"#;

fn main() -> ExitCode {
    let sources = [
        ("entry.js".to_owned(), ENTRY.to_owned()),
        ("shape.js".to_owned(), SHAPE.to_owned()),
    ];
    let modules = match Compiler::compile(&sources) {
        Ok(modules) => modules,
        Err(error) => {
            println!("{error}");
            return ExitCode::FAILURE;
        }
    };
    let mut out = String::new();
    writeln!(out, "{}", Compiler::version()).ok();
    for (name, code) in modules {
        write!(out, "{name} ").ok();
        for byte in code {
            write!(out, "{byte:02x}").ok();
        }
        out.push('\n');
    }
    print!("{out}");
    ExitCode::SUCCESS
}
