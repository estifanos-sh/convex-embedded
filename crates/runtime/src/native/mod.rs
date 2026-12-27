//! docs/spec/runtime/engine.yaml, Natives

use std::ffi::{CStr, c_int};

use icu::Icu;

use crate::engine::{self, Abort, State};
use crate::value::{Args, Context, Held, Lent, Text, Thrown, Unbytes};

/// docs/spec/runtime/engine.yaml, Natives
#[derive(Debug)]
pub(crate) enum Fault {
    Type(String),
    Range(String),
    Syntax(String),
    Error(String),
    /// docs/spec/runtime/engine.yaml, Natives
    Dom(&'static str, String),
    /// docs/spec/runtime/engine.yaml, Natives
    Thrown,
    /// docs/spec/runtime/engine.yaml, Natives, Ended
    Failed(Abort),
    /// docs/spec/runtime/engine.yaml, Natives, Ended
    Exceeded(&'static str),
}

impl Fault {
    /// docs/spec/runtime/engine.yaml, Natives, Ended
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) fn device(code: &'static str, message: String) -> Self {
        Self::Failed(Abort {
            code: Some(code),
            message,
        })
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) fn kind(message: &str) -> Self {
        Self::Type(message.to_owned())
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) fn range(message: &str) -> Self {
        Self::Range(message.to_owned())
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) fn dom(name: &'static str, message: &str) -> Self {
        Self::Dom(name, message.to_owned())
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) fn throw(self, ctx: &Context) -> Thrown {
        match self {
            Self::Type(message) => ctx.throw_type(&message),
            Self::Range(message) => ctx.throw_range(&message),
            Self::Syntax(message) => ctx.throw_syntax(&message),
            Self::Error(message) => ctx.throw_plain(&message),
            Self::Dom(name, message) => ctx.throw_dom(name, &message),
            Self::Thrown => Thrown,
            Self::Failed(ending) => run::fail(ctx, ending),
            Self::Exceeded(message) => run::exceed(ctx, message),
        }
    }
}

impl From<Thrown> for Fault {
    fn from(Thrown: Thrown) -> Self {
        Self::Thrown
    }
}

impl From<Unbytes> for Fault {
    fn from(unbytes: Unbytes) -> Self {
        match unbytes {
            Unbytes::Kind => Self::kind("a native takes an ArrayBuffer or a typed array"),
            Unbytes::Thrown => Self::Thrown,
        }
    }
}

/// docs/spec/runtime/engine.yaml, Natives
pub(crate) type Native = for<'c> fn(&mut Call<'c>) -> Result<Held<'c>, Fault>;

/// docs/spec/runtime/engine.yaml, Natives
pub(crate) struct Entry {
    pub(crate) name: &'static CStr,
    pub(crate) length: c_int,
    pub(crate) native: Native,
}

pub(crate) const fn entry(name: &'static CStr, length: c_int, native: Native) -> Entry {
    Entry {
        name,
        length,
        native,
    }
}

/// docs/spec/runtime/engine.yaml, Natives
pub(crate) struct Module {
    pub(crate) name: &'static CStr,
    pub(crate) entries: &'static [Entry],
}

mod clock;
pub(crate) mod context;
mod crypto;
mod intl;
mod module;
mod random;
mod run;
pub(crate) mod shim;
mod text;
mod url;

/// docs/spec/runtime/engine.yaml, Natives
const MODULES: &[Module] = &[
    Module {
        name: c"clock",
        entries: clock::ENTRIES,
    },
    Module {
        name: c"random",
        entries: random::ENTRIES,
    },
    Module {
        name: c"run",
        entries: run::ENTRIES,
    },
    Module {
        name: c"context",
        entries: context::ENTRIES,
    },
    Module {
        name: c"text",
        entries: text::ENTRIES,
    },
    Module {
        name: c"url",
        entries: url::ENTRIES,
    },
    Module {
        name: c"crypto",
        entries: crypto::ENTRIES,
    },
    Module {
        name: c"intl",
        entries: intl::ENTRIES,
    },
    Module {
        name: c"shim",
        entries: shim::ENTRIES,
    },
    Module {
        name: c"module",
        entries: module::ENTRIES,
    },
    Module {
        name: c"port",
        entries: engine::PORT,
    },
    Module {
        name: c"math",
        entries: random::MATH,
    },
    Module {
        name: c"date",
        entries: clock::DATE,
    },
];

