//! `floor <manifest> [dir]`: what a native host's process is charged for one store, stage by
//! stage, as a native host drives its core: the store opened, its schema set up, the pack whose
//! manifest is `manifest` installed (the engine warm, idle), then a first mutation and a first
//! query. Each stage prints the kernel's `phys_footprint` (what jetsam reads on iOS) and its peak,
//! as `/usr/bin/footprint` reads them, and the counting allocator's live and peak bytes; with
//! `FLOOR_JSON=<dir>` it also writes each stage's `footprint` region breakdown there, and with
//! `FLOOR_PAUSE=<stage>,...` it waits for a line on stdin after those stages, for `heap` or
//! `vmmap` to read the process.
#![expect(
    clippy::exit,
    reason = "a harness that cannot drive its core ends with the code its caller reads"
)]

use std::ffi::{c_char, c_int, c_void, CStr};
use std::path::Path;
use std::process::{Command, ExitCode};

use binding::{CallKind, CallRequest, CoreInput, Stand};
use device::{Core, Time};
use pack::{Name, Pack};
use value::{Object, Value};

const WALL_MS: f64 = 1_792_238_400_000.0;

fn fail(what: &str, error: &str) -> ! {
    eprintln!("floor: {what}: {error}");
    std::process::exit(2);
}

struct Stages {
    json: Option<String>,
    last: i64,
    /// When the stage being marked began: footprint's own reads are outside every stage's time.
    began: std::time::Instant,
}

impl Stages {
    fn mark(&mut self, stage: &str) {
        let took = self.began.elapsed();
        let pid = std::process::id().to_string();
        if let Some(dir) = &self.json {
            let file = format!("{dir}/{stage}.footprint.json");
            Command::new("/usr/bin/footprint")
                .args(["-j", &file, "-w", &pid])
                .output()
                .unwrap_or_else(|error| fail("footprint", &error.to_string()));
        }
        let text = Command::new("/usr/bin/footprint")
            .args(["--noCategories", "-f", "bytes", &pid])
            .output()
            .map_or_else(
                |error| fail("footprint", &error.to_string()),
                |out| String::from_utf8_lossy(&out.stdout).into_owned(),
            );
        let field = |name: &str| {
            text.lines()
                .find_map(|line| line.trim().strip_prefix(name))
                .and_then(|rest| rest.trim().trim_end_matches(" B").parse::<i64>().ok())
                .unwrap_or(-1)
        };
        let footprint = field("phys_footprint:");
        let peak = field("phys_footprint_peak:");
        let usage = crate::HEAP.process();
        #[expect(
            clippy::cast_precision_loss,
            reason = "a process's bytes stay far below 2^52, where an f64 is exact"
        )]
        let mib = |bytes: i64| bytes as f64 / 1_048_576.0;
        println!(
            "{stage:<10} {:8.2} ms  footprint {:8.2} MiB (+{:6.2})  peak {:8.2}  heap live {:7.2} peak {:7.2} \
             allocated {:8.2} blocks {}",
            took.as_secs_f64() * 1000.0,
            mib(footprint),
            mib(footprint - self.last),
            mib(peak),
            mib(usage.live),
            mib(i64::try_from(usage.peak).unwrap_or(i64::MAX)),
            mib(i64::try_from(usage.allocated).unwrap_or(i64::MAX)),
            usage.blocks,
        );
        self.last = footprint;
        if std::env::var("FLOOR_PAUSE").is_ok_and(|at| at.split(',').any(|at| at == stage)) {
            eprintln!("paused at {stage}: pid {pid}");
            let mut line = String::new();
            std::io::stdin().read_line(&mut line).ok();
        }
        self.began = std::time::Instant::now();
    }
}

fn now(step: u32) -> Time {
    Time::decode(f64::from(step), WALL_MS + f64::from(step))
        .unwrap_or_else(|| fail("time", "invalid"))
}

fn drive(core: &mut Core, step: &mut u32, input: CoreInput) {
    *step += 1;
    let mut inputs = vec![input];
    for _ in 0..10_000 {
        let reply = core.run(now(*step), std::mem::take(&mut inputs));
        // The reply's status, then whether the core is busy.
        if reply.first() != Some(&0) {
            fail("run", &String::from_utf8_lossy(&reply));
        }
        if reply.get(1) == Some(&0) {
            return;
        }
        *step += 1;
    }
    fail("run", "the core never idled");
}

fn object(fields: Vec<(&str, Value)>) -> Vec<u8> {
    let mut object = Object::with_capacity(fields.len());
    for (name, value) in fields {
        object.insert(name, value);
    }
    Value::Object(object).encode()
}

fn call(id: u32, kind: CallKind, name: &str, args: Vec<u8>) -> CoreInput {
    CoreInput::Call {
        call: id,
        request: CallRequest {
            kind,
            name: name.to_owned(),
            args,
            stand: Stand::Any,
            internal: false,
            replay: None,
            push: None,
            job: None,
        },
    }
}

unsafe extern "C" {
    fn JS_NewRuntime() -> *mut c_void;
    fn JS_NewContext(runtime: *mut c_void) -> *mut c_void;
    fn JS_FreeContext(context: *mut c_void);
    fn JS_FreeRuntime(runtime: *mut c_void);
}

#[link(name = "sqlite3")]
unsafe extern "C" {
    fn sqlite3_open(path: *const c_char, db: *mut *mut c_void) -> c_int;
    fn sqlite3_exec(
        db: *mut c_void,
        sql: *const c_char,
        callback: Option<
            unsafe extern "C" fn(*mut c_void, c_int, *mut *mut c_char, *mut *mut c_char) -> c_int,
        >,
        argument: *mut c_void,
        error: *mut *mut c_char,
    ) -> c_int;
    fn sqlite3_close(db: *mut c_void) -> c_int;
}

