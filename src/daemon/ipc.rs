//! The daemon's control endpoint: a Unix socket, or a named pipe on Windows.
//!
//! Holding it is what makes a process *the* daemon. It is claimed before
//! anything else is touched, so a second daemon stops without disturbing the
//! first one's files, microphone or hotkeys.

use anyhow::Result;
use std::path::Path;
use std::time::Duration;

/// Set for the process that replaces a restarting daemon.
pub const RESTART_ENV: &str = "VOICR_RESTARTING";

/// Claim the endpoint. A restarted daemon waits for the old one to let go.
pub async fn claim(path: &Path) -> Result<Endpoint> {
    let mut attempts = if std::env::var_os(RESTART_ENV).is_some() {
        100
    } else {
        1
    };
    loop {
        attempts -= 1;
        match Endpoint::bind(path) {
            Err(_) if attempts > 0 => tokio::time::sleep(Duration::from_millis(100)).await,
            result => return result,
        }
    }
}

#[cfg(unix)]
pub struct Endpoint {
    listener: tokio::net::UnixListener,
    path: std::path::PathBuf,
    /// Released by the kernel however the process ends.
    _lock: std::fs::File,
}

#[cfg(unix)]
impl Endpoint {
    fn bind(path: &Path) -> Result<Self> {
        use anyhow::Context as _;
        use std::os::unix::fs::PermissionsExt;

        let mut lock_path = path.as_os_str().to_owned();
        lock_path.push(".lock");
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&lock_path)
            .with_context(|| format!("Could not create a lock next to {}", path.display()))?;
        // Also ask the socket: a daemon from before the lock existed has none.
        if lock.try_lock().is_err() || std::os::unix::net::UnixStream::connect(path).is_ok() {
            anyhow::bail!(already_running(path));
        }

        // We are the only daemon, so whatever is there is a leftover.
        if let Err(e) = std::fs::remove_file(path) {
            if e.kind() != std::io::ErrorKind::NotFound {
                return Err(e).with_context(|| format!("Could not replace {}", path.display()));
            }
        }
        let listener = tokio::net::UnixListener::bind(path)
            .with_context(|| format!("Could not listen on {}", path.display()))?;
        // Only the owning user may send commands or read transcriptions. The
        // default socket is also inside a 0700 directory.
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;

        Ok(Self {
            listener,
            path: path.to_path_buf(),
            _lock: lock,
        })
    }

    pub async fn accept(&mut self) -> std::io::Result<tokio::net::UnixStream> {
        self.listener.accept().await.map(|(stream, _)| stream)
    }
}

#[cfg(unix)]
impl Drop for Endpoint {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn already_running(path: &Path) -> String {
    format!(
        "voicr daemon is already running (it holds {}). Stop it with: voicr send shutdown",
        path.display()
    )
}

#[cfg(windows)]
pub use windows::Endpoint;

#[cfg(windows)]
mod windows {
    use super::*;
    use std::ffi::c_void;
    use std::io;
    use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
    use windows_sys::Win32::Foundation::{CloseHandle, LocalFree, ERROR_ACCESS_DENIED, HANDLE};
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::{
        GetTokenInformation, TokenUser, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    pub struct Endpoint {
        name: std::ffi::OsString,
        security: OwnerOnly,
        /// The instance waiting for the next client.
        waiting: Option<NamedPipeServer>,
    }

    impl Endpoint {
        pub(super) fn bind(path: &Path) -> Result<Self> {
            let mut endpoint = Self {
                name: path.as_os_str().to_owned(),
                security: OwnerOnly::new()?,
                waiting: None,
            };
            endpoint.waiting = Some(endpoint.create(true).map_err(|e| {
                // The first instance can only be created while no other exists.
                if e.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) {
                    anyhow::anyhow!(already_running(path))
                } else {
                    anyhow::anyhow!("Could not create {}: {}", path.display(), e)
                }
            })?);
            Ok(endpoint)
        }

        fn create(&self, first: bool) -> io::Result<NamedPipeServer> {
            let mut attributes = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: self.security.0,
                bInheritHandle: 0,
            };
            // SAFETY: `attributes` and the descriptor it points to outlive the call.
            unsafe {
                ServerOptions::new()
                    .first_pipe_instance(first)
                    .create_with_security_attributes_raw(
                        &self.name,
                        &mut attributes as *mut _ as *mut c_void,
                    )
            }
        }

