// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Safe Unix termination signal flags (`SIGTERM` / `SIGHUP`) and panic terminal restoration.

use crate::tty::frame_writer::restore_terminal_on_panic;
use std::panic;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Registers safe atomic exit flags for `SIGTERM` and `SIGHUP` and unregisters them on drop.
pub(crate) struct SignalExitGuard {
    flag: Arc<AtomicBool>,
    #[cfg(unix)]
    ids: Vec<signal_hook::SigId>,
}

impl SignalExitGuard {
    pub(crate) fn install() -> Result<Self, String> {
        let flag = Arc::new(AtomicBool::new(false));
        #[cfg(unix)]
        let mut ids = Vec::with_capacity(2);
        #[cfg(unix)]
        for sig in [signal_hook::consts::SIGTERM, signal_hook::consts::SIGHUP] {
            let id = signal_hook::flag::register(sig, Arc::clone(&flag))
                .map_err(|e| format!("failed to register signal handler: {e}"))?;
            ids.push(id);
        }
        Ok(Self {
            flag,
            #[cfg(unix)]
            ids,
        })
    }

    pub(crate) fn should_exit(&self) -> bool {
        self.flag.load(Ordering::Acquire)
    }
}

#[cfg(unix)]
impl Drop for SignalExitGuard {
    fn drop(&mut self) {
        for id in self.ids.drain(..) {
            signal_hook::low_level::unregister(id);
        }
    }
}

type PanicHook = Box<dyn Fn(&panic::PanicHookInfo<'_>) + Send + Sync + 'static>;

/// Restores the primary screen and terminal modes before forwarding to the previous panic hook.
pub(crate) struct PanicHookGuard {
    previous: Option<Arc<PanicHook>>,
}

impl PanicHookGuard {
    pub(crate) fn install() -> Self {
        let previous = Arc::new(panic::take_hook());
        let delegated = Arc::clone(&previous);
        panic::set_hook(Box::new(move |info| {
            restore_terminal_on_panic();
            delegated(info);
        }));
        Self {
            previous: Some(previous),
        }
    }
}

impl Drop for PanicHookGuard {
    fn drop(&mut self) {
        if std::thread::panicking() {
            return;
        }
        if let Some(prev) = self.previous.take() {
            panic::set_hook(Box::new(move |info| prev(info)));
        }
    }
}
