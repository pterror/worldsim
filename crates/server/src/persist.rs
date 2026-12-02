//! Keeping the served world on disk.
//!
//! The world is saved every so often while it changes, and once more when the server is stopped
//! (SIGINT or SIGTERM); the server continues from the save when it starts. A save is the world as it
//! would be with every client gone: what connections control is handed back to the simulation and
//! their drafts are discarded, as on disconnecting, since no connection survives a restart.
//!
//! Saving while the server runs must not hold up the simulation, so on Unix the process forks and the
//! child writes the save from its copy of the world while the parent carries on. The copy costs no
//! time and no memory up front: pages are shared until the parent writes to them, so the extra memory
//! is at most what the simulation changes while the save is written. Only one save runs at a time.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// When and where the served world is saved.
pub struct Saves {
    path: PathBuf,
    every: Option<Duration>,
    last: Instant,
    changed: bool,
    running: Option<Running>,
}

struct Running {
    #[cfg(unix)]
    pid: libc::pid_t,
    started: Instant,
}

impl Saves {
    /// Saves to `path`, and every `every` while the world changes (never if `None`).
    pub fn new(path: PathBuf, every: Option<Duration>) -> Self {
        Saves {
            path,
            every,
            last: Instant::now(),
            changed: false,
            running: None,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Notes that the world may have changed since the last save.
    pub fn changed(&mut self) {
        self.changed = true;
    }

    /// Whether a background save should start now.
    pub(crate) fn due(&self) -> bool {
        self.changed
            && self.running.is_none()
            && self.every.is_some_and(|every| self.last.elapsed() >= every)
    }

    /// Notes a background save that has started; the world as it is now is what it saves.
    #[cfg(unix)]
    pub(crate) fn started(&mut self, pid: libc::pid_t) {
        self.running = Some(Running {
            pid,
            started: Instant::now(),
        });
        self.last = Instant::now();
        self.changed = false;
    }

    /// Notes a save made in this process.
    pub(crate) fn saved(&mut self) {
        self.last = Instant::now();
        self.changed = false;
    }

    /// Reports a background save that has finished. With `wait`, waits for one still running.
    pub(crate) fn reap(&mut self, wait: bool) {
        #[cfg(unix)]
        if let Some(r) = &self.running {
            let mut status = 0;
            let flags = if wait { 0 } else { libc::WNOHANG };
            // SAFETY: waits for our own child process.
            let done = unsafe { libc::waitpid(r.pid, &mut status, flags) };
            if done == 0 {
                return;
            }
            if done == r.pid && libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0 {
                eprintln!(
                    "worldsim: saved the world to {} in {:.1} s",
                    self.path.display(),
                    r.started.elapsed().as_secs_f64()
                );
            } else {
                eprintln!("worldsim: saving to {} failed", self.path.display());
                // What it should have saved is still unsaved.
                self.changed = true;
            }
            self.running = None;
        }
        #[cfg(not(unix))]
        let _ = wait;
    }
}

/// Which side of a fork this is.
#[cfg(unix)]
pub(crate) enum Forked {
    Parent(libc::pid_t),
    Child,
}

/// Forks the process. The child has only the calling thread, and must end with [`exit_child`].
#[cfg(unix)]
pub(crate) fn fork() -> std::io::Result<Forked> {
    // SAFETY: the child only reads and changes its own copy of the world, writes a file and exits
    // without unwinding or running exit handlers; it touches no lock another thread could hold except
    // the allocator's, which the C library makes safe across fork.
    match unsafe { libc::fork() } {
        -1 => Err(std::io::Error::last_os_error()),
        0 => Ok(Forked::Child),
        pid => Ok(Forked::Parent(pid)),
    }
}

/// Ends a forked child, reporting how its save went in its exit status.
#[cfg(unix)]
pub(crate) fn exit_child(result: anyhow::Result<()>) -> ! {
    let code = match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("worldsim: background save: {e:#}");
            1
        }
    };
    // SAFETY: `_exit` ends the child at once; nothing of the parent's is flushed or destroyed twice.
    unsafe { libc::_exit(code) }
}

static STOPPING: AtomicBool = AtomicBool::new(false);

/// Makes SIGINT and SIGTERM ask the server to stop (see [`stopping`]) rather than end the process, so
/// that it can save first.
pub fn stop_on_signals() {
    #[cfg(unix)]
    {
        extern "C" fn on_signal(_: libc::c_int) {
            STOPPING.store(true, Ordering::SeqCst);
        }
        for sig in [libc::SIGINT, libc::SIGTERM] {
            // SAFETY: the handler only stores to an atomic, which is async-signal-safe.
            unsafe {
                libc::signal(sig, on_signal as *const () as libc::sighandler_t);
            }
        }
    }
}

/// Whether the server has been asked to stop.
pub fn stopping() -> bool {
    STOPPING.load(Ordering::SeqCst)
}
