//! Signal handlers only record cancellation. The owner checks it after acquiring
//! a handle, so an interrupt cannot strand a partially created resource.
use std::{
    io,
    sync::atomic::{AtomicI32, Ordering},
};

static SIGNAL: AtomicI32 = AtomicI32::new(0);

pub fn exit_code() -> Option<i32> {
    let n = SIGNAL.load(Ordering::Relaxed);
    (n != 0).then_some(128 + n)
}

#[cfg(unix)]
pub fn install() -> io::Result<()> {
    extern "C" fn record(number: i32) {
        SIGNAL.store(number, Ordering::Relaxed);
    }
    for number in [libc::SIGTERM, libc::SIGINT] {
        // SAFETY: the static handler only performs a lock-free atomic store.
        if unsafe { libc::signal(number, record as *const () as libc::sighandler_t) }
            == libc::SIG_ERR
        {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

#[cfg(windows)]
pub fn install() -> io::Result<()> {
    use windows_sys::Win32::System::Console::*;
    unsafe extern "system" fn record(event: u32) -> i32 {
        let number = match event {
            CTRL_C_EVENT => 2,
            CTRL_BREAK_EVENT => 21,
            _ => return 0,
        };
        SIGNAL.store(number, Ordering::Relaxed);
        1
    }
    // SAFETY: the handler and its storage live until process exit.
    if unsafe { SetConsoleCtrlHandler(Some(record), 1) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
