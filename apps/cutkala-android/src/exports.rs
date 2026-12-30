//! Keeps an export going while the app is not on the screen, and tells when it is done.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use filmcraft_engine::{JobKind, Session};

/// Set by the notification's Cancel button.
pub static CANCEL: AtomicBool = AtomicBool::new(false);

#[derive(Default)]
pub struct Exports {
    known: HashSet<u64>,
}

impl Exports {
    /// Give every export that has started a thread of its own that reports to the notification:
    /// no frames are drawn while the app is in the background.
    pub fn watch(&mut self, session: &Session) {
        for job in &session.jobs {
            if !matches!(job.kind, JobKind::Export | JobKind::QuickExport | JobKind::Queue) || !self.known.insert(job.id) {
                continue;
            }
            let (label, progress, result) = (job.label.clone(), job.progress.clone(), job.result.clone());
            CANCEL.store(false, Ordering::Relaxed);
            crate::java::export_started(&label);
            let watch = move || {
                loop {
                    if let Some(end) = result.lock().unwrap_or_else(|e| e.into_inner()).clone() {
                        match end {
                            Ok(report) => crate::java::export_done(&report.path),
                            Err(why) => crate::java::export_failed(if progress.cancel.load(Ordering::Relaxed) { "" } else { &why }),
                        }
                        return;
                    }
                    if CANCEL.load(Ordering::Relaxed) {
                        progress.cancel.store(true, Ordering::Relaxed);
                    }
                    crate::java::export_progress((progress.fraction() * 100.0) as i32);
                    std::thread::sleep(Duration::from_millis(500));
                }
            };
            if let Err(e) = std::thread::Builder::new().name("cutkala-export-watch".into()).spawn(watch) {
                log::warn!("the export's notification stays still: {e}");
            }
        }
    }
}