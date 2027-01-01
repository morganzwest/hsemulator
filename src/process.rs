// src/process.rs

//! Stops an action together with the processes it started.
//!
//! - Linux and macOS: the action runs in its own process group. A process that
//!   moves itself to another group or session is not reached.
//! - Windows: the action runs in a job object, which its child processes join.
//!   Some leave it, such as those started by Python from the Microsoft Store,
//!   so child processes are also found by their parent's ID.

use std::io;
use std::process::{ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};
use tokio::process::{Child, ChildStderr, ChildStdout, Command};

#[cfg(unix)]
pub use unix::stop_actions_on_exit;

/// How long to wait for stopped processes to end. This normally takes well
/// under 100 milliseconds.
const STOP_TIMEOUT: Duration = Duration::from_secs(2);

/// A running action. Dropping it before [`wait`](Self::wait) has returned stops
/// the action and the processes it started, such as when a request is cancelled.
///
/// Once `wait` has returned, anything the action left running is not touched.
pub struct ActionProcess {
    child: Child,
    tree: platform::Tree,
}

impl ActionProcess {
    /// Start an action that can be stopped together with its child processes.
    ///
    /// It can't read from the terminal. On Linux and macOS, trying to would
    /// pause it, because it isn't in the terminal's foreground process group.
    pub fn spawn(command: &mut Command) -> io::Result<Self> {
        // Covers the action itself if its process tree can't be stopped
        command.stdin(Stdio::null()).kill_on_drop(true);
        let (child, tree) = platform::spawn(command)?;
        Ok(Self { child, tree })
    }

    /// Start an action that shares this process's standard input, so that it can
    /// be used with a debugger. On Linux and macOS, stopping it doesn't reach the
    /// processes it started, but Ctrl+C in the terminal does.
    pub fn spawn_interactive(command: &mut Command) -> io::Result<Self> {
        command.stdin(Stdio::inherit()).kill_on_drop(true);
        let (child, tree) = platform::spawn_interactive(command)?;
        Ok(Self { child, tree })
    }

    pub fn id(&self) -> Option<u32> {
        self.child.id()
    }

    pub fn take_stdout(&mut self) -> Option<ChildStdout> {
        self.child.stdout.take()
    }

    pub fn take_stderr(&mut self) -> Option<ChildStderr> {
        self.child.stderr.take()
    }

    /// Wait until the action itself has ended. Processes it started may still be
    /// running. Unlike after [`wait`](Self::wait), its process ID stays reserved.
    pub async fn ended(&mut self) {
        while !platform::has_ended(&self.child) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// Wait for the action to end. Read its output to the end first: until this
    /// is called, its process ID stays reserved, so stopping it is safe.
    pub async fn wait(&mut self) -> io::Result<ExitStatus> {
        let status = self.child.wait().await?;
        self.tree.release();
        Ok(status)
    }

    /// Stop the action and the processes it started. Does nothing once
    /// [`wait`](Self::wait) has returned.
    pub fn stop(&mut self) {
        // There is no ID once the process has ended and been waited for
        if self.child.id().is_none() {
            return;
        }

        self.tree.kill();
        let _ = self.child.start_kill();

        // Callers remove the action's temporary folder next, so wait here. This
        // blocks, because nothing can be awaited while a request is being dropped.
        let deadline = Instant::now() + STOP_TIMEOUT;
        while Instant::now() < deadline {
            let ended = !matches!(self.child.try_wait(), Ok(None));
            if ended && !self.tree.is_running() {
                break;
            }
            thread::sleep(Duration::from_millis(1));
        }
        self.tree.release();
    }
}

impl Drop for ActionProcess {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(unix)]
use unix as platform;
#[cfg(windows)]
use windows as platform;

#[cfg(unix)]
mod unix {
    use std::collections::BTreeSet;
    use std::ffi::c_void;
    use std::io::{self, Read};
    use std::os::fd::IntoRawFd;
    use std::os::unix::net::UnixStream;
    use std::sync::atomic::{AtomicI32, Ordering};
    use std::sync::{Mutex, MutexGuard, PoisonError};
    use std::thread;
    use tokio::process::{Child, Command};

    // The same on Linux and macOS
    const SIGHUP: i32 = 1;
    const SIGINT: i32 = 2;
    const SIGQUIT: i32 = 3;
    const SIGKILL: i32 = 9;
    const SIGTERM: i32 = 15;
    const SIG_DFL: usize = 0;
    const SIG_IGN: usize = 1;
    const P_PID: i32 = 1;
    const WNOHANG: i32 = 1;
    const WEXITED: i32 = 4;
    #[cfg(target_os = "macos")]
    const WNOWAIT: i32 = 0x20;
    #[cfg(not(target_os = "macos"))]
    const WNOWAIT: i32 = 0x0100_0000;

