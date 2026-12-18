#![deny(unsafe_op_in_unsafe_fn)]

//! Isolated OS process confinement and storage permission hardening for NCX-Agent.
//!
//! By isolating every minimal platform FFI call inside this small leaf crate, both
//! `ncx-core` and `ncx-gui` retain strict `#![forbid(unsafe_code)]` while gaining:
//! - **Windows**: Win32 Job Objects (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`) so child shells
//!   and their entire grandchild process trees are atomically terminated on timeout, cancel,
//!   or drop, plus user-only NTFS ACL hardening for `%APPDATA%\ncx-agent`.
//! - **Linux**: Landlock LSM filesystem confinement restricting child writes to the active
//!   workspace and `/tmp` (with graceful degradation on older kernels), plus `0o700` storage perms.
//! - **macOS**: Seatbelt (`sandbox-exec`) workspace confinement blocking reads/writes to
//!   `~/.ssh`, `~/.aws`, `~/.gnupg`, and `~/Library/Keychains`, plus `0o700` storage perms.

use std::path::Path;

pub mod monitors;

pub use monitors::{
    CapturedWindow, MonitorInfo, VisibleWindowSnapshot, WindowSnapZone, capture_visible_windows,
    compute_zone_rect, enumerate_monitors, find_monitor_for_point, position_current_process_window,
    position_launched_window, snapshot_visible_windows,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxKind {
    WindowsJobObject,
    LinuxLandlock,
    MacOsSeatbelt,
    FallbackConfinement,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxStatus {
    pub kind: SandboxKind,
    pub active: bool,
    pub label: String,
    pub details: String,
}

/// Probes the active OS confinement mechanism available on this host.
pub fn active_sandbox_status() -> SandboxStatus {
    #[cfg(target_os = "windows")]
    {
        windows_impl::probe_status()
    }
    #[cfg(target_os = "linux")]
    {
        linux_impl::probe_status()
    }
    #[cfg(target_os = "macos")]
    {
        macos_impl::probe_status()
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    {
        SandboxStatus {
            kind: SandboxKind::FallbackConfinement,
            active: false,
            label: "Fallback CWD & Env Confinement".to_owned(),
            details:
                "Workspace CWD confinement, allowlisted environment, and cooperative kill-on-drop."
                    .to_owned(),
        }
    }
}

/// Applies user-only directory permissions to NCX-Agent's local storage directory.
/// - Unix: `chmod 0o700`
/// - Windows: best-effort user-only NTFS ACL via absolute `%SystemRoot%\System32\icacls.exe`
pub fn harden_storage_dir_permissions(dir: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    #[cfg(target_os = "windows")]
    {
        windows_impl::harden_ntfs_acl(dir);
    }
}

/// Builds a macOS Seatbelt (`sandbox-exec`) profile confining writes to `workspace_root` + `/tmp`
/// and blocking credential directories (`~/.ssh`, `~/.aws`, `~/.gnupg`, `~/Library/Keychains`).
pub fn build_macos_seatbelt_profile(workspace_root: &Path, home_dir: Option<&Path>) -> String {
    let ws = escape_seatbelt_path(workspace_root);
    let mut profile = String::from("(version 1)\n(allow default)\n");
    if let Some(home) = home_dir {
        for sensitive in [".ssh", ".aws", ".gnupg", "Library/Keychains"] {
            let p = escape_seatbelt_path(&home.join(sensitive));
            profile.push_str(&format!(
                "(deny file-read* file-write* (subpath \"{p}\"))\n"
            ));
        }
    }
    // Restrict writes strictly to the active workspace and temporary scratch directories.
    profile.push_str("(deny file-write*)\n");
    profile.push_str(&format!("(allow file-write* (subpath \"{ws}\"))\n"));
    profile.push_str("(allow file-write* (subpath \"/tmp\") (subpath \"/private/tmp\") (subpath \"/private/var/folders\") (subpath \"/dev/null\"))\n");
    profile
}

fn escape_seatbelt_path(path: &Path) -> String {
    let s = path.to_string_lossy().replace('\\', "/");
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\n' | '\r' | '\0' => {}
            _ => out.push(ch),
        }
    }
    out
}

/// Returns whether macOS Seatbelt confinement is available on this host.
#[cfg(target_os = "macos")]
pub fn macos_sandbox_exec_path() -> Option<&'static Path> {
    let p = Path::new("/usr/bin/sandbox-exec");
    if p.exists() { Some(p) } else { None }
}

