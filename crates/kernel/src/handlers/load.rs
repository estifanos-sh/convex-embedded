//! docs/spec/runtime/kernel.yaml, Rooted, Opened, Installed; docs/spec/runtime/handlers.yaml, Touched, Skew

use binding::{Failure, RemoteOptions};
use runtime::Now;
use value::Time;

use super::session::Fault;

/// docs/spec/runtime/kernel.yaml, Rooted; docs/spec/runtime/pack/signature.yaml, Unsigned
#[derive(Clone)]
pub(crate) struct Root {
    pub(crate) manifest: String,
    #[cfg_attr(
        target_arch = "wasm32",
        expect(dead_code, reason = "docs/spec/runtime/kernel.yaml, Rooted")
    )]
    pub(crate) icu: Option<String>,
    pub(crate) key: Option<pack::Key>,
    /// docs/spec/runtime/kernel.yaml, Rooted
    pub(crate) cache: Option<String>,
}

impl Root {
    /// docs/spec/runtime/kernel.yaml, Rooted
    pub(crate) fn new(
        manifest: String,
        icu: Option<String>,
        key: Option<&str>,
        cache: Option<String>,
    ) -> Result<Self, Failure> {
        let key = key
            .map(|hex| pack::Key::decode(hex).ok_or_else(unkeyed))
            .transpose()?;
        Ok(Self {
            manifest,
            icu,
            key,
            cache,
        })
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unkeyed() -> Failure {
    definition("the application's pack key is not an Ed25519 public key in hexadecimal")
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub(super) fn definition(message: &str) -> Failure {
    Failure::coded("EMBEDDED_DEFINITION", message)
}

#[cfg(unix)]
#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn refused(error: &pack::Error) -> Failure {
    Failure::coded(error.code(), error.to_string())
}

/// docs/spec/runtime/kernel.yaml, Rooted
pub(super) fn installed(root: &Root) -> Result<pack::Installed, pack::Error> {
    let opened = opened(root)?;
    if let Some(key) = &root.key {
        opened.manifest().verify(key)?;
    }
    Ok(opened)
}

fn opened(root: &Root) -> Result<pack::Installed, pack::Error> {
    #[cfg(unix)]
    let (place, root) = {
        let (folder, file) = pack::Folder::of(&root.manifest)?;
        let folder = match &root.icu {
            Some(icu) => {
                let section = pack::Section::new("icu", runtime::ICU, 0)
                    .ok_or_else(|| pack::Error::Malformed("icu".to_owned()))?;
                folder.with(section.file(), icu)
            }
            None => folder,
        };
        (std::rc::Rc::new(folder), file)
    };
    #[cfg(target_arch = "wasm32")]
    let (place, root) = (
        std::rc::Rc::new(storage::opfs::Folder),
        root.manifest.clone(),
    );
    pack::Installed::open(place, &root, &runtime::ENGINE)
}

/// docs/spec/runtime/kernel.yaml, Rooted
#[cfg(unix)]
pub struct Placed {
    pub root: String,
    pub graph: String,
    pub schema: String,
    pub store: Vec<u8>,
}

/// docs/spec/runtime/kernel.yaml, Rooted
#[cfg(unix)]
pub fn place(origin: &dyn pack::Origin, dir: &str) -> Result<Placed, Failure> {
    let install = pack::Install::open(dir).map_err(|error| refused(&error))?;
    install
        .place(origin, &runtime::ENGINE)
        .map_err(|error| refused(&error))?;
    mapped(&install.root().to_string_lossy())
}

/// docs/spec/runtime/kernel.yaml, Rooted; docs/spec/runtime/pack/place.yaml, Placed
#[cfg(unix)]
pub fn mapped(root: &str) -> Result<Placed, Failure> {
    let bundled = Root {
        manifest: root.to_owned(),
        icu: None,
        key: None,
        cache: None,
    };
    let mut pack = opened(&bundled).map_err(|error| refused(&error))?;
    let (graph, schema) = (pack.manifest().graph.hex(), pack.manifest().schema.hex());
    let store = pack::Name::decode(STORE_SCHEMA)
        .ok_or_else(|| pack::Error::Malformed(STORE_SCHEMA.to_owned()))
        .and_then(|name| pack::Pack::read(&mut pack, &name))
        .map_err(|error| refused(&error))?
        .to_vec();
    Ok(Placed {
        root: bundled.manifest,
        graph,
        schema,
        store,
    })
}

/// docs/spec/runtime/kernel.yaml, Rooted
const STORE_SCHEMA: &str = "app/schema";

fn words(error: &dyn std::fmt::Display) -> Failure {
    definition(&error.to_string())
}

/// docs/spec/runtime/kernel.yaml, Installed; docs/spec/runtime/handlers.yaml, Touched
pub(crate) fn trial(
    root: &Root,
    now: Time,
    opened: Option<&[u8]>,
) -> Result<Option<String>, Failure> {
    let pack = installed(root).map_err(|error| words(&error))?;
    let digest = pack.manifest().digest().hex();
    if opened == Some(digest.as_bytes()) {
        return Ok(None);
    }
    #[cfg(feature = "counters")]
    let _phase = storage::Phase::enter("engine trial");
    runtime::Engine::open(pack, Now::from(now), [0; 16]).map_err(|error| words(&error))?;
    Ok(Some(digest))
}

/// docs/spec/runtime/kernel.yaml, Rooted; docs/spec/fields/sealed.yaml, Call
pub(crate) fn pack_schema(root: &Root) -> Result<Option<binding::Schema>, Failure> {
    let name = pack::Name::decode(STORE_SCHEMA)
        .ok_or_else(|| words(&pack::Error::Malformed(STORE_SCHEMA.to_owned())))?;
    let mut pack = installed(root).map_err(|error| words(&error))?;
    let bytes = pack::Pack::read(&mut pack, &name).map_err(|error| words(&error))?;
    if bytes.is_empty() {
        return Ok(None);
    }
    let mut reader = value::Reader::new(&bytes);
    let schema = binding::Schema::decode(&mut reader).map_err(Failure::from)?;
    reader.finish().map_err(Failure::from)?;
    Ok(Some(schema))
}

/// docs/spec/runtime/handlers.yaml, Skew
pub(super) fn skewed(schema: &str, graph: &str, options: &RemoteOptions) -> Result<(), Failure> {
    if schema == options.schema_hash && graph == options.module_graph_hash {
        return Ok(());
    }
    Err(definition(
        "the pack installed is not the build the replication options name",
    ))
}

/// docs/spec/runtime/kernel.yaml, Opened; docs/spec/runtime/handlers.yaml, Touched
pub(super) enum Script {
    /// docs/spec/runtime/kernel.yaml, Opened
    Placed {
        root: Root,
        seed: [u8; 16],
    },
    Open(runtime::Engine),
    /// docs/spec/runtime/kernel.yaml, Opened
    Refused(Failure),
}

impl Script {
    /// docs/spec/runtime/kernel.yaml, Opened
    pub(super) fn open(&mut self, now: Now) -> Result<&mut runtime::Engine, Fault> {
        match self {
            Self::Placed { root, seed } => {
                #[cfg(feature = "counters")]
                let _phase = storage::Phase::enter("engine open");
                let opened = installed(root)
                    .map_err(|error| words(&error))
                    .and_then(|pack| {
                        runtime::Engine::open(pack, now, *seed).map_err(|error| words(&error))
                    });
                *self = match opened {
                    Ok(engine) => Self::Open(engine),
                    Err(failure) => Self::Refused(failure),
                };
                self.open(now)
            }
            Self::Open(engine) => Ok(engine),
            Self::Refused(failure) => Err(Box::new(failure.clone())),
        }
    }

    pub(super) const fn engine(&self) -> Option<&runtime::Engine> {
        match self {
            Self::Open(engine) => Some(engine),
            Self::Placed { .. } | Self::Refused(_) => None,
        }
    }
}
