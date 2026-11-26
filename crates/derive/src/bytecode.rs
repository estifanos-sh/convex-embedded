//! The bytecode the vendored QuickJS-ng writes for a fixed program, and the bytes of a fixed signed
//! manifest, which the `runtime` contract digests (`tools/contract/surfaces.ts`): QuickJS reads
//! bytecode unchecked, so a change to the engine's bytecode, its version or the manifest's layout
//! rotates the contract and no pack built before it is read.
#![expect(
    clippy::unused_result_ok,
    reason = "a derivation writing into a `String`, which cannot fail"
)]
use std::fmt::Write as _;
use std::process::ExitCode;

use pack::{Digest, Manifest, Section};
use runtime::Compiler;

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
  let count = 0;
  const counted = (count = more.length) + 1;
  return [`${matched}`, lazy, rest, count, counted, 2n ** 64n, [1, 2].at(-1), { [Symbol.iterator]: null }];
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

pub(crate) fn run() -> ExitCode {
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
    let named = ["app", "icu", "shim"]
        .into_iter()
        .map(|name| Section::new(name, Digest::of(name.as_bytes()), 1))
        .collect::<Option<Vec<_>>>();
    let Some(Ok(mut manifest)) = named.map(|sections| {
        Manifest::new(
            Digest::of(b"engine"),
            Digest::of(b"graph"),
            Digest::of(b"schema"),
            sections,
        )
    }) else {
        println!("no fixed manifest");
        return ExitCode::FAILURE;
    };
    manifest.sign(&[7; 32]);
    let mut out = String::new();
    writeln!(out, "{}", Compiler::version()).ok();
    out.push_str("manifest ");
    for byte in manifest.encode() {
        write!(out, "{byte:02x}").ok();
    }
    out.push('\n');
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