    extern "C" {
        fn kill(pid: i32, signal: i32) -> i32;
        fn raise(signal: i32) -> i32;
        fn signal(signal: i32, handler: usize) -> usize;
        fn waitid(id_type: i32, id: u32, info: *mut c_void, options: i32) -> i32;
        fn write(fd: i32, buf: *const c_void, count: usize) -> isize;
    }

    /// Process groups of the running actions.
    static GROUPS: Mutex<BTreeSet<i32>> = Mutex::new(BTreeSet::new());

    fn groups() -> MutexGuard<'static, BTreeSet<i32>> {
        GROUPS.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn kill_group(id: i32) {
        // SAFETY: `kill` only takes integers. A negative ID means a group.
        unsafe { kill(-id, SIGKILL) };
    }

    pub struct Tree(Option<i32>);

    pub fn spawn(command: &mut Command) -> io::Result<(Child, Tree)> {
        command.process_group(0);

        // Hold the lock so that no action is missed when the server is stopped
        let mut groups = groups();
        let child = command.spawn()?;
        // The group has the same ID as its first process. 0 and 1 would mean
        // this process's own group and everything.
        let id = child
            .id()
            .and_then(|id| i32::try_from(id).ok())
            .filter(|id| *id > 1);
        groups.extend(id);
        Ok((child, Tree(id)))
    }

    pub fn spawn_interactive(command: &mut Command) -> io::Result<(Child, Tree)> {
        Ok((command.spawn()?, Tree(None)))
    }

    pub fn has_ended(child: &Child) -> bool {
        let Some(id) = child.id() else {
            return true;
        };
        // More than enough room for a `siginfo_t`. Its first field is an i32
        // that stays 0 while the process is running.
        let mut info = [0u64; 32];
        // SAFETY: the buffer is large enough and aligned. WNOWAIT leaves the
        // process for tokio to wait for.
        unsafe {
            let options = WEXITED | WNOHANG | WNOWAIT;
            waitid(P_PID, id, info.as_mut_ptr().cast(), options) == 0
                && *info.as_ptr().cast::<i32>() != 0
        }
    }

    impl Tree {
        pub fn kill(&self) {
            if let Some(id) = self.0 {
                kill_group(id);
            }
        }

        /// A killed process runs no more code, and its open files don't stop a
        /// folder from being removed.
        pub fn is_running(&self) -> bool {
            false
        }

        pub fn release(&mut self) {
            if let Some(id) = self.0.take() {
                groups().remove(&id);
            }
        }
    }

    static SIGNAL_PIPE: AtomicI32 = AtomicI32::new(-1);

    extern "C" fn on_signal(signal: i32) {
        // Only a few functions are allowed in a signal handler. `write` is one.
        let byte = signal as u8;
        // SAFETY: the buffer is one valid byte, and the pipe is never closed.
        unsafe {
            write(
                SIGNAL_PIPE.load(Ordering::Relaxed),
                (&raw const byte).cast(),
                1,
            )
        };
    }

    /// Stop running actions when this process is told to stop.
    ///
    /// Ctrl+C in a terminal only reaches this process's own group, which the
    /// actions are not part of.
    pub fn stop_actions_on_exit() -> io::Result<()> {
        let (mut receiver, sender) = UnixStream::pair()?;
        SIGNAL_PIPE.store(sender.into_raw_fd(), Ordering::Relaxed);

        thread::spawn(move || {
            let mut byte = [0u8];
            if receiver.read_exact(&mut byte).is_err() {
                return;
            }
            let received = i32::from(byte[0]);

            // Keep the lock, so that no more actions start
            let groups = groups();
            groups.iter().copied().for_each(kill_group);

            // End the way the signal would have without a handler
            // SAFETY: both only take integers, and SIG_DFL is a valid handler.
            unsafe {
                signal(received, SIG_DFL);
                raise(received);
            }
            // The first process in a container ignores signals it doesn't handle
            std::process::exit(128 + received);
        });

        for number in [SIGHUP, SIGINT, SIGQUIT, SIGTERM] {
            // SAFETY: the handler has the right signature and is async-signal-safe.
            unsafe {
                // Something like `nohup` may have asked to ignore the signal
                if signal(number, on_signal as *const () as usize) == SIG_IGN {
                    signal(number, SIG_IGN);
                }
            }
        }
        Ok(())
    }
}

#[cfg(windows)]
mod windows {
    use std::collections::BTreeSet;
    use std::ffi::c_void;
    use std::io;
    use std::mem::size_of;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
    use std::ptr::{null, null_mut};
    use std::time::{SystemTime, UNIX_EPOCH};
    use sysinfo::{Pid, ProcessRefreshKind, System};
    use tokio::process::{Child, Command};

    const PROCESS_TERMINATE: u32 = 0x0001;
    const PROCESS_SET_QUOTA: u32 = 0x0100;
    const WAIT_OBJECT_0: u32 = 0;
    const JOB_OBJECT_BASIC_ACCOUNTING_INFORMATION: i32 = 1;

