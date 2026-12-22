#[cfg(unix)]
use std::os::fd::RawFd;

pub struct WakeSender {
    #[cfg(unix)]
    write_fd: RawFd,
}

impl WakeSender {
    /// Creates a new wake channel. On Unix, returns `(WakeSender, Some(read_fd))` where
    /// `read_fd` is owned by the caller (e.g., `vim.uv.new_pipe():open(fd)`).
    /// On non-Unix platforms, returns `(WakeSender, None)`.
    pub fn new() -> std::io::Result<(Self, Option<i32>)> {
        #[cfg(unix)]
        {
            let mut fds = [0 as libc::c_int; 2];
            if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
                return Err(std::io::Error::last_os_error());
            }

            let read_fd = fds[0];
            let write_fd = fds[1];

            for &fd in &[read_fd, write_fd] {
                unsafe {
                    let flags = libc::fcntl(fd, libc::F_GETFL);
                    if flags != -1 {
                        libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
                    }
                    let fd_flags = libc::fcntl(fd, libc::F_GETFD);
                    if fd_flags != -1 {
                        libc::fcntl(fd, libc::F_SETFD, fd_flags | libc::FD_CLOEXEC);
                    }
                }
            }

            Ok((Self { write_fd }, Some(read_fd)))
        }

        #[cfg(not(unix))]
        {
            Ok((Self {}, None))
        }
    }

    pub fn wake(&self) {
        #[cfg(unix)]
        {
            let byte: u8 = 1;
            let _ = unsafe { libc::write(self.write_fd, &byte as *const u8 as *const libc::c_void, 1) };
        }
    }
}

#[cfg(unix)]
impl Drop for WakeSender {
    fn drop(&mut self) {
        unsafe {
            libc::close(self.write_fd);
        }
    }
}
