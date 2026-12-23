//! Matching answers to what was asked: [`crate::remote::exec`] returns a
//! request id now and the result later, in `on_exec_done`.

use std::collections::HashMap;

/// Request ids and the caller's tag for each.
///
/// ```ignore
/// thread_local! { static ASKED: RefCell<Pending<Probe>> = Default::default(); }
/// let id = remote::exec(session, "cat /proc/stat", 5000)?;
/// ASKED.with(|a| a.borrow_mut().insert(id, Probe::Cpu));
/// // later, in on_exec_done(request, result):
/// match ASKED.with(|a| a.borrow_mut().take(request)) { Some(Probe::Cpu) => ..., _ => {} }
/// ```
#[derive(Debug)]
pub struct Pending<T> {
    asked: HashMap<u32, T>,
}

impl<T> Default for Pending<T> {
    fn default() -> Self {
        Self {
            asked: HashMap::new(),
        }
    }
}

impl<T> Pending<T> {
    pub fn insert(&mut self, id: u32, tag: T) {
        self.asked.insert(id, tag);
    }

    /// The tag for `id`, forgotten once taken.
    pub fn take(&mut self, id: u32) -> Option<T> {
        self.asked.remove(&id)
    }

    pub fn len(&self) -> usize {
        self.asked.len()
    }

    pub fn is_empty(&self) -> bool {
        self.asked.is_empty()
    }
}
