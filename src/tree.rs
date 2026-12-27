//! One emulator launch owns one process group or Windows job. Observe leader
//! exit separately; a wrapper can exit while its descendants still hold the AVD.
use crate::cancel;
use std::{
    io,
    process::{Command, ExitStatus},
    thread,
    time::{Duration, Instant},
};

const GRACE: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(40);

#[cfg(unix)]
pub struct Tree(std::process::Child);

#[cfg(unix)]
impl Tree {
    pub fn start(mut cmd: Command) -> io::Result<Self> {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0).spawn().map(Self)
    }

    fn leader(&mut self) -> io::Result<Option<ExitStatus>> {
        self.0.try_wait()
    }

    fn signal(&self, signal: i32) -> io::Result<()> {
        // SAFETY: process_group(0) gave this child its own group with this ID.
        if unsafe { libc::killpg(self.0.id() as i32, signal) } != 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(libc::ESRCH) {
                return Err(error);
            }
        }
        Ok(())
    }

    pub fn stop(&mut self) -> io::Result<()> {
        self.signal(libc::SIGTERM)?;
        let start = Instant::now();
        while self.0.try_wait()?.is_none() && start.elapsed() < GRACE {
            thread::sleep(POLL);
        }
        self.signal(libc::SIGKILL)?;
        until_stopped(|| self.0.try_wait())
    }
}

#[cfg(windows)]
pub struct Tree(Box<dyn process_wrap::std::ChildWrapper>);

#[cfg(windows)]
impl Tree {
    pub fn start(cmd: Command) -> io::Result<Self> {
        use process_wrap::std::{CommandWrap, CreationFlags, JobObject, KillOnDrop};
        use windows_sys::Win32::System::Threading::CREATE_NEW_PROCESS_GROUP;
        // JobObject spawns suspended and resumes only after successful assignment.
        CommandWrap::from(cmd)
            .wrap(CreationFlags(CREATE_NEW_PROCESS_GROUP))
            .wrap(JobObject)
            .wrap(KillOnDrop)
            .spawn()
            .map(Self)
    }

    fn leader(&mut self) -> io::Result<Option<ExitStatus>> {
        // Look through KillOnDrop and JobObject for the leader only. Calling
        // try_wait on the outer wrapper would also wait for surviving workers.
        self.0.inner_mut().inner_mut().try_wait()
    }

    pub fn stop(&mut self) -> io::Result<()> {
        self.0.start_kill()?;
        until_stopped(|| self.0.try_wait())
    }
}

fn until_stopped(mut poll: impl FnMut() -> io::Result<Option<ExitStatus>>) -> io::Result<()> {
    let start = Instant::now();
    while poll()?.is_none() {
        if start.elapsed() >= GRACE {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Command tree did not stop",
            ));
        }
        thread::sleep(POLL);
    }
    Ok(())
}

impl Tree {
    pub fn wait(&mut self) -> io::Result<i32> {
        loop {
            if let Some(code) = cancel::exit_code() {
                return Ok(code);
            }
            if let Some(status) = self.leader()? {
                #[cfg(unix)]
                {
                    use std::os::unix::process::ExitStatusExt;
                    if let Some(signal) = status.signal() {
                        return Ok(128 + signal);
                    }
                }
                return Ok(status.code().unwrap_or(1));
            }
            thread::sleep(POLL);
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use process_wrap::std::{ChildWrapper, CommandWrap, CommandWrapper, JobObject, KillOnDrop};
    use std::os::windows::io::{AsHandle, BorrowedHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

    // Simulate a job assignment error by offering a query-only handle. Keep the
    // original child's normal kill/wait operations available for rollback.
    #[derive(Debug)]
    struct Restricted(Box<dyn ChildWrapper>, OwnedHandle);
    impl ChildWrapper for Restricted {
        fn inner(&self) -> &dyn ChildWrapper {
            self.0.as_ref()
        }
        fn inner_mut(&mut self) -> &mut dyn ChildWrapper {
            self.0.as_mut()
        }
        fn into_inner(self: Box<Self>) -> Box<dyn ChildWrapper> {
            self.0
        }
        fn process_handle(&self) -> Option<BorrowedHandle<'_>> {
            Some(self.1.as_handle())
        }
    }

    #[derive(Debug)]
    struct Restrict;
    impl CommandWrapper for Restrict {
        fn wrap_child(
            &mut self,
            mut child: Box<dyn ChildWrapper>,
            _: &CommandWrap,
        ) -> io::Result<Box<dyn ChildWrapper>> {
            // SAFETY: this pid belongs to the just-spawned child. The returned
            // handle, when non-null, is owned exclusively by this test wrapper.
            let handle = unsafe {
                OpenProcess(
                    PROCESS_QUERY_LIMITED_INFORMATION,
                    0,
                    child.try_inner_child().unwrap().id(),
                )
            };
            if handle.is_null() {
                let _ = child.start_kill();
                let _ = child.wait();
                panic!("Cannot open test process");
            }
            Ok(Box::new(Restricted(child, unsafe {
                OwnedHandle::from_raw_handle(handle)
            })))
        }
    }

    #[test]
    fn failed_job_assignment_never_runs_user_command() {
        let root = tempfile::tempdir().unwrap();
        let mut cmd = Command::new("cmd.exe");
        cmd.current_dir(root.path())
            .args(["/d", "/c", "echo started>marker"]);
        let error = CommandWrap::from(cmd)
            .wrap(Restrict)
            .wrap(JobObject)
            .wrap(KillOnDrop)
            .spawn()
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert!(!root.path().join("marker").exists());
    }
}
