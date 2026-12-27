// The host's two native faces over one `Host`, C (`crates/host/src/abi/c/calls.rs`) and JNI
// (`crates/host/src/abi/jni/calls.rs`): each call both make, or that shares a settled shape,
// declared once.

/** What a parameter is: how each face declares it and reads it. */
type Arg =
  | "handle"
  | "op"
  | "socket"
  | "size"
  | "str"
  | "str?"
  | "str~"
  | "bytes"
  | "text"
  | "message";

/** How a call answers. */
type Answer = "unit" | "count" | "flag" | "value" | "text?" | "unread" | "failure" | "settles";

interface Call {
  readonly rule: string;
  readonly args: ReadonlyArray<readonly [string, Arg]>;
  readonly answer: Answer;
  readonly run: string;
  /** C's settled reply and callback types, or the whole `Result` it runs where `Ok(run)` is not it. */
  readonly c?: { readonly reply?: string; readonly settle?: string; readonly run?: string };
  readonly java?: {
    readonly name: string;
    readonly what: string;
    readonly class?: "rn";
    readonly run?: string;
    readonly settle?: string;
    readonly cfg?: string;
  };
}

const SETTLED = { reply: "Settled", settle: "CemSettle" };

const CALLS: Record<string, Call> = {
  admit: {
    rule: "docs/spec/runtime/host.yaml, Shim",
    args: [
      ["bridge", "str"],
      ["wire", "str"],
      ["storage", "str"],
    ],
    answer: "unit",
    run: "crate::abi::admit(&bridge, &wire, &storage)?",
    java: { name: "admit", what: "admit" },
  },
  store_slot: {
    rule: "docs/spec/storage/cipher.md, Key; docs/spec/runtime/host.yaml, Opened",
    args: [["path", "str?"]],
    answer: "text?",
    run: "path.map(|path| kernel::store_slot(&path))",
    java: {
      name: "storeSlot",
      what: "storeSlot",
      run: "Some(kernel::store_slot(&path.unwrap_or_default()))",
    },
  },
  dial: {
    rule: "docs/spec/sync/driver.yaml, Early; docs/spec/runtime/host.yaml, Shim",
    args: [
      ["deployment", "str~"],
      ["header", "str~"],
    ],
    answer: "text?",
    run: "deployment.zip(header).and_then(|(deployment, header)| crate::abi::dial(&deployment, header))",
    java: { name: "dial", what: "dial" },
  },
  json_read: {
    rule: "docs/spec/runtime/host.yaml, Shim",
    args: [["text", "text"]],
    answer: "value",
    run: "crate::abi::json_read(&text)?",
    c: { run: "crate::abi::json_read(text)" },
    java: { name: "jsonRead", what: "JSON read" },
  },
  give: {
    rule: "docs/spec/runtime/host.yaml, Numbered",
    args: [
      ["handle", "handle"],
      ["inputs", "bytes"],
    ],
    answer: "count",
    run: "Host::find(handle).give_encoded(inputs)?",
    java: { name: "give", what: "give" },
  },
  frame: {
    rule: "docs/spec/runtime/host.yaml, Framed",
    args: [
      ["handle", "handle"],
      ["socket", "socket"],
      ["message", "message"],
    ],
    answer: "unread",
    run: "Host::find(handle).frame(socket, message)?",
    java: { name: "frame", what: "frame" },
  },
  export_file: {
    rule: "docs/spec/runtime/host.yaml, Chunked",
    args: [
      ["handle", "handle"],
      ["op", "op"],
      ["size", "size"],
      ["path", "str"],
    ],
    answer: "flag",
    run: "Host::find(handle).export(op, size, &path)?",
    java: { name: "exportFile", what: "file export", class: "rn" },
  },
  transfer_append: {
    rule: "docs/spec/runtime/host.yaml, Chunked",
    args: [
      ["handle", "handle"],
      ["op", "op"],
      ["piece", "bytes"],
    ],
    answer: "failure",
    run: "Host::find(handle).append(op, piece)?",
    java: { name: "transferAppend", what: "transfer append" },
  },
  close: {
    rule: "docs/spec/runtime/host.yaml, Closed",
    args: [["handle", "handle"]],
    answer: "settles",
    run: "Host::find(handle).close(settled)",
    c: SETTLED,
    java: { name: "close", what: "close", settle: "settle_into(env, &settled, |(): ()| Ok(0))" },
  },
  suspend: {
    rule: "docs/spec/runtime/host.yaml, Leased",
    args: [["handle", "handle"]],
    answer: "settles",
    run: "Host::find(handle).suspend(settled)",
    c: SETTLED,
  },
  resume: {
    rule: "docs/spec/runtime/host.yaml, Leased",
    args: [["handle", "handle"]],
    answer: "settles",
    run: "Host::find(handle).resume(settled)",
    c: SETTLED,
  },
  delete_path: {
    rule: "docs/spec/runtime/host.yaml, Apart",
    args: [["path", "str"]],
    answer: "settles",
    run: "crate::delete(path, settled)",
    c: SETTLED,
  },
  map: {
    rule: "docs/spec/runtime/host.yaml, Placed",
    args: [["root", "str"]],
    answer: "settles",
    run: "crate::map(root, settled)",
    c: { reply: "PlaceReply", settle: "CemPlaced" },
    java: {
      name: "map",
      what: "map",
      settle: "placed_into(env, &settled)",
      cfg: '#[cfg(target_os = "android")]\n',
    },
  },
};