/// docs/spec/runtime/engine.yaml, Natives
const SHIMMED: usize = MODULES.len() - 3;

/// docs/spec/runtime/engine.yaml, Natives
pub(crate) struct Natives {
    pub(crate) text: text::State,
    pub(crate) intl: Icu,
    pub(crate) temporal: intl::TemporalState,
    pub(crate) shim: shim::State,
}

impl Natives {
    /// docs/spec/runtime/engine.yaml, Freed
    pub(crate) fn close(&mut self) {
        let Self {
            text: _,
            intl: _,
            temporal: _,
            shim,
        } = self;
        shim.close();
    }

    /// docs/spec/runtime/engine.yaml, Natives; docs/spec/runtime/intl.yaml, Untouched
    pub(crate) fn open(entries: Box<dyn ::pack::Pack>, chunks: Box<dyn ::pack::Pack>) -> Self {
        Self {
            text: text::State::default(),
            intl: Icu::open(entries),
            temporal: intl::TemporalState::default(),
            shim: shim::State::open(chunks),
        }
    }
}

/// docs/spec/runtime/engine.yaml, Natives
pub(crate) struct Call<'c> {
    pub(crate) ctx: &'c Context,
    args: Args<'c>,
}

impl<'c> Call<'c> {
    /// docs/spec/runtime/engine.yaml, Natives
    pub(crate) fn state(&mut self) -> &mut State {
        self.ctx.state()
    }

    /// docs/spec/runtime/engine.yaml, Natives
    pub(crate) fn arg(&self, at: usize) -> Lent<'c> {
        self.args.get(at)
    }

    /// docs/spec/runtime/engine.yaml, Natives
    pub(crate) fn string_arg(&self, at: usize) -> Result<Lent<'c>, Fault> {
        let value = self.arg(at);
        if !value.is_string() {
            return Err(Fault::kind("a native takes a string argument"));
        }
        Ok(value)
    }

    /// docs/spec/runtime/engine.yaml, Natives
    pub(crate) fn text(&self, at: usize) -> Result<Text<'c>, Fault> {
        self.string_arg(at)?.text().ok_or(Fault::Thrown)
    }

    pub(crate) fn number(&self, at: usize) -> Result<f64, Fault> {
        Ok(self.arg(at).to_number()?)
    }

    pub(crate) fn boolean(&self, at: usize) -> bool {
        self.arg(at).truthy()
    }

    /// docs/spec/runtime/engine.yaml, Natives, Freed
    pub(crate) fn bytes(&self, at: usize) -> Result<&'c [u8], Fault> {
        Ok(self.args.bytes(at)?)
    }
}

/// docs/spec/runtime/engine.yaml, Natives
pub(crate) fn install(ctx: &Context, global: &Held<'_>) -> Result<(), Thrown> {
    let natives = ctx.object()?;
    for (at, module) in MODULES.iter().enumerate().take(SHIMMED) {
        natives.define(module.name, functions(ctx, at, module)?);
    }
    global.define(c"__native", natives);
    Ok(())
}

/// docs/spec/runtime/engine.yaml, Natives
pub(crate) fn object<'c>(ctx: &'c Context, name: &CStr) -> Result<Held<'c>, Thrown> {
    match MODULES
        .iter()
        .enumerate()
        .find(|(_, module)| module.name == name)
    {
        Some((at, module)) => functions(ctx, at, module),
        None => ctx.object(),
    }
}

fn functions<'c>(ctx: &'c Context, at: usize, module: &Module) -> Result<Held<'c>, Thrown> {
    let object = ctx.object()?;
    for (index, entry) in module.entries.iter().enumerate() {
        // docs/spec/runtime/engine.yaml, Natives
        let magic = c_int::try_from((at << 8) | index).unwrap_or(c_int::MAX);
        object.define(entry.name, ctx.native(entry.name, entry.length, magic)?);
    }
    Ok(object)
}

/// docs/spec/runtime/engine.yaml, Natives
pub(crate) fn entered<'c>(
    ctx: &'c Context,
    args: Args<'c>,
    magic: c_int,
) -> Result<Held<'c>, Thrown> {
    let magic = usize::try_from(magic).unwrap_or(usize::MAX);
    let Some(entry) = MODULES
        .get(magic >> 8)
        .and_then(|module| module.entries.get(magic & 0xff))
    else {
        return Err(Fault::kind("no such native").throw(ctx));
    };
    (entry.native)(&mut Call { ctx, args }).map_err(|fault| fault.throw(ctx))
}