/// The engine alone, as QuickJS-ng's own `JS_NewContext` makes it with every intrinsic, nothing
/// evaluated: the floor any QuickJS embedding pays.
fn quickjs(stages: &mut Stages) {
    stages.mark("before");
    // SAFETY: a runtime and its context, made and freed in order on this thread.
    unsafe {
        let runtime = JS_NewRuntime();
        stages.mark("runtime");
        let context = JS_NewContext(runtime);
        stages.mark("context");
        JS_FreeContext(context);
        JS_FreeRuntime(runtime);
    }
}

/// The system's SQLite with its defaults: open a file, create a table, insert a row, select it.
fn sqlite(stages: &mut Stages, dir: &Path) {
    let path = std::ffi::CString::new(dir.join("floor.sqlite").display().to_string())
        .unwrap_or_else(|error| fail("path", &error.to_string()));
    stages.mark("before");
    let mut db = std::ptr::null_mut();
    let exec = |db: *mut c_void, sql: &CStr| {
        // SAFETY: `db` is the open connection and `sql` a NUL-terminated statement.
        let status = unsafe {
            sqlite3_exec(
                db,
                sql.as_ptr(),
                None,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if status != 0 {
            fail("sqlite", &status.to_string());
        }
    };
    // SAFETY: `path` is NUL-terminated and `db` receives the connection.
    if unsafe { sqlite3_open(path.as_ptr(), &raw mut db) } != 0 {
        fail("sqlite", "open");
    }
    stages.mark("store");
    exec(db, c"CREATE TABLE cards (n REAL, note TEXT)");
    stages.mark("setup");
    exec(db, c"INSERT INTO cards (n) VALUES (1)");
    stages.mark("mutation");
    exec(db, c"SELECT n, note FROM cards ORDER BY n LIMIT 10");
    stages.mark("query");
    // SAFETY: the connection opened above, closed once.
    unsafe { sqlite3_close(db) };
    stages.mark("closed");
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let Some(manifest) = args.first() else {
        eprintln!("usage: bench floor <manifest> | quickjs | sqlite [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("floor-store"),
        std::path::PathBuf::from,
    );
    // `FLOOR_REOPEN=1` opens the store a previous run left, as a device's every later launch does.
    if std::env::var("FLOOR_REOPEN").is_err() {
        std::fs::remove_dir_all(&dir).ok();
    }
    std::fs::create_dir_all(&dir).unwrap_or_else(|error| fail("dir", &error.to_string()));
    let mut stages = Stages {
        json: std::env::var("FLOOR_JSON").ok(),
        last: 0,
        began: std::time::Instant::now(),
    };
    if let Some(json) = &stages.json {
        std::fs::create_dir_all(json).unwrap_or_else(|error| fail("dir", &error.to_string()));
    }
    match manifest.as_str() {
        "quickjs" => quickjs(&mut stages),
        "sqlite" => sqlite(&mut stages, &dir),
        _ => device(&mut stages, manifest, &dir.join("floor.db")),
    }
    ExitCode::SUCCESS
}

/// The device's core over the pack whose manifest is `manifest`, its store at `path`.
fn device(stages: &mut Stages, manifest: &str, path: &Path) {
    let schema = {
        let (folder, root) = pack::Folder::of(manifest);
        let mut installed = pack::Installed::open(std::rc::Rc::new(folder), &root, &script::ENGINE)
            .unwrap_or_else(|error| fail("pack", &error.to_string()));
        let name = Name::decode("app/schema").unwrap_or_else(|| fail("pack", "name"));
        let lease = installed
            .read(&name)
            .unwrap_or_else(|error| fail("schema", &error.to_string()));
        lease.to_vec()
    };
    stages.mark("before");
    let mut step = 1;
    let mut core = Core::open(
        path.to_str().unwrap_or_else(|| fail("path", "not UTF-8")),
        "unauthenticated",
        "unauthenticated",
        [7; 32],
        now(step),
    )
    .unwrap_or_else(|error| fail("open", &error.to_string()));
    stages.mark("store");
    let schema_len = schema.len();
    let mut setup = vec![0];
    setup.extend_from_slice(&schema);
    drop(schema);
    // A pack whose application declares no table carries an empty schema, and sets nothing up.
    let reply = if schema_len > 0 {
        core.call(now(step), &setup).join()
    } else {
        vec![0]
    };
    if reply.first() != Some(&0) {
        fail("setup", &String::from_utf8_lossy(&reply));
    }
    drop(setup);
    stages.mark("setup");
    drive(
        &mut core,
        &mut step,
        CoreInput::Install {
            call: 1,
            root: Path::new(manifest).display().to_string(),
            files: Vec::new(),
        },
    );
    stages.mark("install");
    drive(
        &mut core,
        &mut step,
        call(
            2,
            CallKind::Mutation,
            "cards:seed",
            object(vec![("n", Value::Float64(1.0))]),
        ),
    );
    stages.mark("mutation");
    drive(
        &mut core,
        &mut step,
        call(
            3,
            CallKind::Query,
            "cards:page",
            object(vec![("limit", Value::Float64(10.0))]),
        ),
    );
    stages.mark("query");
    drive(&mut core, &mut step, CoreInput::Close { call: 4 });
    drop(core);
    stages.mark("closed");
}
