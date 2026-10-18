// The gate's WebAssembly modules, each assembled from the text format shown above it.

/** The bytes of a module, from base64. */
const bytes = (base64: string): Uint8Array<ArrayBuffer> =>
  Uint8Array.from(atob(base64), (c) => c.charCodeAt(0));

// (module
//   (func (export "add") (param i32 i32) (result i32) local.get 0 local.get 1 i32.add)
//   (func (export "add64") (param i64 i64) (result i64) local.get 0 local.get 1 i64.add)
//   (func (export "mulf32") (param f32 f32) (result f32) local.get 0 local.get 1 f32.mul)
//   (func (export "divf64") (param f64 f64) (result f64) local.get 0 local.get 1 f64.div)
//   (func (export "pair") (param i32) (result i32 i64) local.get 0 local.get 0 i64.extend_i32_s)
//   (func (export "none"))
//   (func $hidden (result i32) i32.const 7)
//   (func (export "v128") (param v128) (result i32) i32.const 1)
//   (func (export "splat") (param i32) (result i32) local.get 0 i32x4.splat i32x4.extract_lane 3)
//   (export "alias" (func 0))
// )
export const arith = bytes(
  "AGFzbQEAAAABMAlgAn9/AX9gAn5+AX5gAn19AX1gAnx8AXxgAX8Cf35gAABgAAF/YAF7AX9gAX8BfwMKCQABAgMEBQYHCAdGCQNhZGQAAAVhZGQ2NAABBm11bGYzMgACBmRpdmY2NAADBHBhaXIABARub25lAAUEdjEyOAAHBXNwbGF0AAgFYWxpYXMAAApACQcAIAAgAWoLBwAgACABfAsHACAAIAGUCwcAIAAgAaMLBwAgACAArAsCAAsEAEEHCwQAQQELCQAgAP0R/RsDCwAQBG5hbWUBCQEGBmhpZGRlbg==",
);

// (module
//   (import "env" "log" (func $log (param i32 f64 i64)))
//   (import "env" "twice" (func $twice (param i32) (result i32)))
//   (import "env" "memory" (memory 1))
//   (import "env" "table" (table 2 funcref))
//   (import "env" "base" (global $base i32))
//   (import "env" "counter" (global $counter (mut i64)))
//   (func (export "run") (param i32) (result i32)
//     local.get 0 f64.const 1.5 i64.const -5 call $log
//     local.get 0 call $twice global.get $base i32.add)
//   (func (export "bump") global.get $counter i64.const 1 i64.add global.set $counter)
//   (func (export "peek") (param i32) (result i32) local.get 0 i32.load)
//   (export "memory" (memory 0))
//   (export "table" (table 0))
//   (export "base" (global $base))
//   (export "counter" (global $counter))
// )
export const imports = bytes(
  "AGFzbQEAAAABDwNgA398fgBgAX8Bf2AAAAJOBgNlbnYDbG9nAAADZW52BXR3aWNlAAEDZW52Bm1lbW9yeQIAAQNlbnYFdGFibGUBcAACA2VudgRiYXNlA38AA2Vudgdjb3VudGVyA34BAwQDAQIBBzcHA3J1bgACBGJ1bXAAAwRwZWVrAAQGbWVtb3J5AgAFdGFibGUBAARiYXNlAwAHY291bnRlcgMBCiwDGAAgAEQAAAAAAAD4P0J7EAAgABABIwBqCwkAIwFCAXwkAQsHACAAKAIACwAmBG5hbWUBDQIAA2xvZwEFdHdpY2UHEAIABGJhc2UBB2NvdW50ZXI=",
);

// (module
//   (memory (export "memory") 1 4)
//   (data (i32.const 8) "hello")
//   (func (export "grow") (param i32) (result i32) local.get 0 memory.grow)
//   (func (export "size") (result i32) memory.size)
//   (func (export "store") (param i32 i32) local.get 0 local.get 1 i32.store8)
//   (func (export "load") (param i32) (result i32) local.get 0 i32.load8_u)
// )
export const memory = bytes(
  "AGFzbQEAAAABDwNgAX8Bf2AAAX9gAn9/AAMFBAABAgAFBAEBAQQHJwUGbWVtb3J5AgAEZ3JvdwAABHNpemUAAQVzdG9yZQACBGxvYWQAAwofBAYAIABAAAsEAD8ACwkAIAAgAToAAAsHACAALQAACwsLAQBBCAsFaGVsbG8=",
);

