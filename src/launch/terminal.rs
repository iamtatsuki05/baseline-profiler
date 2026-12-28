use std::{
    fs::OpenOptions,
    io,
    os::{
        fd::{AsFd, AsRawFd, OwnedFd, RawFd},
        unix::{
            fs::OpenOptionsExt,
            process::{CommandExt, ExitStatusExt},
        },
    },
    process::{Child, Command, ExitStatus},
};

pub(super) struct Terminal {
    parent: libc::pid_t,
    child: Option<libc::pid_t>,
    tty: Option<OwnedFd>,
    initially_owned: bool,
}

fn foreground(fd: RawFd, group: libc::pid_t) -> io::Result<()> {
    unsafe {
        let mut blocked = std::mem::zeroed();
        let mut previous = std::mem::zeroed();
        libc::sigemptyset(&mut blocked);
        libc::sigaddset(&mut blocked, libc::SIGTTOU);
        if libc::sigprocmask(libc::SIG_BLOCK, &blocked, &mut previous) == -1 {
            return Err(io::Error::last_os_error());
        }
        let result = libc::tcsetpgrp(fd, group);
        let error = io::Error::last_os_error();
        libc::sigprocmask(libc::SIG_SETMASK, &previous, std::ptr::null_mut());
        if result == -1 { Err(error) } else { Ok(()) }
    }
}

impl Terminal {
    pub(super) fn spawn(command: &mut Command) -> io::Result<(Child, Self)> {
        let parent = unsafe { libc::getpgrp() };
        // Password prompts and readline can use the controlling terminal even
        // when stdin is redirected. Do not change any of the child's streams.
        let tty = if unsafe { libc::tcgetpgrp(libc::STDIN_FILENO) } >= 0 {
            Some(io::stdin().as_fd().try_clone_to_owned()?)
        } else {
            OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOCTTY)
                .open("/dev/tty")
                .ok()
                .map(OwnedFd::from)
        };
        let fd = tty.as_ref().map(AsRawFd::as_raw_fd);
        let mut terminal = Self {
            parent,
            child: None,
            tty,
            initially_owned: fd.is_some_and(|fd| unsafe { libc::tcgetpgrp(fd) } == parent),
        };
        command.process_group(0);
        if let Some(fd) = fd {
            unsafe {
                command.pre_exec(move || {
                    // Transfer before exec so the child's first read cannot race SIGTTIN.
                    if libc::tcgetpgrp(fd) == parent {
                        foreground(fd, libc::getpgrp())?;
                    }
                    Ok(())
                });
            }
        }
        let child = command.spawn()?;
        terminal.child = Some(child.id() as libc::pid_t);
        Ok((child, terminal))
    }

    fn restore(&self) -> io::Result<()> {
        let Some(tty) = &self.tty else { return Ok(()) };
        let fd = tty.as_raw_fd();
        let current = unsafe { libc::tcgetpgrp(fd) };
        let owns = match self.child {
            Some(child) => current == child,
            // Failed exec has already reaped the child, but can leave its group foreground.
            None => {
                self.initially_owned
                    && current > 0
                    && unsafe {
                        libc::kill(-current, 0) == -1
                            && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
                    }
            }
        };
        if owns {
            foreground(fd, self.parent)
        } else {
            Ok(())
        }
    }

    pub(super) fn wait(&self, child: &mut Child) -> io::Result<ExitStatus> {
        let Some(tty) = &self.tty else {
            return child.wait();
        };
        let fd = tty.as_raw_fd();
        let pid = child.id() as libc::pid_t;
        loop {
            let mut status = 0;
            let result = unsafe { libc::waitpid(pid, &mut status, libc::WUNTRACED) };
            if result == -1 {
                let error = io::Error::last_os_error();
                if error.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(error);
            }
            if libc::WIFSTOPPED(status) {
                self.restore()?;
                // Stop only this launcher, never its caller's process group or pipeline.
                unsafe {
                    libc::raise(libc::SIGSTOP);
                }
                if unsafe { libc::tcgetpgrp(fd) } == self.parent {
                    foreground(fd, pid)?;
                }
                unsafe {
                    libc::kill(-pid, libc::SIGCONT);
                }
            } else {
                return Ok(ExitStatus::from_raw(status));
            }
        }
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        if let Err(error) = self.restore() {
            eprintln!("prof: could not restore terminal foreground: {error}");
        }
    }
}