/// Builds a platform-confined shell `std::process::Command` ready to wrap in `tokio::process::Command::from`.
///
/// - **Windows**: prefers trusted admin-owned `%ProgramFiles%\PowerShell\7\pwsh.exe` when installed
///   (fast .NET Core runtime, avoids legacy Windows PowerShell 5.1 `.NET 4.8` / `conhost.exe` hangs
///   on headless Windows Server 2025 runners), falling back to absolute
///   `%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe` without `-ExecutionPolicy Bypass`
///   (paired with `ProcessConfinement::attach_child_pid` for Job Object tree kill).
/// - **macOS**: wraps `/bin/sh -c <command>` inside `/usr/bin/sandbox-exec -p <seatbelt_profile>` when present.
/// - **Linux**: invokes `/bin/sh -c <command>` with a `pre_exec` hook applying Landlock LSM confinement.
pub fn build_confined_shell_command(workspace_root: &Path, command: &str) -> std::process::Command {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = workspace_root;

        // Prefer trusted system-installed PowerShell 7 (`%ProgramFiles%\PowerShell\7\pwsh.exe`).
        // Never searches `%PATH%` or user-writable directories.
        let pwsh_path = std::env::var_os("ProgramFiles")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Program Files"))
            .join("PowerShell")
            .join("7")
            .join("pwsh.exe");

        let mut cmd = if pwsh_path.is_file() {
            let mut c = std::process::Command::new(pwsh_path);
            // Note: `pwsh` 7 only accepts `Text | XML` for `-InputFormat` and handles `Stdio::null()`
            // cleanly without Windows PowerShell 5.1's stdin deadlock.
            c.args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-OutputFormat",
                "Text",
                "-Command",
                command,
            ]);
            c
        } else {
            let system_root = std::env::var_os("SystemRoot")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"));
            let ps_path = system_root
                .join("System32")
                .join("WindowsPowerShell")
                .join("v1.0")
                .join("powershell.exe");
            let mut c = std::process::Command::new(ps_path);
            // `-InputFormat None` prevents Windows PowerShell 5.1 from blocking indefinitely on
            // redirected/NUL stdin (`Stdio::null()` + `CREATE_NO_WINDOW`) in headless/GUI processes.
            c.args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-InputFormat",
                "None",
                "-OutputFormat",
                "Text",
                "-Command",
                command,
            ]);
            c
        };
        cmd.creation_flags(CREATE_NO_WINDOW);
        cmd
    }

    #[cfg(target_os = "macos")]
    {
        if let Some(sandbox_exec) = macos_sandbox_exec_path() {
            let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
            let profile = build_macos_seatbelt_profile(workspace_root, home.as_deref());
            let mut cmd = std::process::Command::new(sandbox_exec);
            cmd.arg("-p")
                .arg(profile)
                .arg("/bin/sh")
                .arg("-c")
                .arg(command);
            cmd
        } else {
            let mut cmd = std::process::Command::new("/bin/sh");
            cmd.args(["-c", command]);
            cmd
        }
    }

    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        let mut cmd = std::process::Command::new("/bin/sh");
        cmd.args(["-c", command]);
        let ws = workspace_root.to_path_buf();
        // SAFETY: `pre_exec` executes in the forked child before `execve`. Our closure only
        // invokes Landlock kernel syscalls via `landlock::Ruleset` and never touches shared
        // async runtime locks or GUI state.
        unsafe {
            cmd.pre_exec(move || linux_impl::restrict_current_process(&ws));
        }
        cmd
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        let _ = workspace_root;
        let mut cmd = std::process::Command::new("/bin/sh");
        cmd.args(["-c", command]);
        cmd
    }
}

