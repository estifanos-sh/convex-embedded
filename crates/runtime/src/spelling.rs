//! docs/spec/runtime/engine.yaml, Returned

use std::ffi::CStr;

use crate::sys::JSClassID;
use crate::value::{Atom, Context, Held, Thrown};

/// docs/spec/runtime/engine.yaml, Encoded, Returned
#[cold]
#[optimize(size)]
#[inline(never)]
fn unproxied<'c>(value: &Held<'c>) -> Result<Held<'c>, Thrown> {
    let mut at = value.dup();
    while at.is_proxy() {
        at = at.proxy_target()?;
    }
    Ok(at)
}

/// docs/spec/runtime/engine.yaml, Returned
const NAMES: [&str; 12] = [
    "Uint8ClampedArray",
    "Int8Array",
    "Uint8Array",
    "Int16Array",
    "Uint16Array",
    "Int32Array",
    "Uint32Array",
    "BigInt64Array",
    "BigUint64Array",
    "Float16Array",
    "Float32Array",
    "Float64Array",
];

/// docs/spec/runtime/engine.yaml, Returned
pub(crate) struct Speller {
    object_text: Held<'static>,
    error_text: Held<'static>,
    function_text: Held<'static>,
    error_prototype: Held<'static>,
    tag: Option<Atom<'static>>,
    wrappers: [(JSClassID, &'static str); 5],
}

/// docs/spec/runtime/engine.yaml, Returned
pub(crate) struct Read<'c> {
    pub(crate) name: String,
    pub(crate) message: String,
    /// docs/spec/errors/codes.yaml, Rethrown
    pub(crate) carrier: Held<'c>,
    pub(crate) stack: String,
    pub(crate) data: Held<'c>,
}

impl Speller {
    /// docs/spec/runtime/engine.yaml, Returned
    pub(crate) fn open(ctx: &Context, global: &Held<'_>) -> Self {
        let text = |name: &CStr| {
            global
                .property(name)
                .property(c"prototype")
                .property(c"toString")
                .keep()
        };
        let class = |primitive: Result<Held<'_>, Thrown>, name: &'static str| {
            let wrapped = primitive.and_then(|primitive| primitive.to_object());
            (wrapped.map_or_default(|wrapped| wrapped.class_id()), name)
        };
        Self {
            object_text: text(c"Object"),
            error_text: text(c"Error"),
            function_text: text(c"Function"),
            error_prototype: global.property(c"Error").property(c"prototype").keep(),
            tag: ctx
                .atom_of(&global.property(c"Symbol").property(c"toStringTag"))
                .map(Atom::keep),
            wrappers: [
                class(Ok(ctx.number(0.0)), "Number"),
                class(ctx.string(""), "String"),
                class(Ok(ctx.boolean(true)), "Boolean"),
                class(ctx.bigint(0), "BigInt"),
                class(ctx.symbol(), "Symbol"),
            ],
        }
    }

    /// docs/spec/runtime/engine.yaml, Returned
    fn erroneous(&self, value: &Held<'_>) -> bool {
        let mut at = value.dup();
        while at.is_object() && !at.is_proxy() {
            at = at.prototype();
            if at.strict_equals(&self.error_prototype) {
                return true;
            }
        }
        false
    }

