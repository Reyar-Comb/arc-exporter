use anyhow::Result;
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicBool, Ordering},
};

static INTERRUPTED: OnceLock<Arc<AtomicBool>> = OnceLock::new();
static FAILED: AtomicBool = AtomicBool::new(false);

#[derive(Debug)]
struct Cancelled;

impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("export cancelled")
    }
}
impl std::error::Error for Cancelled {}

pub fn listen() -> Result<()> {
    let flag = INTERRUPTED.get_or_init(Default::default);
    signal_hook::flag::register(signal_hook::consts::SIGINT, Arc::clone(flag))?;
    Ok(())
}

pub fn interrupted() -> bool {
    INTERRUPTED
        .get()
        .is_some_and(|flag| flag.load(Ordering::Relaxed))
}

#[unsafe(no_mangle)]
pub extern "C" fn arc_export_cancelled() -> bool {
    interrupted() || FAILED.load(Ordering::Relaxed)
}

pub fn check() -> Result<()> {
    if arc_export_cancelled() {
        return Err(Cancelled.into());
    }
    Ok(())
}

/// A failing worker wakes its peers. Report the cause even if another worker exits first.
pub fn worker<T>(task: impl FnOnce() -> Result<T>) -> Result<T> {
    task().inspect_err(|_| FAILED.store(true, Ordering::Relaxed))
}

pub fn results<A, B>(a: Result<A>, b: Result<B>) -> Result<(A, B)> {
    match (a, b) {
        (Err(e), Err(other)) if e.is::<Cancelled>() => Err(other),
        (a, b) => Ok((a?, b?)),
    }
}
