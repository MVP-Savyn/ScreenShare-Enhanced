//! OS-level child process containment (reused pattern from CinemaCord).
//! Guarantees zero zombie processes when Discord closes or crashes.

use std::process::Child as StdChild;
use tokio::process::{Child as TokioChild, Command as TokioCommand};
use tokio_util::sync::CancellationToken;

#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE},
    System::{
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
            SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        },
        Threading::{OpenProcess, WaitForSingleObject, INFINITE, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE},
    },
};

#[cfg(windows)]
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub struct ProcessGuard {
    #[cfg(windows)]
    job: usize,
}

impl ProcessGuard {
    pub fn new() -> Self {
        #[cfg(windows)]
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if !job.is_null() && job != INVALID_HANDLE_VALUE {
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    &info as *const _ as *const _,
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                );
                return Self { job: job as usize };
            }
            Self { job: 0 }
        }
        #[cfg(not(windows))]
        {
            Self {}
        }
    }

    pub fn prepare_command(cmd: &mut TokioCommand) {
        #[cfg(windows)]
        {
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        #[cfg(target_os = "linux")]
        unsafe {
            cmd.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                Ok(())
            });
        }
        cmd.kill_on_drop(true);
    }

    pub fn assign_tokio_child(&self, child: &TokioChild) {
        #[cfg(windows)]
        if let Some(pid) = child.id() {
            self.assign_pid(pid);
        }
        #[cfg(not(windows))]
        let _ = child;
    }

    #[allow(dead_code)]
    pub fn assign_std_child(&self, child: &StdChild) {
        #[cfg(windows)]
        self.assign_pid(child.id());
        #[cfg(not(windows))]
        let _ = child;
    }

    #[cfg(windows)]
    pub fn assign_pid(&self, pid: u32) {
        if self.job == 0 || pid == 0 {
            return;
        }
        unsafe {
            const ACCESS: u32 = 0x0100 | PROCESS_TERMINATE;
            let h = OpenProcess(ACCESS, 0, pid);
            if !h.is_null() && h != INVALID_HANDLE_VALUE {
                let _ = AssignProcessToJobObject(self.job as HANDLE, h);
                CloseHandle(h);
            }
        }
    }
}

impl Drop for ProcessGuard {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            if self.job != 0 {
                CloseHandle(self.job as HANDLE);
                self.job = 0;
            }
        }
    }
}

pub fn spawn_parent_watchdog(parent_pid: Option<u32>, shutdown: CancellationToken) {
    if let Some(ppid) = parent_pid.filter(|&p| p > 0) {
        let token = shutdown.clone();
        std::thread::Builder::new()
            .name("ss-parent-pid-watch".to_string())
            .spawn(move || {
                #[cfg(windows)]
                unsafe {
                    let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, ppid);
                    if !h.is_null() && h != INVALID_HANDLE_VALUE {
                        WaitForSingleObject(h, INFINITE);
                        CloseHandle(h);
                    }
                    token.cancel();
                }
                #[cfg(unix)]
                {
                    loop {
                        if token.is_cancelled() {
                            break;
                        }
                        let alive = unsafe { libc::kill(ppid as libc::pid_t, 0) } == 0
                            || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM);
                        if !alive {
                            token.cancel();
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(500));
                    }
                }
            })
            .ok();
    }

    if parent_pid.is_some() {
        let token = shutdown;
        std::thread::Builder::new()
            .name("ss-stdin-watch".to_string())
            .spawn(move || {
                use std::io::Read;
                let mut stdin = std::io::stdin();
                let mut buf = [0u8; 64];
                loop {
                    match stdin.read(&mut buf) {
                        Ok(0) | Err(_) => {
                            token.cancel();
                            break;
                        }
                        Ok(_) => continue,
                    }
                }
            })
            .ok();
    }
}
