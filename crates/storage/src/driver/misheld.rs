//! What memory holds of a key read through `Keys::kept`, set against what the engine answers for
//! the same key in the same transaction or pinned version, over the paths that end a transaction
//! or a savepoint and the snapshots that read beside them.

use super::Driver;
use crate::error::StorageError;
use crate::keyspace::Keys;

/// The reads [`misheld`] counted where memory answered other than the engine, by path.
#[derive(Clone, Copy, Default)]
pub struct Misheld {
    /// After a transaction of its own that wrote the held key failed.
    pub failed: u64,
    /// Within a transaction whose savepoints were nested, released, and rolled back to over a
    /// write and a range deletion of the held key, and after it committed.
    pub savepoints: u64,
    /// In a snapshot pinned before a commit that wrote the held key.
    pub pinned: u64,
    /// After a snapshot's keyspaces staged a write of the held key and were refused it.
    pub snapshot: u64,
    /// In and after a snapshot that read, through `Keys::kept`, a held key and a key not yet held
    /// after staging a write to each, and was refused them.
    pub own: u64,
}

fn misread(keys: &Keys<'_>, key: &[u8]) -> Result<u64, StorageError> {
    Ok(u64::from(keys.kept(key)? != keys.read(key)?))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn refused() -> StorageError {
    StorageError::Invariant("the probe's refusal".to_owned())
}

/// `rounds` rounds, each over a key of its own read through `Keys::kept`.
pub fn misheld(rounds: usize) -> Result<Misheld, StorageError> {
    let driver = Driver::open(":memory:misheld", &lsm::bench_key())?;
    driver.begin_setup()?;
    driver.keys(&mut |keys| {
        keys.write(b"setup".to_vec(), vec![1]);
        Ok(())
    })?;
    driver.commit()?;
    let check = |key: &[u8]| driver.keys(&mut |keys| misread(keys, key));
    let write = |key: &[u8], value: &[u8]| {
        driver.keys(&mut |keys| {
            keys.write(key.to_vec(), value.to_vec());
            Ok(())
        })
    };
    let mut misheld = Misheld::default();
    for round in 0..rounds {
        let key = format!("misheld{round:08}").into_bytes();
        write(&key, &[1])?;
        check(&key)?;

        let failed = driver.keys(&mut |keys| {
            keys.write(key.clone(), vec![2]);
            Err::<(), _>(refused())
        });
        misheld.failed += u64::from(failed.is_ok()) + check(&key)?;
        write(b"other", &[u8::try_from(round % 256).unwrap_or(0)])?;
        misheld.failed += check(&key)?;

        driver.begin()?;
        let outer = driver.savepoint()?;
        write(&key, &[3])?;
        let inner = driver.savepoint()?;
        write(&key, &[4])?;
        driver.release(&inner)?;
        let ranged = driver.savepoint()?;
        let mut upper = key.clone();
        upper.push(0);
        driver.keys(&mut |keys| {
            keys.delete_range(key.clone(), upper.clone());
            Ok(())
        })?;
        misheld.savepoints += check(&key)?;
        driver.rollback_to(&ranged)?;
        misheld.savepoints += check(&key)?;
        driver.rollback_to(&outer)?;
        misheld.savepoints += check(&key)?;
        let again = driver.savepoint()?;
        write(&key, &[5])?;
        let nested = driver.savepoint()?;
        write(&key, &[6])?;
        driver.release(&nested)?;
        driver.rollback_to(&again)?;
        misheld.savepoints += check(&key)?;
        write(&key, &[7])?;
        driver.commit()?;
        misheld.savepoints += check(&key)?;

        let (mut snapshot, stamp) = driver.pinned()?;
        write(&key, &[8])?;
        misheld.pinned +=
            driver.snapshot_keys((&mut snapshot, stamp), &mut |keys| misread(keys, &key))?;
        drop(snapshot);

        let (mut snapshot, stamp) = driver.pinned()?;
        let staged = driver.snapshot_keys((&mut snapshot, stamp), &mut |keys| {
            keys.write(key.clone(), vec![9]);
            Ok(())
        });
        drop(snapshot);
        misheld.snapshot += u64::from(staged.is_ok()) + check(&key)?;

        let unheld = format!("unheld{round:08}").into_bytes();
        write(&unheld, &[1])?;
        let (mut snapshot, stamp) = driver.pinned()?;
        let mut inside = 0;
        let own = driver.snapshot_keys((&mut snapshot, stamp), &mut |keys| {
            keys.write(key.clone(), vec![10]);
            inside += misread(keys, &key)?;
            keys.write(unheld.clone(), vec![10]);
            inside += misread(keys, &unheld)?;
            Ok(())
        });
        drop(snapshot);
        misheld.own += inside + u64::from(own.is_ok()) + check(&key)? + check(&unheld)?;
    }
    Ok(misheld)
}