const SAFETY = "// SAFETY: docs/spec/runtime/host.yaml, Lent\n";

/** The pointer and length C is lent bytes by. */
const LENT = "bytes: *const u8, len: usize";

/** A parameter on each face: its declaration and the statement that reads it, if any. */
const C: Record<Arg, (n: string) => [string, string]> = {
  handle: (n) => [`${n}: u64`, ""],
  op: (n) => [`${n}: u32`, ""],
  socket: (n) => [`${n}: u32`, ""],
  size: (n) => [`${n}: u64`, ""],
  str: (n) => [
    `${n}: *const c_char`,
    `${SAFETY}let ${n} = unsafe { required_string(${n}, "${n}") }?;`,
  ],
  "str?": (n) => [`${n}: *const c_char`, `${SAFETY}let ${n} = unsafe { optional_string(${n}) }?;`],
  "str~": (n) => [`${n}: *const c_char`, `${SAFETY}let ${n} = unsafe { optional_string(${n}) }?;`],
  bytes: (n) => [LENT, `${SAFETY}let ${n} = unsafe { borrowed(bytes, len) }?;`],
  text: (n) => [LENT, `${SAFETY}let ${n} = unsafe { borrowed_text(bytes, len) }?;`],
  message: (n) => [
    LENT,
    `${SAFETY}let ${n} = String::from_utf8(unsafe { owned_bytes(bytes, len) }?)` +
      '.map_err(|_| BridgeError::Protocol("a frame is not UTF-8".to_owned()))?;',
  ],
};

const narrowed = (n: string, to: string, refusal: string): string =>
  `let ${n} = ${to}::try_from(${n}).map_err(|_| BridgeError::Protocol(${refusal}))?;`;

const JNI: Record<Arg, (n: string) => [string, string]> = {
  handle: (n) => [`${n}: jlong`, `let ${n} = store(${n});`],
  op: (n) => [`${n}: jint`, `let ${n} = transfer_op(${n})?;`],
  socket: (n) => [
    `${n}: jlong`,
    narrowed(n, "u32", '"socket must fit an unsigned 32-bit id".to_owned()'),
  ],
  size: (n) => [`${n}: jlong`, narrowed(n, "u64", `format!("{${n}} is no size")`)],
  str: (n) => [`${n}: JString<'local>`, `let ${n} = required(env, &${n}, "${n}")?;`],
  "str?": (n) => [`${n}: JString<'local>`, `let ${n} = java_string(env, &${n}, "${n}")?;`],
  "str~": (n) => [
    `${n}: JString<'local>`,
    `let ${n} = java_string(env, &${n}, "${n}").ok().flatten();`,
  ],
  bytes: (n) => [
    `${n}: JByteBuffer<'local>, len: jint`,
    `${narrowed("len", "usize", 'format!("{len} is no length")')}\n` +
      `let ${n} = direct_bytes(env, &${n}, Some(len))?;`,
  ],
  text: (n) => [`${n}: JString<'local>`, `let ${n} = required(env, &${n}, "${n}")?;`],
  message: (n) => [`${n}: JString<'local>`, `let ${n} = required(env, &${n}, "${n}")?;`],
};

