//! Radii shared between the styles and paints that use them: a page has
//! few distinct ones (a rounded box's, a button's), so one copy of each, as
//! lately used, serves them all, where a copy for each would cost an
//! allocation each.

use std::cell::RefCell;
use std::sync::Arc;

/// How many distinct values are kept to share.
const KEPT: usize = 8;

/// The values lately shared, the oldest replaced first.
pub(crate) struct Recent<T> {
    kept: [Option<Arc<T>>; KEPT],
    next: usize,
}

impl<T: PartialEq> Recent<T> {
    pub(crate) const fn new() -> Recent<T> {
        Recent { kept: [const { None }; KEPT], next: 0 }
    }

    /// A shared copy of `v`: one kept, or a new one, then kept.
    pub(crate) fn share(&mut self, v: T) -> Arc<T> {
        if let Some(a) = self.kept.iter().flatten().find(|a| ***a == v) {
            return a.clone();
        }
        let a = Arc::new(v);
        self.kept[self.next] = Some(a.clone());
        self.next = (self.next + 1) % KEPT;
        a
    }
}

/// `v` shared through this thread's `recent`.
pub(crate) fn share<T: PartialEq + 'static>(
    recent: &'static std::thread::LocalKey<RefCell<Recent<T>>>,
    v: T,
) -> Arc<T> {
    recent.with(|r| r.borrow_mut().share(v))
}

#[cfg(test)]
mod tests {
    use super::Recent;

    #[test]
    fn equal_values_share_one_copy() {
        let mut r = Recent::new();
        let a = r.share([1.0f32, 2.0]);
        let b = r.share([1.0f32, 2.0]);
        assert!(std::sync::Arc::ptr_eq(&a, &b));
        // Past what's kept, the oldest goes.
        for i in 0..super::KEPT {
            r.share([10.0 + i as f32, 0.0]);
        }
        assert!(!std::sync::Arc::ptr_eq(&a, &r.share([1.0, 2.0])));
    }
}
