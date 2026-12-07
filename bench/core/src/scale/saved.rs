//! D22 (docs/spec/mutations/nested.yaml, Staged).

use std::path::Path;

use binding::CallKind;
use storage::EmbeddedStore;
use storage::push::Push;
use value::{Object, Value};

use super::device::{Driven, now, placing, schema};

fn called(driven: &mut Driven, name: &str, args: Object) -> Result<(), String> {
    driven
        .call(CallKind::Mutation, name, &Value::Object(args))?
        .map(|_| ())
        .ok_or_else(|| format!("{name} did not settle"))
}

/// The pushes the store at `path` queued, read with the tables of `pack`'s schema laid out, as
/// the core that wrote them had them.
fn queued(pack: &str, path: &Path) -> Result<Vec<Push>, String> {
    let error = |error: storage::StorageError| error.to_string();
    let schema = schema(&placing(pack, None, &path.join("reread"))?)?;
    let store = EmbeddedStore::open(
        &path.join("device.db").to_string_lossy(),
        "",
        super::driver::SIGNED_OUT,
        [9; 32],
        crate::KEY,
        now(1),
    )
    .map_err(error)?;
    store.migration().prepare(&schema).map_err(error)?;
    let mut pushes = Vec::new();
    let mut after: Option<(i64, String)> = None;
    while let Some(queued) = store
        .remote()
        .envelope()
        .after(after.as_ref().map(|(seq, id)| (*seq, id.as_str())))
        .map_err(error)?
    {
        after = Some((queued.push.commit_seq, queued.push.mutation_id.clone()));
        pushes.push(queued.push);
    }
    Ok(pushes)
}

fn wrong(push: &Push, creates: &[String]) -> (u64, u64) {
    let named = &push.revision_checkpoints;
    let missing = u64::from(named.len() < creates.len());
    let differ = creates
        .iter()
        .enumerate()
        .filter(|(at, row)| {
            named.get(*at).is_some_and(|checkpoint| {
                checkpoint.operation != "create"
                    || checkpoint.table != "nests"
                    || &&checkpoint.row_id != row
            })
        })
        .count()
        + named.len().saturating_sub(creates.len());
    (missing, differ as u64)
}

fn inserted(push: &Push) -> Vec<String> {
    push.inserts
        .iter()
        .map(|insert| insert.local_id.clone())
        .collect()
}

fn measured(pack: &str, dir: &Path, calls: u32) -> Result<(u64, u64), String> {
    let path = dir.join(format!("saved-{calls}"));
    let mut driven = Driven::open(pack, &path)?;
    let mut args = Object::new();
    args.insert("run", Value::String("keeps".to_owned()));
    args.insert("calls", Value::Float64(f64::from(calls)));
    called(&mut driven, "nests:keeps", args)?;
    let mut args = Object::new();
    args.insert("run", Value::String("saves".to_owned()));
    args.insert("from", Value::Float64(0.0));
    args.insert("count", Value::Float64(f64::from(calls)));
    args.insert("body", Value::String("a".to_owned()));
    called(&mut driven, "nests:seed", args)?;
    let mut args = Object::new();
    args.insert("run", Value::String("saves".to_owned()));
    called(&mut driven, "nests:saves", args)?;
    drop(driven);
    let pushes = queued(pack, &path)?;
    let by = |name: &str| {
        pushes
            .iter()
            .find(|push| push.function_name == name)
            .ok_or_else(|| format!("no record of {name} is queued"))
    };
    let (keeps, seeded, saves) = (by("nests:keeps")?, by("nests:seed")?, by("nests:saves")?);
    let mut missing = 0;
    let mut differ = 0;
    for (push, creates) in [(keeps, inserted(keeps)), (saves, inserted(seeded))] {
        let (lacks, unlike) = wrong(push, &creates);
        println!(
            "saved: {} over {calls} nested calls carried {} checkpoints of {} creates, {unlike} unlike",
            push.function_name,
            push.revision_checkpoints.len(),
            creates.len()
        );
        missing += lacks;
        differ += unlike;
    }
    Ok((missing, differ))
}

pub(super) fn run(pack: &str, dir: &Path) -> Result<bool, String> {
    // Ten times `calls` stays under the device's ceiling of `nests:keeps` calls
    // (docs/spec/runtime/limits/transactions.yaml, Predicted).
    let calls = 1;
    let (small, large) = (
        measured(pack, dir, calls)?,
        measured(pack, dir, 10 * calls)?,
    );
    let mut pass = super::none(
        "D22",
        "nested revisions",
        "records missing a checkpoint the replay takes",
        u64::from(calls),
        small.0,
        large.0,
    );
    pass &= super::none(
        "D22",
        "nested revisions",
        "checkpoints unlike the replay's create",
        u64::from(calls),
        small.1,
        large.1,
    );
    Ok(pass)
}