const GUARDED =
  '#[expect(\n    clippy::unused_result_ok,\n    reason = "docs/spec/errors/codes.yaml, Bridged"\n)]\n';

const cFace = (name: string, call: Call): string => {
  const parts = call.args.map(([n, type]) => C[type](n));
  const params = parts.map(([param]) => param);
  const reads = parts.map(([, read]) => read).join("\n");
  const fallible = `ffi_result(error, || {\n${reads}\n${call.c?.run ?? `Ok(${call.run})`}\n})`;
  const [out, body] = ((): [string, string] => {
    switch (call.answer) {
      case "unit":
        return ["-> bool", `${fallible}.is_some()`];
      case "count":
        return ["-> u32", `${fallible}.unwrap_or(0)`];
      case "flag":
        return ["-> bool", `${fallible}.unwrap_or(false)`];
      case "value":
        return ["-> CemBuffer", `${fallible}.map_or_else(CemBuffer::empty, CemBuffer::from_vec)`];
      case "text?":
        return [
          "-> CemBuffer",
          `let answer = || {\n${reads}\nOk::<_, BridgeError>(${call.run})\n};\n` +
            "answer().ok().flatten().map_or_else(CemBuffer::empty, " +
            "|text| CemBuffer::from_vec(text.into_bytes()))",
        ];
      case "unread":
        return [
          "-> bool",
          `ffi_result(error, || {\n${reads}\nlet unread = ${call.run};\n` +
            "write_error(\nreason,\nunread.map_or_else(CemBuffer::empty, |unread| " +
            "CemBuffer::from_vec(unread.as_bytes().to_vec())),\n);\n" +
            "Ok(unread.is_none())\n})\n.unwrap_or(false)",
        ];
      case "failure":
        return [
          "-> CemBuffer",
          `let result = catch_unwind(AssertUnwindSafe(|| {\n${reads}\n${call.run};\n` +
            "Ok::<_, BridgeError>(())\n}));\nmatch result {\n" +
            "Ok(Ok(())) => CemBuffer::empty(),\n" +
            "Ok(Err(error)) => CemBuffer::from_vec(error.marker().into_bytes()),\n" +
            "Err(_) => CemBuffer::from_vec(\n" +
            'binding::Failure::coded("EMBEDDED_INVARIANT", "the append panicked")\n' +
            ".bridge()\n.into_bytes(),\n),\n}",
        ];
      case "settles": {
        const work =
          reads === ""
            ? `${call.run};`
            : `let read = || {\n${reads}\nOk::<_, BridgeError>(${call.args.map(([n]) => n).join(", ")})\n};\n` +
              `match read() {\nOk(${call.args.map(([n]) => n).join(", ")}) => ${call.run},\n` +
              "Err(error) => settled.send(Err(error.failure())),\n}";
        return [
          "",
          `let settled = ${call.c?.reply} { context, settle }.once();\n` +
            `${GUARDED}catch_unwind(AssertUnwindSafe(move || {\n${work}\n}))\n.ok();`,
        ];
      }
    }
  })();
  const tail: Partial<Record<Answer, string[]>> = {
    unit: ["error: *mut CemBuffer"],
    count: ["error: *mut CemBuffer"],
    flag: ["error: *mut CemBuffer"],
    value: ["error: *mut CemBuffer"],
    unread: ["reason: *mut CemBuffer", "error: *mut CemBuffer"],
    settles: ["context: *mut c_void", `settle: ${call.c?.settle}`],
  };
  return (
    `/// # Safety\n/// ${call.rule}; docs/spec/runtime/host.yaml, Lent\n#[unsafe(no_mangle)]\n` +
    `pub unsafe extern "C" fn cem_${name}(${[...params, ...(tail[call.answer] ?? [])].join(", ")}) ` +
    `${out} {\n${body}\n}\n`
  );
};

