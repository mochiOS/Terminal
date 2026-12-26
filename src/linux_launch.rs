//! A real Linux PTY child. No shell command string is evaluated by Terminal.
use crate::settings::Profile;
use std::{
    fs::File,
    io,
    os::unix::process::CommandExt,
    process::{Command, Stdio},
};
pub(crate) fn spawn(profile: &Profile, slave: &File) -> io::Result<libc::pid_t> {
    let mut command = Command::new(&profile.program);
    command
        .args(&profile.arguments)
        .env("TERM", "xterm-256color")
        .env("COLORTERM", "truecolor")
        .stdin(Stdio::from(slave.try_clone()?))
        .stdout(Stdio::from(slave.try_clone()?))
        .stderr(Stdio::from(slave.try_clone()?));
    if !profile.directory.is_empty() {
        command.current_dir(&profile.directory);
    }
    // Only async-signal-safe operations run in the post-fork child.
    unsafe {
        command.pre_exec(|| {
            // A launcher running in the background can ignore or block terminal
            // signals. Start the new interactive session with its own defaults.
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = libc::SIG_DFL;
            libc::sigemptyset(&mut action.sa_mask);
            let mut signals = std::mem::zeroed();
            libc::sigemptyset(&mut signals);
            for signal in [
                libc::SIGINT,
                libc::SIGQUIT,
                libc::SIGTSTP,
                libc::SIGTTIN,
                libc::SIGTTOU,
                libc::SIGHUP,
            ] {
                if libc::sigaction(signal, &action, std::ptr::null_mut()) < 0
                    || libc::sigaddset(&mut signals, signal) < 0
                {
                    return Err(io::Error::last_os_error());
                }
            }
            if libc::sigprocmask(libc::SIG_UNBLOCK, &signals, std::ptr::null_mut()) < 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::setsid() < 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::ioctl(0, libc::TIOCSCTTY, 0) < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let child = command.spawn()?;
    Ok(child.id() as libc::pid_t)
}
