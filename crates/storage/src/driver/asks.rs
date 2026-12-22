use super::Driver;
use crate::error::StorageError;
use crate::keyspace::fields::Place;

const IDENTITY: &str = "identity";
const TABLE: &str = "blocks";
const GONE: &str = "blocks|gone";
const KEPT: &str = "blocks|kept";

/// docs/spec/fields/log.yaml, Spent;
/// docs/spec/fields/log.yaml, Collected
pub fn asks_forgotten(rounds: u64) -> Result<(u64, u64), StorageError> {
    let driver = Driver::open(":memory:asks", &lsm::bench_key())?;
    driver.generation_write(1);
    driver.laid();
    driver.keys(&mut |keys| {
        for row in [GONE, KEPT] {
            let place = Place {
                identity: IDENTITY,
                table: TABLE,
                row,
                field: "table",
            };
            for counter in 0..rounds {
                keys.field_ask_write(place, &sequence::Writer([1; sequence::WRITER]), counter)?;
            }
        }
        keys.fields_forget_row(IDENTITY, TABLE, GONE)
    })?;
    let asks = driver.keys(&mut |keys| keys.field_asks(IDENTITY))?;
    let left = |row: &str| {
        u64::try_from(asks.iter().filter(|((_, at, _), ..)| at == row).count()).unwrap_or(u64::MAX)
    };
    Ok((left(GONE), left(KEPT)))
}
