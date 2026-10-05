mod heap;
#[cfg(feature = "law")]
mod law;
#[cfg(feature = "law")]
mod scaling;

pub use heap::{Heap, Usage};
#[cfg(feature = "law")]
pub use law::settings;
#[cfg(feature = "law")]
pub use scaling::{Dimension, Growth, Scaling, Shape, Work};