/** The JNI return type, and the expression that carries `call`'s answer back. */
const RETURNED: Record<Exclude<Answer, "settles">, [string, (run: string) => string]> = {
  unit: ["", (run) => `${run};\nOk(())`],
  failure: ["", (run) => `${run};\nOk(())`],
  count: ["-> jlong", (run) => `Ok(jlong::from(${run}))`],
  flag: ["-> jboolean", (run) => `Ok(${run})`],
  value: ["-> jobject", (run) => `bytes_out(env, &${run})`],
  "text?": ["-> jstring", (run) => `text_out(env, ${run})`],
  unread: ["-> jstring", (run) => `text_out(env, ${run})`],
};

const jniFace = (call: Call, java: NonNullable<Call["java"]>): string => {
  const parts = call.args.map(([n, type]) => JNI[type](n));
  const reads = parts.map(([, read]) => read).join("\n");
  const run = java.run ?? call.run;
  let params = parts.map(([param]) => param);
  let out = "";
  let body: string;
  if (call.answer === "settles") {
    params = [...params, "settled: JObject<'local>"];
    const names = call.args.map(([n]) => n).join(", ");
    const read = call.args.every(([, type]) => type === "handle")
      ? `${reads}\n${run};`
      : `let read = || {\n${reads}\nOk::<_, BridgeError>(${names})\n};\n` +
        `match read() {\nOk(${names}) => ${run},\nErr(error) => settled.send(Err(error.failure())),\n}`;
    body = `let settled = ${java.settle}.map_err(|error| error.marker())?;\n${read}\nOk(())`;
  } else {
    const [returns, carried] = RETURNED[call.answer];
    out = returns;
    const mutable = ["value", "text?", "unread"].includes(call.answer) ? "mut " : "";
    body = `let ${mutable}call = || -> Result<_, BridgeError> {\n${reads}\n${carried(run)}\n};\ncall().map_err(|error| error.marker())`;
  }
  return (
    `/// ${call.rule}; docs/spec/runtime/host.yaml, Direct\n${java.cfg ?? ""}#[unsafe(no_mangle)]\n` +
    `pub extern "system" fn Java_sh_estifanos_convex_embedded_${java.class ?? "host"}_Native_${java.name}<'local>(\n` +
    `mut env: EnvUnowned<'local>,\n_class: JClass<'local>,\n${params.join(",\n")},\n) ${out} {\n` +
    `super::bridge(&mut env, "${java.what}", &mut |env| {\n${body}\n})${out === "" ? ";" : ""}\n}\n`
  );
};

export const faces = (header: string): { c: string; jni: string } => ({
  c:
    `${header}use std::{\n    ffi::{c_char, c_void},\n    panic::{AssertUnwindSafe, catch_unwind},\n};\n\n` +
    "use super::{\n    BridgeError, CemBuffer, CemPlaced, CemSettle, PlaceReply, Settled, borrowed, borrowed_text,\n" +
    "    ffi_result, optional_string, owned_bytes, required_string, write_error,\n};\nuse crate::Host;\n\n" +
    Object.entries(CALLS)
      .map(([name, call]) => cFace(name, call))
      .join("\n"),
  jni:
    `${header}use jni::{\n    EnvUnowned,\n    objects::{JByteBuffer, JClass, JObject, JString},\n` +
    "    sys::{jboolean, jint, jlong, jobject, jstring},\n};\n\n" +
    '#[cfg(target_os = "android")]\nuse super::placed_into;\n' +
    "use super::{\n    BridgeError, bytes_out, direct_bytes, java_string, required, settle_into, store,\n" +
    "    text_out, transfer_op,\n};\nuse crate::Host;\n\n" +
    Object.values(CALLS)
      .flatMap((call) => (call.java === undefined ? [] : [jniFace(call, call.java)]))
      .join("\n"),
});
