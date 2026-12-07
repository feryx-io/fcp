//! A value the SBC's settings replace while it runs
//! (`docs/CONFIGURATION_IN_DATABASE.md` C6): read per message by what uses
//! it, swapped whole by `live.rs` when its settings change.

use std::sync::{Arc, RwLock};

/// One shared value: clones see the same one.
pub struct Slot<T>(Arc<RwLock<T>>);

impl<T> Clone for Slot<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T: Clone> Slot<T> {
    pub fn new(value: T) -> Self {
        Self(Arc::new(RwLock::new(value)))
    }

    /// The value now.
    pub fn get(&self) -> T {
        self.0.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Replace it, for every reader from now on.
    pub fn set(&self, value: T) {
        *self.0.write().unwrap_or_else(|e| e.into_inner()) = value;
    }
}

impl<T: Clone + Default> Default for Slot<T> {
    fn default() -> Self {
        Self::new(T::default())
    }
}