// (module
//   (type $v (func))
//   (type $i (func (result i32)))
//   (table 2 funcref)
//   (elem (i32.const 0) $ok)
//   (memory 1)
//   (func $ok)
//   (func (export "unreachable") unreachable)
//   (func (export "oob") (result i32) i32.const 70000 i32.load)
//   (func (export "div") (param i32 i32) (result i32) local.get 0 local.get 1 i32.div_s)
//   (func (export "rem") (param i32 i32) (result i32) local.get 0 local.get 1 i32.rem_u)
//   (func (export "trunc") (param f64) (result i32) local.get 0 i32.trunc_f64_s)
//   (func (export "indirect") (param i32) local.get 0 call_indirect (type $v))
//   (func (export "mismatch") (result i32) i32.const 0 call_indirect (type $i))
//   (func $deep (export "deep") (param i32) (result i32)
//     local.get 0 i32.eqz if (result i32) i32.const 0 else local.get 0 i32.const 1 i32.sub call $deep i32.const 1 i32.add end)
//   (func $forever (export "recurse") call $forever)
// )
export const traps = bytes(
  "AGFzbQEAAAABHAZgAABgAAF/YAJ/fwF/YAF8AX9gAX8AYAF/AX8DCwoAAAECAgMEAQUABAQBcAACBQMBAAEHUAkLdW5yZWFjaGFibGUAAQNvb2IAAgNkaXYAAwNyZW0ABAV0cnVuYwAFCGluZGlyZWN0AAYIbWlzbWF0Y2gABwRkZWVwAAgHcmVjdXJzZQAJCQcBAEEACwEAClMKAgALAwAACwkAQfCiBCgCAAsHACAAIAFtCwcAIAAgAXALBQAgAKoLBwAgABEAAAsHAEEAEQEACxUAIABFBH9BAAUgAEEBaxAIQQFqCwsEABAJCwAkBG5hbWUBFAMAAm9rCARkZWVwCQdmb3JldmVyBAcCAAF2AQFp",
);

// (module
//   (func (export "spin") (loop $l br $l))
//   (func (export "count") (param i32) (result i32) (local i32)
//     (loop $l local.get 1 i32.const 1 i32.add local.set 1 local.get 1 local.get 0 i32.lt_u br_if $l) local.get 1)
// )
export const loop = bytes(
  "AGFzbQEAAAABCQJgAABgAX8BfwMDAgABBxACBHNwaW4AAAVjb3VudAABCiECBwADQAwACwsXAQF/A0AgAUEBaiEBIAEgAEkNAAsgAQsAEgRuYW1lAwsCAAEAAWwBAQABbA==",
);

// (module
//   (import "env" "outer" (func $outer (param i32) (result i32)))
//   (func (export "start") (param i32) (result i32) local.get 0 call $outer i32.const 1 i32.add)
//   (func (export "inner") (param i32) (result i32) local.get 0 i32.const 10 i32.mul)
// )
export const reenter = bytes(
  "AGFzbQEAAAABBgFgAX8BfwINAQNlbnYFb3V0ZXIAAAMDAgAABxECBXN0YXJ0AAEFaW5uZXIAAgoTAgkAIAAQAEEBagsHACAAQQpsCwAPBG5hbWUBCAEABW91dGVy",
);

// (module
//   (table (export "table") 3 10 funcref)
//   (elem (i32.const 0) $a $b)
//   (func $a (export "a") (result i32) i32.const 1)
//   (func $b (result i32) i32.const 2)
//   (type $r (func (result i32)))
//   (func (export "call") (param i32) (result i32) local.get 0 call_indirect (type $r))
//   (func (export "get") (param i32) (result funcref) local.get 0 table.get 0)
// )
export const table = bytes(
  "AGFzbQEAAAABDwNgAAF/YAF/AX9gAX8BcAMFBAAAAQIEBQFwAQMKBxoEBXRhYmxlAQABYQAABGNhbGwAAgNnZXQAAwkIAQBBAAsCAAEKGgQEAEEBCwQAQQILBwAgABEAAAsGACAAJQALABQEbmFtZQEHAgABYQEBYgQEAQABcg==",
);

// (module
//   (import "env" "hello" (func $hello (param i32)))
//   (global $g (mut i32) (i32.const 0))
//   (func $init i32.const 42 call $hello i32.const 5 global.set $g)
//   (start $init)
//   (func (export "g") (result i32) global.get $g)
// )
export const start = bytes(
  "AGFzbQEAAAABDANgAX8AYAAAYAABfwINAQNlbnYFaGVsbG8AAAMDAgECBgYBfwFBAAsHBQEBZwACCAEBChECCgBBKhAAQQUkAAsEACMACwAbBG5hbWUBDgIABWhlbGxvAQRpbml0BwQBAAFn",
);

// (module (func $s unreachable) (start $s))
export const starttrap = bytes("AGFzbQEAAAABBAFgAAADAgEACAEACgUBAwAACwALBG5hbWUBBAEAAXM=");