/// RAII handle confining a spawned child process tree.
/// On Windows, wraps a Win32 Job Object configured with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`.
/// Dropping this handle atomically terminates the child shell AND all descendant processes.
pub struct ProcessConfinement {
    #[cfg(target_os = "windows")]
    inner: Option<windows_impl::Win32JobGuard>,
}

impl ProcessConfinement {
    /// Creates a new confinement handle for a child process running in `workspace_root`.
    pub fn new(_workspace_root: &Path) -> Self {
        #[cfg(target_os = "windows")]
        {
            Self {
                inner: windows_impl::Win32JobGuard::create().ok(),
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            Self {}
        }
    }

    /// Attaches a newly spawned child PID to this confinement group (Windows Job Object).
    pub fn attach_child_pid(&self, pid: u32) -> bool {
        #[cfg(target_os = "windows")]
        {
            if let Some(job) = &self.inner {
                return job.assign_pid(pid);
            }
            false
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = pid;
            false
        }
    }

    /// Explicitly terminates the entire confined process tree immediately.
    pub fn terminate_all(&mut self) {
        #[cfg(target_os = "windows")]
        {
            if let Some(job) = self.inner.take() {
                job.terminate_and_close();
            }
        }
    }
}

/// Outcome of attempting to acquire NCX-Agent's OS single-instance lock.
pub enum SingleInstanceOutcome {
    /// This process is the primary running instance; keep the guard alive until exit.
    Primary(SingleInstanceGuard),
    /// Another NCX-Agent instance is already running for this user session.
    AlreadyRunning,
}

/// RAII handle holding NCX-Agent's OS-level single-instance lock.
///
/// - **Windows**: session-local Win32 named mutex (`Local\<name>`); automatically released
///   by the OS kernel even on unexpected termination. If another instance is already running,
///   its existing top-level window matching `window_title_prefix` is restored and focused.
/// - **macOS & Linux**: exclusive non-blocking kernel file lock (`File::try_lock`) on a
///   user-private `0o600` lock file inside `lock_dir`; automatically released by the kernel
///   on exit or crash.
pub struct SingleInstanceGuard {
    #[cfg(target_os = "windows")]
    _inner: windows_impl::Win32MutexGuard,
    #[cfg(not(target_os = "windows"))]
    _lock_file: std::fs::File,
}

impl SingleInstanceGuard {
    /// Acquires NCX-Agent's default single-instance lock and focuses any existing `NCX-Agent`
    /// window on Windows if another copy is already running.
    pub fn acquire(lock_dir: &Path) -> std::io::Result<SingleInstanceOutcome> {
        Self::acquire_named(
            lock_dir,
            "NCX-Agent-SingleInstance-Zioteria-v1",
            Some("NCX-Agent"),
        )
    }

