//! The two browser benches' C ABIs in one module: the merge race's replay of an editing trace
//! (`race_*`) and the LSM engine over a pool of OPFS handles (`lsm_*`). A page supplies the
//! imports of both, whichever it uses.

mod lsm;
mod race;