    /// `JOBOBJECT_BASIC_ACCOUNTING_INFORMATION`
    #[repr(C)]
    #[derive(Default)]
    struct JobAccounting {
        times: [i64; 4],
        total_page_faults: u32,
        total_processes: u32,
        active_processes: u32,
        terminated_processes: u32,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateJobObjectW(attributes: *const c_void, name: *const u16) -> RawHandle;
        fn AssignProcessToJobObject(job: RawHandle, process: RawHandle) -> i32;
        fn TerminateJobObject(job: RawHandle, exit_code: u32) -> i32;
        fn OpenProcess(access: u32, inherit: i32, id: u32) -> RawHandle;
        fn TerminateProcess(process: RawHandle, exit_code: u32) -> i32;
        fn WaitForSingleObject(handle: RawHandle, milliseconds: u32) -> u32;
        fn QueryInformationJobObject(
            job: RawHandle,
            class: i32,
            info: *mut c_void,
            length: u32,
            returned: *mut u32,
        ) -> i32;
    }

    pub struct Tree {
        job: OwnedHandle,
        root: Option<Pid>,
        /// Seconds since 1970, a little before the action started.
        started: u64,
    }

    pub fn spawn(command: &mut Command) -> io::Result<(Child, Tree)> {
        // SAFETY: both pointers may be null. The result is checked before use,
        // and nothing else owns it.
        let job = unsafe {
            let job = CreateJobObjectW(null(), null());
            if job.is_null() {
                return Err(io::Error::last_os_error());
            }
            OwnedHandle::from_raw_handle(job)
        };

        let started = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |time| time.as_secs().saturating_sub(1));
        let child = command.spawn()?;
        if let Some(process) = child.raw_handle() {
            // If this fails, `kill` still finds the processes by their parent
            // SAFETY: both handles are open.
            unsafe { AssignProcessToJobObject(job.as_raw_handle(), process) };
        }

        let root = child.id().map(Pid::from_u32);
        Ok((child, Tree { job, root, started }))
    }

    /// Nothing differs here: a job doesn't affect how a process uses the console.
    pub fn spawn_interactive(command: &mut Command) -> io::Result<(Child, Tree)> {
        spawn(command)
    }

    pub fn has_ended(child: &Child) -> bool {
        child.raw_handle().is_none_or(|process| {
            // SAFETY: the handle is open, and no time to wait is given.
            unsafe { WaitForSingleObject(process, 0) == WAIT_OBJECT_0 }
        })
    }

    /// Add the processes started by `known` ones, and return the new ones.
    fn add_descendants(known: &mut BTreeSet<Pid>, started: u64) -> Vec<Pid> {
        let mut system = System::new();
        system.refresh_processes_specifics(ProcessRefreshKind::new());

        let mut added = Vec::new();
        loop {
            let children: Vec<Pid> = system
                .processes()
                .values()
                // An older process had a parent whose ID has since been reused
                .filter(|process| process.start_time() >= started)
                .filter(|process| process.parent().is_some_and(|id| known.contains(&id)))
                .map(|process| process.pid())
                .filter(|id| !known.contains(id))
                .collect();
            if children.is_empty() {
                return added;
            }
            known.extend(&children);
            added.extend(children);
        }
    }

    impl Tree {
        pub fn kill(&self) {
            let Some(root) = self.root else {
                return;
            };
            let mut known = BTreeSet::from([root]);

            // Look again until nothing new turns up, because a process can start
            // another one just before it is stopped
            for pass in 0..10 {
                let found = add_descendants(&mut known, self.started);
                if pass > 0 && found.is_empty() {
                    break;
                }
                found.into_iter().for_each(|id| self.kill_process(id));
                // SAFETY: the handle is open.
                unsafe { TerminateJobObject(self.job.as_raw_handle(), 1) };
            }
        }

        fn kill_process(&self, id: Pid) {
            // SAFETY: the handle is checked before use, and nothing else owns it.
            unsafe {
                let access = PROCESS_TERMINATE | PROCESS_SET_QUOTA;
                let process = OpenProcess(access, 0, id.as_u32());
                if process.is_null() {
                    return;
                }
                let process = OwnedHandle::from_raw_handle(process);
                // Lets `is_running` see it, if it had left the job
                AssignProcessToJobObject(self.job.as_raw_handle(), process.as_raw_handle());
                TerminateProcess(process.as_raw_handle(), 1);
            }
        }

        /// Windows can't remove a folder that a process still uses.
        pub fn is_running(&self) -> bool {
            let mut info = JobAccounting::default();
            // SAFETY: the handle is open, and the buffer has the layout and size
            // that this information class needs.
            let ok = unsafe {
                QueryInformationJobObject(
                    self.job.as_raw_handle(),
                    JOB_OBJECT_BASIC_ACCOUNTING_INFORMATION,
                    (&raw mut info).cast(),
                    size_of::<JobAccounting>() as u32,
                    null_mut(),
                )
            };
            ok != 0 && info.active_processes > 0
        }

        /// Nothing to do: closing a job leaves the processes in it running.
        pub fn release(&mut self) {}
    }
}