    /// Acquires a uniquely named single-instance lock (also used by unit tests).
    pub fn acquire_named(
        lock_dir: &Path,
        name: &str,
        window_title_prefix: Option<&str>,
    ) -> std::io::Result<SingleInstanceOutcome> {
        let safe_name: String = name
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
            .take(96)
            .collect();
        let safe_name = if safe_name.is_empty() {
            "ncx-agent-instance".to_owned()
        } else {
            safe_name
        };

        #[cfg(target_os = "windows")]
        {
            let _ = lock_dir;
            match windows_impl::Win32MutexGuard::acquire(&safe_name, window_title_prefix)? {
                Some(guard) => Ok(SingleInstanceOutcome::Primary(Self { _inner: guard })),
                None => Ok(SingleInstanceOutcome::AlreadyRunning),
            }
        }

        #[cfg(not(target_os = "windows"))]
        {
            let _ = window_title_prefix;
            std::fs::create_dir_all(lock_dir)?;
            let lock_path = lock_dir.join(format!("{safe_name}.lock"));
            let mut opts = std::fs::OpenOptions::new();
            opts.create(true).read(true).write(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            let file = opts.open(&lock_path)?;
            match file.try_lock() {
                Ok(()) => Ok(SingleInstanceOutcome::Primary(Self { _lock_file: file })),
                Err(std::fs::TryLockError::WouldBlock) => Ok(SingleInstanceOutcome::AlreadyRunning),
                Err(std::fs::TryLockError::Error(err)) => Err(err),
            }
        }
    }
}

/// Applies Linux Landlock filesystem confinement inside a child process (`pre_exec` hook).
/// Safe to invoke on older kernels — degrades gracefully if Landlock is unsupported.
#[cfg(target_os = "linux")]
pub fn apply_linux_landlock_to_current_process(workspace_root: &Path) -> std::io::Result<()> {
    linux_impl::restrict_current_process(workspace_root)
}

#[cfg(target_os = "windows")]
mod windows_impl {
    use std::mem::{size_of, zeroed};
    use std::os::windows::process::CommandExt;
    use std::path::Path;
    use std::ptr::null_mut;
    use std::sync::OnceLock;

    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, LocalFree,
    };
    use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectExtendedLimitInformation, SetInformationJobObject, TerminateJobObject,
    };
    use windows_sys::Win32::System::Threading::{
        CreateMutexW, GetCurrentProcess, GetCurrentProcessId, OpenProcess, OpenProcessToken,
        PROCESS_SET_QUOTA, PROCESS_TERMINATE,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
        SW_RESTORE, SetForegroundWindow, ShowWindow,
    };
    use windows_sys::core::BOOL;

    pub struct Win32MutexGuard {
        handle: HANDLE,
    }

    // SAFETY: Win32 kernel Mutex handles are process-global opaque handles that can safely be
    // transferred between threads and closed via `CloseHandle`.
    unsafe impl Send for Win32MutexGuard {}
    unsafe impl Sync for Win32MutexGuard {}

    impl Win32MutexGuard {
        pub fn acquire(
            safe_name: &str,
            window_title_prefix: Option<&str>,
        ) -> std::io::Result<Option<Self>> {
            let mut wide: Vec<u16> = format!("Local\\{safe_name}").encode_utf16().collect();
            wide.push(0);

            // SAFETY: `wide` is a valid NUL-terminated UTF-16 string; null security attributes use
            // the current user's default DACL in the session-local `Local\` kernel namespace.
            let handle = unsafe { CreateMutexW(null_mut(), 0, wide.as_ptr()) };
            if handle.is_null() {
                return Err(std::io::Error::last_os_error());
            }

            // SAFETY: `GetLastError` immediately inspects whether `CreateMutexW` opened an
            // already-existing named mutex owned by a live NCX-Agent instance.
            let last_err = unsafe { GetLastError() };
            if last_err == ERROR_ALREADY_EXISTS {
                // SAFETY: Release our duplicate handle immediately so the primary process remains
                // sole owner of the kernel object.
                unsafe {
                    CloseHandle(handle);
                }
                if let Some(prefix) = window_title_prefix
                    && !prefix.is_empty()
                {
                    focus_existing_window(prefix);
                }
                return Ok(None);
            }

            Ok(Some(Self { handle }))
        }
    }

    impl Drop for Win32MutexGuard {
        fn drop(&mut self) {
            if !self.handle.is_null() {
                // SAFETY: `self.handle` is uniquely owned by this guard and closed exactly once.
                unsafe {
                    CloseHandle(self.handle);
                }
                self.handle = null_mut();
            }
        }
    }

    struct FocusSearch {
        current_pid: u32,
        prefix_utf16: Vec<u16>,
        found: HWND,
    }