        pub async fn accept(&mut self) -> io::Result<NamedPipeServer> {
            let server = match self.waiting.take() {
                Some(server) => self.waiting.insert(server),
                None => self.waiting.insert(self.create(false)?),
            };
            let connected = server.connect().await;
            let server = self.waiting.take();
            // Have the next instance ready before handing this one over. If that
            // fails it is tried again on the next call.
            self.waiting = self.create(false).ok();
            connected?;
            server.ok_or_else(|| io::Error::other("pipe instance missing"))
        }
    }

    /// A security descriptor that gives the current user, and nobody else,
    /// access. The default for pipes lets every account read them.
    struct OwnerOnly(*mut c_void);

    // SAFETY: an immutable heap block, only read after creation.
    unsafe impl Send for OwnerOnly {}
    unsafe impl Sync for OwnerOnly {}

    impl OwnerOnly {
        fn new() -> io::Result<Self> {
            let sddl = format!("D:P(A;;GA;;;{})", current_user_sid()?);
            let sddl: Vec<u16> = sddl.encode_utf16().chain(Some(0)).collect();
            let mut descriptor = std::ptr::null_mut();
            // SAFETY: `sddl` is null-terminated; `descriptor` receives a block
            // that is freed in `drop`.
            let ok = unsafe {
                ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    sddl.as_ptr(),
                    SDDL_REVISION_1,
                    &mut descriptor,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(Self(descriptor))
        }
    }

    impl Drop for OwnerOnly {
        fn drop(&mut self) {
            // SAFETY: allocated by the conversion function in `new`.
            unsafe { LocalFree(self.0) };
        }
    }

    fn current_user_sid() -> io::Result<String> {
        // SAFETY: every pointer refers to a live local, the buffer is aligned
        // for TOKEN_USER, and each handle and block is released once.
        unsafe {
            let mut token: HANDLE = std::ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return Err(io::Error::last_os_error());
            }
            // Room for TOKEN_USER plus the largest possible SID (68 bytes).
            let mut buffer = [0u64; 32];
            let mut length = 0;
            let ok = GetTokenInformation(
                token,
                TokenUser,
                buffer.as_mut_ptr() as *mut c_void,
                size_of_val(&buffer) as u32,
                &mut length,
            );
            let error = io::Error::last_os_error();
            CloseHandle(token);
            if ok == 0 {
                return Err(error);
            }

            let user = &*(buffer.as_ptr() as *const TOKEN_USER);
            let mut text: *mut u16 = std::ptr::null_mut();
            if ConvertSidToStringSidW(user.User.Sid, &mut text) == 0 {
                return Err(io::Error::last_os_error());
            }
            let length = (0..).take_while(|i| *text.add(*i) != 0).count();
            let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text, length));
            LocalFree(text as *mut c_void);
            Ok(sid)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn sid_of_the_current_user_is_readable() {
            assert!(current_user_sid().unwrap().starts_with("S-1-"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    fn test_path(dir: &Path) -> std::path::PathBuf {
        #[cfg(windows)]
        return Path::new(r"\\.\pipe").join(dir.file_name().unwrap());
        #[cfg(unix)]
        return dir.join("test.sock");
    }

    #[tokio::test]
    async fn only_one_daemon_holds_the_endpoint() {
        let dir = crate::test_util::TempDir::new("ipc");
        let path = test_path(&dir);
        assert!(!crate::client::is_running(&path).await);

        let mut first = claim(&path).await.unwrap();
        let error = claim(&path).await.err().expect("second claim must fail");
        assert!(error.to_string().contains("already running"), "{error}");

        // The failed attempt did not disturb the first daemon.
        for _ in 0..3 {
            let client = tokio::spawn({
                let path = path.clone();
                async move {
                    let mut seen = String::new();
                    let command = serde_json::json!({"cmd": "x"});
                    crate::client::request(&path, &command, |line| {
                        seen = line.to_string();
                        false
                    })
                    .await
                    .unwrap();
                    seen
                }
            });
            let mut server = first.accept().await.unwrap();
            let mut buffer = [0u8; 12];
            server.read_exact(&mut buffer).await.unwrap();
            assert_eq!(&buffer, b"{\"cmd\":\"x\"}\n");
            server.write_all(b"hello\n").await.unwrap();
            assert_eq!(client.await.unwrap(), "hello");
        }

        // Windows finishes closing a pipe in the background.
        drop(first);
        for _ in 0..100 {
            if claim(&path).await.is_ok() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("the endpoint was not released");
    }
}