// (module
//   (@custom "note" "first")
//   (@custom "note" (after func) "second")
//   (@custom "other" "x")
//   (func (export "f"))
// )
export const custom = bytes(
  "AGFzbQEAAAABBAFgAAADAgEAAAsEbm90ZXNlY29uZAcFAQFmAAAKBAECAAsACgRub3RlZmlyc3QABwVvdGhlcng=",
);

// (module
//   (func (export "same") (param externref) (result externref) local.get 0)
//   (func (export "fn") (param funcref) (result funcref) local.get 0)
//   (func (export "isnull") (param externref) (result i32) local.get 0 ref.is_null)
//   (global (export "g") (mut externref) (ref.null extern))
// )
export const refs = bytes(
  "AGFzbQEAAAABEANgAW8Bb2ABcAFwYAFvAX8DBAMAAQIGBgFvAdBvCwcaBARzYW1lAAACZm4AAQZpc251bGwAAgFnAwAKEQMEACAACwQAIAALBQAgANEL",
);

// (module
//   (global (export "i") (mut i32) (i32.const 3))
//   (global (export "l") (mut i64) (i64.const 9007199254740993))
//   (global (export "c") f32 (f32.const 1.1))
//   (func (export "read") (result i32) global.get 0)
// )
export const globals = bytes(
  "AGFzbQEAAAABBQFgAAF/AwIBAAYaA38BQQMLfgFCgYCAgICAgBALfQBDzcyMPwsHFAQBaQMAAWwDAQFjAwIEcmVhZAAACgYBBAAjAAs=",
);

// (module (memory 1) (data (i32.const 65535) "ab"))
export const segment = bytes("AGFzbQEAAAAFAwEAAQsKAQBB//8DCwJhYg==");

// (module (import "env" "mem" (memory 2 3)) (import "env" "f" (func (param i32))) (import "env" "t" (table 1 funcref)) (import "env" "g" (global i64)))
export const needs = bytes(
  "AGFzbQEAAAABBQFgAX8AAigEA2VudgNtZW0CAQIDA2VudgFmAAADZW52AXQBcAABA2VudgFnA34A",
);

// (module (table 1 funcref) (func $f) (elem (i32.const 1) $f))
export const elements = bytes(
  "AGFzbQEAAAABBAFgAAADAgEABAQBcAABCQcBAEEBCwEACgQBAgALAAsEbmFtZQEEAQABZg==",
);

// (module (memory 1) (data "passive") (data (i32.const 70000) "x"))
export const passive = bytes("AGFzbQEAAAAFAwEAAQsSAgEHcGFzc2l2ZQBB8KIECwF4");

// (module (import "env" "at" (global i32)) (import "env" "m" (memory 1)) (data (global.get 0) "ab"))
export const offsets = bytes("AGFzbQEAAAACFAIDZW52AmF0A38AA2VudgFtAgABCwgBACMACwJhYg==");

// (module
//   (import "env" "f" (func $f (param i32) (result i32)))
//   (table (export "table") 3 funcref)
//   (elem (i32.const 0) $f $g $h)
//   (func $g (export "g") (result i32) i32.const 2)
//   (func $h (result i32) i32.const 3)
//   (export "f" (func $f))
// )
export const reexport = bytes(
  "AGFzbQEAAAABCgJgAX8Bf2AAAX8CCQEDZW52AWYAAAMDAgEBBAQBcAADBxEDBXRhYmxlAQABZwABAWYAAAkJAQBBAAsDAAECCgsCBABBAgsEAEEDCwARBG5hbWUBCgMAAWYBAWcCAWg=",
);

// (module
//   (import "env" "cb" (func $cb))
//   (memory (export "memory") 1)
//   (func (export "grow") (param i32) (result i32) local.get 0 memory.grow)
//   (func (export "growThenCall") (result i32)
//     i32.const 1 memory.grow drop
//     i32.const 70000 i32.const 5 i32.store8
//     call $cb
//     i32.const 70000 i32.load8_u)
//   (func (export "callThenLoad") (result i32)
//     call $cb
//     i32.const 140000 i32.load8_u)
// )
export const grower = bytes(
  "AGFzbQEAAAABDQNgAABgAX8Bf2AAAX8CCgEDZW52AmNiAAADBAMBAgIFAwEAAQcvBAZtZW1vcnkCAARncm93AAEMZ3Jvd1RoZW5DYWxsAAIMY2FsbFRoZW5Mb2FkAAMKLgMGACAAQAALGQBBAUAAGkHwogRBBToAABAAQfCiBC0AAAsLABAAQeDFCC0AAAsADARuYW1lAQUBAAJjYg==",
);