    unsafe extern "system" fn enum_windows_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        if lparam == 0 {
            return 0;
        }
        // SAFETY: `lparam` points to the live `FocusSearch` struct on the stack of
        // `focus_existing_window` for the entire synchronous duration of `EnumWindows`.
        let search = unsafe { &mut *(lparam as *mut FocusSearch) };

        let mut pid: u32 = 0;
        // SAFETY: Queries the owning PID of a valid top-level HWND provided by `EnumWindows`.
        unsafe {
            GetWindowThreadProcessId(hwnd, &raw mut pid);
        }
        if pid == 0 || pid == search.current_pid {
            return 1;
        }

        // SAFETY: Querying visibility / minimized state of a valid HWND.
        let visible_or_minimized = unsafe { IsWindowVisible(hwnd) != 0 || IsIconic(hwnd) != 0 };
        if !visible_or_minimized {
            return 1;
        }

        let mut title_buf = [0u16; 256];
        // SAFETY: `title_buf` has exact length 256 u16 elements and `GetWindowTextW` writes at
        // most `len - 1` characters plus NUL.
        let n = unsafe { GetWindowTextW(hwnd, title_buf.as_mut_ptr(), title_buf.len() as i32) };
        if n <= 0 {
            return 1;
        }
        let title_slice = &title_buf[..(n as usize).min(title_buf.len())];
        if title_slice.starts_with(&search.prefix_utf16) {
            search.found = hwnd;
            return 0; // Stop enumeration once primary window is located.
        }
        1
    }

    fn focus_existing_window(title_prefix: &str) {
        // SAFETY: `GetCurrentProcessId` is always safe to call.
        let current_pid = unsafe { GetCurrentProcessId() };
        let mut search = FocusSearch {
            current_pid,
            prefix_utf16: title_prefix.encode_utf16().collect(),
            found: null_mut(),
        };
        // SAFETY: `EnumWindows` synchronously invokes `enum_windows_cb` on this thread while
        // `search` stays pinned on the stack.
        unsafe {
            EnumWindows(Some(enum_windows_cb), (&raw mut search) as LPARAM);
        }
        if !search.found.is_null() {
            // SAFETY: Restoring and focusing the discovered primary NCX-Agent top-level window.
            unsafe {
                if IsIconic(search.found) != 0 {
                    ShowWindow(search.found, SW_RESTORE);
                }
                SetForegroundWindow(search.found);
            }
        }
    }

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    static CURRENT_USER_SID: OnceLock<Option<String>> = OnceLock::new();

    use super::{SandboxKind, SandboxStatus};

    pub struct Win32JobGuard {
        handle: HANDLE,
    }

    // SAFETY: Win32 kernel Job Object handles are process-global opaque kernel handles
    // that can safely be transferred between threads and closed from any thread.
    unsafe impl Send for Win32JobGuard {}
    unsafe impl Sync for Win32JobGuard {}

    impl Win32JobGuard {
        pub fn create() -> std::io::Result<Self> {
            // SAFETY: Calling Win32 CreateJobObjectW with null security attributes and null name
            // creates an anonymous kernel Job Object owned by this process.
            let handle = unsafe { CreateJobObjectW(null_mut(), null_mut()) };
            if handle.is_null() {
                return Err(std::io::Error::last_os_error());
            }

            // SAFETY: JOBOBJECT_EXTENDED_LIMIT_INFORMATION is a plain C repr struct;
            // zero-initialization is valid for all fields prior to setting LimitFlags.
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { zeroed() };
            info.BasicLimitInformation.LimitFlags =
                JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;

            // SAFETY: `handle` is a valid Job Object handle; `info` has valid layout and exact byte size.
            let ok = unsafe {
                SetInformationJobObject(
                    handle,
                    JobObjectExtendedLimitInformation,
                    (&raw const info).cast(),
                    size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                )
            };
            if ok == 0 {
                let err = std::io::Error::last_os_error();
                // SAFETY: `handle` is non-null and owned exclusively by this function on error.
                unsafe {
                    CloseHandle(handle);
                }
                return Err(err);
            }

            Ok(Self { handle })
        }

        pub fn assign_pid(&self, pid: u32) -> bool {
            // SAFETY: Opening a process with minimal required rights (SET_QUOTA | TERMINATE)
            // for Job assignment; handle is validated non-null and closed unconditionally.
            let proc_handle = unsafe { OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid) };
            if proc_handle.is_null() {
                return false;
            }
            // SAFETY: Both `self.handle` (valid Job Object) and `proc_handle` (valid process) are live.
            let assigned = unsafe { AssignProcessToJobObject(self.handle, proc_handle) } != 0;
            // SAFETY: Close the temporary process handle immediately after assignment.
            unsafe {
                CloseHandle(proc_handle);
            }
            assigned
        }

        pub fn terminate_and_close(self) {
            // SAFETY: `self.handle` is a valid Job Object; terminating kills all assigned processes.
            unsafe {
                TerminateJobObject(self.handle, 1);
            }
            // Drop closes `self.handle`.
        }
    }

    impl Drop for Win32JobGuard {
        fn drop(&mut self) {
            if !self.handle.is_null() {
                // SAFETY: `self.handle` is uniquely owned by this guard and closed exactly once.
                unsafe {
                    CloseHandle(self.handle);
                }
                self.handle = null_mut();
            }
        }
    }

    pub fn probe_status() -> SandboxStatus {
        match Win32JobGuard::create() {
            Ok(_guard) => SandboxStatus {
                kind: SandboxKind::WindowsJobObject,
                active: true,
                label: "Windows Job Object Confinement".to_owned(),
                details: "Child shells and descendant process trees are confined via Win32 Job Objects (KILL_ON_JOB_CLOSE) + user-only NTFS storage ACLs.".to_owned(),
            },
            Err(e) => SandboxStatus {
                kind: SandboxKind::FallbackConfinement,
                active: false,
                label: "Windows Fallback Confinement".to_owned(),
                details: format!("Win32 Job Object unavailable ({e}); using cooperative kill-on-drop."),
            },
        }
    }

    fn resolve_current_user_sid() -> Option<&'static str> {
        CURRENT_USER_SID
            .get_or_init(|| {
                let mut token: HANDLE = null_mut();
                // SAFETY: Opens the current process token with read-only TOKEN_QUERY access;
                // handle is unconditionally closed below.
                let opened =
                    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token) };
                if opened == 0 || token.is_null() {
                    return None;
                }

                let mut needed: u32 = 0;
                // SAFETY: First call queries required buffer byte size with null buffer.
                unsafe {
                    GetTokenInformation(token, TokenUser, null_mut(), 0, &raw mut needed);
                }
                if needed == 0 || needed > 4096 {
                    // SAFETY: `token` is non-null and uniquely owned here.
                    unsafe {
                        CloseHandle(token);
                    }
                    return None;
                }

                // Allocate aligned storage large enough for TOKEN_USER + SID payload.
                let mut buf = vec![0usize; (needed as usize).div_ceil(size_of::<usize>())];
                // SAFETY: `buf` is pointer-aligned and at least `needed` bytes long.
                let ok = unsafe {
                    GetTokenInformation(
                        token,
                        TokenUser,
                        buf.as_mut_ptr().cast(),
                        needed,
                        &raw mut needed,
                    )
                };
                // SAFETY: `token` is no longer needed; close immediately.
                unsafe {
                    CloseHandle(token);
                }
                if ok == 0 {
                    return None;
                }

                // SAFETY: `GetTokenInformation(TokenUser)` populated a valid `TOKEN_USER` header in `buf`.
                let sid = unsafe { (*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid };
                if sid.is_null() {
                    return None;
                }

                let mut wide_ptr: *mut u16 = null_mut();
                // SAFETY: Converts valid PSID to a NUL-terminated UTF-16 string allocated via LocalAlloc.
                let converted = unsafe { ConvertSidToStringSidW(sid, &raw mut wide_ptr) };
                if converted == 0 || wide_ptr.is_null() {
                    return None;
                }

                // SAFETY: `wide_ptr` is a valid NUL-terminated UTF-16 string allocated by Windows;
                // bounded scan (max 256 chars) prevents unbounded reads, and `LocalFree` frees it once.
                let sid_str = unsafe {
                    let mut len = 0usize;
                    while len < 256 && *wide_ptr.add(len) != 0 {
                        len += 1;
                    }
                    let slice = std::slice::from_raw_parts(wide_ptr, len);
                    let s = String::from_utf16_lossy(slice);
                    LocalFree(wide_ptr.cast());
                    s
                };

                if sid_str.starts_with("S-1-")
                    && sid_str
                        .bytes()
                        .all(|b| b.is_ascii_digit() || matches!(b, b'S' | b'-'))
                {
                    Some(sid_str)
                } else {
                    None
                }
            })
            .as_deref()
    }

    pub fn harden_ntfs_acl(dir: &Path) {
        let Some(sid) = resolve_current_user_sid() else {
            return;
        };
        let system_root = std::env::var_os("SystemRoot")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"));
        let icacls = system_root.join("System32").join("icacls.exe");
        if !icacls.exists() {
            return;
        }
        // Grant exact user SID + NT AUTHORITY\SYSTEM (*S-1-5-18) full control and strip inherited ACEs.
        let grant_user = format!("*{sid}:(OI)(CI)F");
        let _ = std::process::Command::new(icacls)
            .arg(dir)
            .args([
                "/inheritance:r",
                "/grant:r",
                &grant_user,
                "/grant:r",
                "*S-1-5-18:(OI)(CI)F",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
}

#[cfg(target_os = "linux")]
mod linux_impl {
    use std::path::Path;

    use landlock::{
        ABI, Access, AccessFs, Ruleset, RulesetAttr, RulesetCreatedAttr, RulesetStatus,
        path_beneath_rules,
    };

    use super::{SandboxKind, SandboxStatus};

    pub fn probe_status() -> SandboxStatus {
        let abi = ABI::V5;
        let supported = Ruleset::default()
            .handle_access(AccessFs::from_all(abi))
            .is_ok();
        if supported {
            SandboxStatus {
                kind: SandboxKind::LinuxLandlock,
                active: true,
                label: "Linux Landlock LSM Confinement".to_owned(),
                details: "Child processes confined to workspace + /tmp writes via kernel Landlock LSM + 0o700 storage permissions.".to_owned(),
            }
        } else {
            SandboxStatus {
                kind: SandboxKind::FallbackConfinement,
                active: false,
                label: "Linux Fallback Confinement".to_owned(),
                details: "Kernel Landlock unavailable; using CWD confinement, allowlisted env, and 0o700 storage permissions.".to_owned(),
            }
        }
    }

    pub fn restrict_current_process(workspace_root: &Path) -> std::io::Result<()> {
        let abi = ABI::V5;
        let read_only = AccessFs::from_read(abi);
        let read_write = AccessFs::from_all(abi);

        let Ok(ruleset) = Ruleset::default().handle_access(read_write) else {
            return Ok(());
        };
        let Ok(created) = ruleset.create() else {
            return Ok(());
        };
        let ro_paths = [
            "/usr", "/bin", "/sbin", "/lib", "/lib64", "/etc", "/dev", "/proc",
        ];
        let Ok(created) = created.add_rules(path_beneath_rules(ro_paths, read_only)) else {
            return Ok(());
        };
        let rw_paths = [workspace_root, Path::new("/tmp")];
        let Ok(created) = created.add_rules(path_beneath_rules(rw_paths, read_write)) else {
            return Ok(());
        };
        if let Ok(status) = created.restrict_self() {
            let _ = matches!(
                status.ruleset,
                RulesetStatus::FullyEnforced | RulesetStatus::PartiallyEnforced
            );
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
mod macos_impl {
    use super::{SandboxKind, SandboxStatus, macos_sandbox_exec_path};

    pub fn probe_status() -> SandboxStatus {
        if macos_sandbox_exec_path().is_some() {
            SandboxStatus {
                kind: SandboxKind::MacOsSeatbelt,
                active: true,
                label: "macOS Seatbelt (sandbox-exec) Confinement".to_owned(),
                details: "Child shells confined to workspace + /tmp writes with ~/.ssh, ~/.aws, ~/.gnupg, and Keychains denied.".to_owned(),
            }
        } else {
            SandboxStatus {
                kind: SandboxKind::FallbackConfinement,
                active: false,
                label: "macOS Fallback Confinement".to_owned(),
                details:
                    "sandbox-exec unavailable; using CWD confinement and allowlisted environment."
                        .to_owned(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probes_active_os_sandbox_status() {
        let status = active_sandbox_status();
        assert!(!status.label.is_empty());
        assert!(!status.details.is_empty());
        #[cfg(target_os = "windows")]
        {
            assert_eq!(status.kind, SandboxKind::WindowsJobObject);
            assert!(status.active);
        }
    }

    #[test]
    fn builds_safe_macos_seatbelt_profile_blocking_secrets() {
        let profile = build_macos_seatbelt_profile(
            Path::new("/Users/dev/project\"quote"),
            Some(Path::new("/Users/dev")),
        );
        assert!(profile.contains("(deny file-write*)"));
        assert!(profile.contains("/Users/dev/.ssh"));
        assert!(profile.contains("/Users/dev/.aws"));
        assert!(profile.contains("Library/Keychains"));
        assert!(profile.contains(r#"/Users/dev/project\"quote"#));
    }

    #[test]
    fn process_confinement_creates_and_drops_cleanly() {
        let dir = std::env::temp_dir();
        let mut conf = ProcessConfinement::new(&dir);
        conf.terminate_all();
    }

    #[test]
    fn single_instance_guard_blocks_duplicate_and_releases_on_drop() {
        let dir = std::env::temp_dir().join("ncx-agent-single-instance-test");
        let name = format!("ncx-agent-test-lock-{}", std::process::id());

        let first = SingleInstanceGuard::acquire_named(&dir, &name, None)
            .expect("primary single-instance lock acquisition should succeed");
        assert!(
            matches!(first, SingleInstanceOutcome::Primary(_)),
            "first acquisition must become Primary"
        );

        let second = SingleInstanceGuard::acquire_named(&dir, &name, None)
            .expect("second single-instance check should not error");
        assert!(
            matches!(second, SingleInstanceOutcome::AlreadyRunning),
            "second acquisition while primary is alive must report AlreadyRunning"
        );

        drop(first);

        let third = SingleInstanceGuard::acquire_named(&dir, &name, None)
            .expect("lock acquisition after drop should succeed");
        assert!(
            matches!(third, SingleInstanceOutcome::Primary(_)),
            "lock must be released cleanly when primary guard drops"
        );
        drop(third);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_shell_command_disables_stdin_and_interactive_prompts() {
        let dir = std::env::temp_dir();
        let cmd = build_confined_shell_command(&dir, "Write-Output ok");
        let prog = cmd.get_program().to_string_lossy().to_ascii_lowercase();
        let args: Vec<String> = cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        if prog.ends_with("pwsh.exe") {
            assert_eq!(
                args,
                vec![
                    "-NoLogo",
                    "-NoProfile",
                    "-NonInteractive",
                    "-OutputFormat",
                    "Text",
                    "-Command",
                    "Write-Output ok",
                ]
            );
        } else {
            assert!(
                prog.ends_with("powershell.exe"),
                "unexpected shell program: {prog}"
            );
            assert_eq!(
                args,
                vec![
                    "-NoLogo",
                    "-NoProfile",
                    "-NonInteractive",
                    "-InputFormat",
                    "None",
                    "-OutputFormat",
                    "Text",
                    "-Command",
                    "Write-Output ok",
                ]
            );
        }
    }
}
