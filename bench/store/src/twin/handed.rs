//! `bench-store twin handed`: the host's sync of a handed fence takes the writeback error of a
//! file of calls the store's own thread syncs too (docs/spec/storage/outbox.md, Rewritten).

use std::path::Path;
use std::sync::Arc;

use storage::outbox::{FRAMES, HEAD, Outbox, Place, Reader, Seal};

use super::kept::{FIELD, opened, write};
use super::{Out, held};

/// The seal of the current file of calls, read through a copy of the outbox under `dir`, since an
/// open writes what it opens.
fn sealed(paths: &[String; 4], dir: &Path) -> Out<Seal> {
    std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    let names = ["0", "1", "2", "3"];
    for (path, name) in paths.iter().zip(names) {
        std::fs::copy(path, dir.join(name)).map_err(|error| error.to_string())?;
    }
    let files: [Arc<dyn lsm::File>; 4] = lsm::FsIo::open(dir)
        .and_then(|io| io.files(&names))
        .map_err(|error| error.to_string())?
        .try_into()
        .map_err(|_| "the outbox is four files")?;
    let cipher = lsm::Cipher::beside(&lsm::Key::new(bench_trace::KEY, [0; 32]));
    let outbox = Outbox::open(files, Arc::new(cipher)).map_err(held)?;
    let (_, epoch, _) = outbox.log();
    Ok(outbox.sealing(Place::Calls(epoch)))
}

/// Where the frames of the file of calls at `path` end, and the mark the last one states
/// (docs/spec/storage/outbox.md, Frame).
fn walked(path: &str, seal: &Seal) -> Out<(u64, u64)> {
    let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
    let file = lsm::Io::open(&lsm::MemoryIo::new(), "calls").map_err(|error| error.to_string())?;
    file.write(0, &bytes).map_err(|error| error.to_string())?;
    let mut reader = Reader::new(file, seal.clone(), FRAMES as u64, bytes.len() as u64);
    let (mut end, mut mark) = (FRAMES as u64, FRAMES as u64);
    while let Some(frame) = reader.frame().map_err(held)? {
        end += frame.bytes.len() as u64;
        mark = frame
            .bytes
            .get(HEAD..)
            .and_then(<[u8]>::first_chunk)
            .map_or(mark, |&mark| u64::from_be_bytes(mark));
    }
    Ok((end, mark))
}

/// A commit, its fence handed, the host's sync failing, a flush, a commit, the fence's answer
/// taken, the process ended and the store opened again. Every sync after the failed one must
/// answer it, so no frame's mark passes where the first commit's frame begins.
fn case() -> Out<bool> {
    let dir = std::env::temp_dir().join("device-harness");
    let name = format!("twin-handed-{}", std::process::id());
    let db = crate::fixture::fresh(&dir, &name);
    let paths = storage::outbox::names(&db);
    let [calls, ..] = &paths;
    let store = opened(&db, 0)?;
    write(&store, 0, true, vec![0; FIELD])?;
    store.identity().fence().map_err(held)?;
    let seal = sealed(&paths, &dir.join(&name).join("copy"))?;
    let (first, _) = walked(calls, &seal)?;
    write(&store, 1, true, vec![1; FIELD])?;
    store.lifecycle().fence_after().map_err(held)?;
    let fence = store.fence_hand().ok_or("no fence was handed")?;
    storage::FILES.fail_once(0);
    std::thread::spawn(move || fence.sync())
        .join()
        .map_err(|_| "the host's sync panicked")?;
    let flushed = store.identity().fence();
    let wrote = write(&store, 2, true, vec![2; FIELD]);
    drop(store.fence_take());
    drop(store);
    let (_, mark) = walked(calls, &seal)?;
    drop(opened(&db, 1)?);
    let green = flushed.is_err() && wrote.is_err() && mark <= first;
    println!(
        "handed: {} the flush after the host's failed sync answered {}, the commit after it {}; the newest frame's mark is {mark}, the first commit's frame begins at {first}",
        if green { "green" } else { "RED" },
        flushed
            .err()
            .map_or_else(|| "done".to_owned(), |error| error.code().to_owned()),
        if wrote.is_ok() {
            "landed"
        } else {
            "was refused"
        },
    );
    std::fs::remove_dir_all(dir.join(&name)).map_err(|error| error.to_string())?;
    Ok(green)
}

pub(super) fn run() -> bool {
    case().unwrap_or_else(|error| {
        println!("handed: RED failed: {error}");
        false
    })
}