    /// docs/spec/runtime/engine.yaml, Returned
    pub(crate) fn read<'c>(
        &self,
        ctx: &'c Context,
        thrown: &Held<'c>,
        decoded: &Held<'_>,
        built: bool,
    ) -> Read<'c> {
        self.extracted(ctx, thrown, decoded, built)
            .unwrap_or_else(|| Read {
                name: String::new(),
                message: self.described(ctx, thrown),
                carrier: ctx.undefined(),
                stack: String::new(),
                data: ctx.undefined(),
            })
    }

    /// docs/spec/runtime/engine.yaml, Returned
    fn extracted<'c>(
        &self,
        ctx: &'c Context,
        thrown: &Held<'c>,
        decoded: &Held<'_>,
        built: bool,
    ) -> Option<Read<'c>> {
        if !self.erroneous(thrown) {
            return None;
        }
        let name = texted_or(&thrown.property(c"name"), "Error");
        let carrier = thrown.property(c"message");
        let message = texted_or(&carrier, "");
        let stack = thrown.property(c"stack");
        if !stack.is_string() && !built {
            return None;
        }
        let stack = string(&stack).unwrap_or_default();
        let tagged = ctx
            .atom_of(&thrown.property(c"ConvexErrorSymbol"))
            .is_some_and(|key| {
                thrown.get_atom(&key).map_or_else(
                    |Thrown| {
                        ctx.swallow();
                        false
                    },
                    |flag| flag.is_true(),
                )
            });
        let data = if tagged {
            let serialized = thrown.property(c"data");
            let data = if serialized.is_string() {
                decoded
                    .call(&ctx.undefined(), [&serialized])
                    .map(|data| ctx.dup(&data))
            } else if built {
                Ok(serialized)
            } else {
                Err(Thrown)
            };
            let Ok(data) = data else {
                ctx.swallow();
                return None;
            };
            data
        } else {
            ctx.undefined()
        };
        Some(Read {
            name,
            message,
            carrier,
            stack,
            data,
        })
    }

    /// docs/spec/runtime/engine.yaml, Returned
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn described(&self, ctx: &Context, thrown: &Held<'_>) -> String {
        let Ok(receiver) = unproxied(thrown) else {
            ctx.swallow();
            return "null".to_owned();
        };
        self.receiver(&receiver)
    }

    fn receiver(&self, receiver: &Held<'_>) -> String {
        if !receiver.is_object() {
            return (!receiver.is_undefined())
                .then(|| receiver.text())
                .flatten()
                .map_or_else(String::new, |text| text.str().to_owned());
        }
        if receiver.is_function() {
            return self.source(receiver);
        }
        let to_string = named(receiver, "toString");
        let error = receiver.is_error() || to_string.strict_equals(&self.error_text);
        let object = to_string.strict_equals(&self.object_text);
        if error {
            let name = string(&named(receiver, "name")).unwrap_or_default();
            let message = string(&named(receiver, "message")).unwrap_or_default();
            return match (name.is_empty(), message.is_empty()) {
                (true, _) => message,
                (false, true) => name,
                (false, false) => format!("{name}: {message}"),
            };
        }
        if object {
            let constructor = named(receiver, "constructor");
            if constructor.is_function()
                && let Some(name) = string(&named(&constructor, "name"))
                && !name.is_empty()
            {
                return format!("#<{name}>");
            }
        }
        match self
            .tag
            .as_ref()
            .map(|tag| data(receiver, tag))
            .filter(Held::is_string)
        {
            Some(tag) => format!("[object {}]", string(&tag).unwrap_or_default()),
            None => format!("[object {}]", self.class(receiver)),
        }
    }

    /// docs/spec/runtime/engine.yaml, Returned
    fn class(&self, receiver: &Held<'_>) -> &'static str {
        let typed = receiver.typed_array_type();
        if let Some(name) = usize::try_from(typed).ok().and_then(|at| NAMES.get(at)) {
            return name;
        }
        let class = receiver.class_id();
        if let Some((_, name)) = self.wrappers.iter().find(|(held, _)| *held == class) {
            return name;
        }
        [
            (receiver.is_array(), "Array"),
            (receiver.is_array_buffer(), "ArrayBuffer"),
            (receiver.is_date(), "Date"),
            (receiver.is_error(), "Error"),
            (receiver.is_map(), "Map"),
            (receiver.is_set(), "Set"),
            (receiver.is_regexp(), "RegExp"),
            (receiver.is_weak_map(), "WeakMap"),
            (receiver.is_weak_set(), "WeakSet"),
        ]
        .into_iter()
        .find_map(|(is, name)| is.then_some(name))
        .unwrap_or("Object")
    }

    /// docs/spec/runtime/engine.yaml, Returned
    fn source(&self, function: &Held<'_>) -> String {
        let Ok(source) = self.function_text.call(function, []) else {
            function.ctx().swallow();
            return String::new();
        };
        let source = string(&source).unwrap_or_default();
        let units: Vec<u16> = source.encode_utf16().collect();
        match (
            units.get(..111),
            units.len().checked_sub(2).and_then(|at| units.get(at..)),
        ) {
            (Some(head), Some(tail)) if units.len() > 128 => format!(
                "{}...<omitted>...{}",
                String::from_utf16_lossy(head),
                String::from_utf16_lossy(tail)
            ),
            _ => source,
        }
    }
}

/// docs/spec/runtime/engine.yaml, Returned
fn texted_or(value: &Held<'_>, absent: &str) -> String {
    (!value.is_undefined() && !value.is_symbol())
        .then(|| value.text())
        .flatten()
        .map_or_else(
            || absent.to_owned(),
            |text| String::from_utf8_lossy(text.bytes()).into_owned(),
        )
}

/// docs/spec/runtime/engine.yaml, Returned
fn named<'c>(object: &Held<'c>, name: &str) -> Held<'c> {
    let ctx = object.ctx();
    ctx.atom(name)
        .map_or_else(|| ctx.undefined(), |atom| data(object, &atom))
}

/// docs/spec/runtime/engine.yaml, Returned
fn data<'c>(object: &Held<'c>, atom: &Atom<'_>) -> Held<'c> {
    let ctx = object.ctx();
    let mut at = object.dup();
    loop {
        if !at.is_object() || at.is_proxy() {
            return ctx.undefined();
        }
        match at.own_property(atom) {
            Err(Thrown) => {
                ctx.swallow();
                return ctx.undefined();
            }
            Ok(Some(value)) => return value,
            Ok(None) => at = at.prototype(),
        }
    }
}

/// docs/spec/runtime/engine.yaml, Returned
pub(crate) fn string(value: &Held<'_>) -> Option<String> {
    let text = value.lent_string()?;
    std::str::from_utf8(text.bytes()).ok().map(str::to_owned)
}
