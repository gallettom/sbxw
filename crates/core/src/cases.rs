//! Tests only: the cases of a merged test, each run on its own.
//!
//! A test that took the cases of several (desktop/docs/testing.md, "Writing
//! one") runs each case under `catch_unwind`, so one failing case does not
//! hide the next, and then fails once, naming every case that failed with its
//! message. A case is a closure with its own state: what each former test
//! built (a book, a store, a temporary directory) is still built per case.

/// Runs every `(name, case)`; panics after the last one, listing the failures.
pub(crate) fn all(cases: &[(&str, &dyn Fn())]) {
    let mut bad = vec![];
    for (name, case) in cases {
        if let Err(e) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(case)) {
            bad.push(format!("{name}: {}", message(&e)));
        }
    }
    assert!(bad.is_empty(), "{} of {} cases failed:\n{}", bad.len(), cases.len(), bad.join("\n"));
}

/// The text a panic carried.
pub(crate) fn message(e: &Box<dyn std::any::Any + Send>) -> String {
    e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_else(|| "a panic with no message".into())
}
