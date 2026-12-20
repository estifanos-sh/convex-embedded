use super::Driver;
use crate::error::StorageError;
use crate::keyspace::Keys;

#[derive(Clone, Copy, Default)]
pub struct Misheld {
    pub failed: u64,
    pub savepoints: u64,
    pub pinned: u64,
    pub snapshot: u64,
    pub own: u64,
    pub chunks: u64,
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

        // docs/spec/storage/layout.md, Unstaged
        let chunk = format!("chunk{round:08}").into_bytes();
        let held = |byte: u8| {
            driver.keys(&mut |keys| {
                keys.chunk(chunk.clone())?.push(byte);
                Ok(())
            })
        };
        driver.begin()?;
        held(1)?;
        let unit = driver.savepoint()?;
        held(2)?;
        driver.rollback_to(&unit)?;
        held(3)?;
        driver.commit()?;
        let read = driver.keys(&mut |keys| keys.read(chunk.as_slice()))?;
        misheld.chunks += u64::from(read.as_deref() != Some(&[1, 3][..]));
    }
    Ok(misheld)
}
