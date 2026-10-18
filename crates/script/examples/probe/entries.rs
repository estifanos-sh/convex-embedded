//! The device's installed entries as files under a directory, beside the gate's pack: what a
//! native host maps, read here into owned leases.

use std::path::PathBuf;

use pack::{Lease, Name, Pack};

pub(crate) struct Entries(pub(crate) PathBuf);

impl Pack for Entries {
    fn read(&mut self, name: &Name) -> Result<Lease, pack::Error> {
        let bytes = std::fs::read(self.0.join(name.as_str()))
            .map_err(|_| pack::Error::Missing(name.clone()))?;
        Lease::filled(bytes.len(), |out| {
            out.copy_from_slice(&bytes);
            Ok(())
        })
    }
}
