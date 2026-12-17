//! Football live events (ESPN, no key) and prayer times
//! (calculated locally, no API). Each has its own remote
//! switch: false hides its rail button and stops its work.

mod football;
mod pane;
mod prayer;

pub use pane::{AzanCall, ExtrasMode, ExtrasPane};
