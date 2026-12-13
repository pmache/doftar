//! The few Unix-only std extension traits the backend leans on, given a Windows
//! stand-in so the shared code compiles unchanged on both systems.
//!
//! On Unix every item here is a re-export of the std trait. On Windows:
//! - `OsStrExt::as_bytes` / `OsStringExt::from_vec` use the encoded (WTF-8) bytes,
//!   which are UTF-8 for every valid Windows name and round-trip exactly.
//! - `MetadataExt` maps times to Unix seconds + nanoseconds and synthesises
//!   `mode` from the read-only attribute. Stable std has no volume serial or
//!   file index yet, so `dev()` is 0 and `ino()` is a hash of the creation time,
//!   last write time, size and attributes: equal for one file, and in practice
//!   distinct for two. Identity checks that must be exact also compare
//!   canonical paths.

#[cfg(unix)]
pub use std::os::unix::ffi::{OsStrExt, OsStringExt};
#[cfg(unix)]
pub use std::os::unix::fs::MetadataExt;
#[cfg(unix)]
#[allow(unused_imports)]
pub use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
#[allow(dead_code)]
mod win {
    use std::ffi::{OsStr, OsString};
    use std::os::windows::fs::MetadataExt as _;

    pub trait OsStrExt {
        fn as_bytes(&self) -> &[u8];
        fn from_bytes(b: &[u8]) -> &Self;
    }
    impl OsStrExt for OsStr {
        fn as_bytes(&self) -> &[u8] {
            self.as_encoded_bytes()
        }
        fn from_bytes(b: &[u8]) -> &OsStr {
            // SAFETY: callers pass bytes taken from `as_bytes` (possibly cut at an
            // ASCII byte) or valid UTF-8, both of which are valid encoded bytes.
            unsafe { OsStr::from_encoded_bytes_unchecked(b) }
        }
    }

    pub trait OsStringExt {
        fn from_vec(v: Vec<u8>) -> Self;
        fn into_vec(self) -> Vec<u8>;
    }
    impl OsStringExt for OsString {
        fn from_vec(v: Vec<u8>) -> OsString {
            // SAFETY: as in `OsStrExt::from_bytes`.
            unsafe { OsString::from_encoded_bytes_unchecked(v) }
        }
        fn into_vec(self) -> Vec<u8> {
            self.into_encoded_bytes()
        }
    }

    /// 100 ns ticks between 1601-01-01 and 1970-01-01.
    const EPOCH_DIFF: i64 = 116_444_736_000_000_000;

    fn secs(ft: u64) -> i64 {
        (ft as i64 - EPOCH_DIFF).div_euclid(10_000_000)
    }
    fn nsec(ft: u64) -> i64 {
        (ft as i64 - EPOCH_DIFF).rem_euclid(10_000_000) * 100
    }

    pub trait MetadataExt {
        fn dev(&self) -> u64;
        fn ino(&self) -> u64;
        fn nlink(&self) -> u64;
        fn mode(&self) -> u32;
        fn uid(&self) -> u32;
        fn gid(&self) -> u32;
        fn blocks(&self) -> u64;
        fn blksize(&self) -> u64;
        fn mtime(&self) -> i64;
        fn mtime_nsec(&self) -> i64;
        fn atime(&self) -> i64;
        fn atime_nsec(&self) -> i64;
        fn ctime(&self) -> i64;
        fn ctime_nsec(&self) -> i64;
    }

    impl MetadataExt for std::fs::Metadata {
        fn dev(&self) -> u64 {
            0
        }
        fn ino(&self) -> u64 {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (self.creation_time(), self.last_write_time(), self.file_size(), self.file_attributes()).hash(&mut h);
            h.finish()
        }
        fn nlink(&self) -> u64 {
            1
        }
        fn mode(&self) -> u32 {
            let ro = self.file_attributes() & 0x1 != 0;
            let kind = if self.is_dir() {
                0o040000
            } else if self.file_type().is_symlink() {
                0o120000
            } else {
                0o100000
            };
            let perm = match (self.is_dir(), ro) {
                (true, _) => 0o755,
                (false, false) => 0o644,
                (false, true) => 0o444,
            };
            kind | perm
        }
        fn uid(&self) -> u32 {
            0
        }
        fn gid(&self) -> u32 {
            0
        }
        fn blocks(&self) -> u64 {
            self.file_size().div_ceil(512)
        }
        fn blksize(&self) -> u64 {
            4096
        }
        fn mtime(&self) -> i64 {
            secs(self.last_write_time())
        }
        fn mtime_nsec(&self) -> i64 {
            nsec(self.last_write_time())
        }
        fn atime(&self) -> i64 {
            secs(self.last_access_time())
        }
        fn atime_nsec(&self) -> i64 {
            nsec(self.last_access_time())
        }
        // Windows has no inode change time; creation time is the closest stable stamp.
        fn ctime(&self) -> i64 {
            secs(self.creation_time())
        }
        fn ctime_nsec(&self) -> i64 {
            nsec(self.creation_time())
        }
    }

    /// Unix permission bits have no Windows meaning; these keep call sites compiling.
    pub trait OpenOptionsExt {
        fn mode(&mut self, _mode: u32) -> &mut Self;
    }
    impl OpenOptionsExt for std::fs::OpenOptions {
        fn mode(&mut self, _mode: u32) -> &mut Self {
            self
        }
    }

    pub trait PermissionsExt {
        fn from_mode(mode: u32) -> Self;
        fn mode(&self) -> u32;
        fn set_mode(&mut self, mode: u32);
    }
    impl PermissionsExt for std::fs::Permissions {
        fn from_mode(mode: u32) -> Self {
            // Permissions has no public constructor; start from a fresh temp file's.
            let mut p = std::fs::metadata(std::env::temp_dir()).map(|m| m.permissions()).expect("temp dir metadata");
            p.set_readonly(mode & 0o200 == 0);
            p
        }
        fn mode(&self) -> u32 {
            if self.readonly() { 0o444 } else { 0o644 }
        }
        fn set_mode(&mut self, mode: u32) {
            self.set_readonly(mode & 0o200 == 0);
        }
    }
}

/// `std::os::unix::fs::symlink` on both systems. Windows needs to know whether
/// the target is a folder, and needs Developer Mode or admin rights to succeed.
pub fn symlink(target: &std::path::Path, link: &std::path::Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link)
    }
    #[cfg(windows)]
    {
        let resolved = link.parent().map_or_else(|| target.to_path_buf(), |p| p.join(target));
        if resolved.is_dir() {
            std::os::windows::fs::symlink_dir(target, link)
        } else {
            std::os::windows::fs::symlink_file(target, link)
        }
    }
}

/// Extended attributes on the item itself (links are not followed).
/// Linux uses real xattrs. Windows keeps each attribute in an NTFS alternate
/// data stream named after it (`file.txt:user.xdg.tags`), which Explorer copies
/// along with the file. Other filesystems report `Unsupported`.
#[cfg(not(target_os = "macos"))]
pub mod xattr {
    use std::io;
    use std::path::Path;

    #[cfg(unix)]
    fn c(p: &[u8]) -> io::Result<std::ffi::CString> {
        std::ffi::CString::new(p).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))
    }

    /// `Ok(None)` when the item has no such attribute.
    #[cfg(unix)]
    pub fn get(path: &Path, name: &str) -> io::Result<Option<Vec<u8>>> {
        use super::OsStrExt;
        let (p, n) = (c(path.as_os_str().as_bytes())?, c(name.as_bytes())?);
        let mut buf = vec![0u8; 1024];
        for _ in 0..3 {
            // SAFETY: valid C strings and a buffer of the length given.
            let got = unsafe { libc::lgetxattr(p.as_ptr(), n.as_ptr(), buf.as_mut_ptr().cast(), buf.len()) };
            if got >= 0 {
                buf.truncate(got as usize);
                return Ok(Some(buf));
            }
            let err = io::Error::last_os_error();
            match err.raw_os_error() {
                Some(libc::ENODATA) => return Ok(None),
                Some(libc::ERANGE) => {
                    // SAFETY: a null buffer asks for the value's size.
                    let need = unsafe { libc::lgetxattr(p.as_ptr(), n.as_ptr(), std::ptr::null_mut(), 0) };
                    if need < 0 {
                        return Err(io::Error::last_os_error());
                    }
                    buf.resize(need as usize, 0);
                }
                _ => return Err(err),
            }
        }
        Err(io::Error::from(io::ErrorKind::Other))
    }

    #[cfg(unix)]
    pub fn set(path: &Path, name: &str, value: &[u8]) -> io::Result<()> {
        use super::OsStrExt;
        let (p, n) = (c(path.as_os_str().as_bytes())?, c(name.as_bytes())?);
        // SAFETY: valid C strings and a value of the length given.
        let rc = unsafe { libc::lsetxattr(p.as_ptr(), n.as_ptr(), value.as_ptr().cast(), value.len(), 0) };
        if rc == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
    }

    /// Succeeds when the attribute was already absent.
    #[cfg(unix)]
    pub fn remove(path: &Path, name: &str) -> io::Result<()> {
        use super::OsStrExt;
        let (p, n) = (c(path.as_os_str().as_bytes())?, c(name.as_bytes())?);
        // SAFETY: valid C strings.
        let rc = unsafe { libc::lremovexattr(p.as_ptr(), n.as_ptr()) };
        if rc == 0 {
            return Ok(());
        }
        let err = io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::ENODATA) { Ok(()) } else { Err(err) }
    }

    /// Names of the item's attributes. Empty when it has none or the filesystem has no xattrs.
    #[cfg(unix)]
    pub fn list(path: &Path) -> Vec<Vec<u8>> {
        use super::OsStrExt;
        let Ok(p) = c(path.as_os_str().as_bytes()) else { return Vec::new() };
        // SAFETY: a null buffer asks for the list's size; then a buffer of that length.
        unsafe {
            let n = libc::llistxattr(p.as_ptr(), std::ptr::null_mut(), 0);
            if n <= 0 {
                return Vec::new();
            }
            let mut list = vec![0u8; n as usize];
            let n = libc::llistxattr(p.as_ptr(), list.as_mut_ptr().cast(), list.len());
            if n <= 0 {
                return Vec::new();
            }
            list[..n as usize].split(|&b| b == 0).filter(|s| !s.is_empty()).map(<[u8]>::to_vec).collect()
        }
    }

    #[cfg(windows)]
    fn stream(path: &Path, name: &str) -> io::Result<std::path::PathBuf> {
        if name.is_empty() || name.contains([':', '\\', '/']) {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        }
        let mut s = path.as_os_str().to_owned();
        s.push(":");
        s.push(name);
        Ok(s.into())
    }

    #[cfg(windows)]
    pub fn get(path: &Path, name: &str) -> io::Result<Option<Vec<u8>>> {
        match std::fs::read(stream(path, name)?) {
            Ok(v) => Ok(Some(v)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                // A missing stream and a missing file look alike; tell them apart.
                std::fs::symlink_metadata(path)?;
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }

    #[cfg(windows)]
    pub fn set(path: &Path, name: &str, value: &[u8]) -> io::Result<()> {
        std::fs::symlink_metadata(path)?;
        std::fs::write(stream(path, name)?, value)
    }

    #[cfg(windows)]
    pub fn remove(path: &Path, name: &str) -> io::Result<()> {
        match std::fs::remove_file(stream(path, name)?) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            r => r,
        }
    }

    /// NTFS copies alternate data streams with the file, so nothing needs listing.
    #[cfg(windows)]
    pub fn list(_path: &Path) -> Vec<Vec<u8>> {
        Vec::new()
    }
}

/// Asks process `pid` to stop (SIGTERM on Unix, TerminateProcess on Windows).
#[allow(dead_code)]
pub fn terminate(pid: u32) {
    #[cfg(unix)]
    unsafe {
        libc::kill(pid as i32, libc::SIGTERM);
    }
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
        let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if !h.is_null() {
            TerminateProcess(h, 1);
            CloseHandle(h);
        }
    }
}

/// True while process `pid` runs (including when it belongs to another user).
#[allow(dead_code)]
pub fn pid_alive(pid: u32) -> bool {
    #[cfg(unix)]
    unsafe {
        libc::kill(pid as i32, 0) == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ACCESS_DENIED, STILL_ACTIVE};
        use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return GetLastError() == ERROR_ACCESS_DENIED;
        }
        let mut code = 0u32;
        let ok = GetExitCodeProcess(h, &mut code) != 0;
        CloseHandle(h);
        ok && code == STILL_ACTIVE as u32
    }
}

/// The local time as `YYYY-MM-DD HH:MM:SS`.
pub fn local_time() -> String {
    #[cfg(unix)]
    {
        let secs = unsafe { libc::time(std::ptr::null_mut()) };
        let mut t: libc::tm = unsafe { std::mem::zeroed() };
        if unsafe { libc::localtime_r(&secs, &mut t) }.is_null() {
            return secs.to_string();
        }
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            t.tm_year + 1900,
            t.tm_mon + 1,
            t.tm_mday,
            t.tm_hour,
            t.tm_min,
            t.tm_sec
        )
    }
    #[cfg(windows)]
    {
        let mut t: windows_sys::Win32::Foundation::SYSTEMTIME = unsafe { std::mem::zeroed() };
        unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t) };
        format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
    }
}

#[cfg(windows)]
pub(crate) fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt as _;
    s.encode_wide().chain(std::iter::once(0)).collect()
}

/// Renames `from` to `to` only if nothing is at `to` (MoveFileExW without REPLACE_EXISTING).
#[cfg(windows)]
pub fn rename_noreplace(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
    let (f, t) = (wide(from.as_os_str()), wide(to.as_os_str()));
    // SAFETY: both are NUL-terminated UTF-16 strings.
    if unsafe { MoveFileExW(f.as_ptr(), t.as_ptr(), 0) } != 0 {
        Ok(())
    } else {
        let e = std::io::Error::last_os_error();
        // ERROR_ALREADY_EXISTS / ERROR_FILE_EXISTS read as AlreadyExists, like EEXIST.
        match e.raw_os_error() {
            Some(80) | Some(183) => Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists)),
            _ => Err(e),
        }
    }
}

/// The account that owns `path`, as `DOMAIN\user` or just `user`.
#[cfg(windows)]
pub fn owner_name(path: &std::path::Path) -> String {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{GetNamedSecurityInfoW, SE_FILE_OBJECT};
    use windows_sys::Win32::Security::{LookupAccountSidW, OWNER_SECURITY_INFORMATION, PSID, SID_NAME_USE};
    let p = wide(path.as_os_str());
    let mut owner: PSID = std::ptr::null_mut();
    let mut sd = std::ptr::null_mut();
    // SAFETY: out-pointers are valid; `sd` is freed with LocalFree below.
    let rc = unsafe {
        GetNamedSecurityInfoW(
            p.as_ptr(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut sd,
        )
    };
    if rc != 0 || owner.is_null() {
        return String::new();
    }
    let mut name = [0u16; 256];
    let mut domain = [0u16; 256];
    let (mut nl, mut dl) = (name.len() as u32, domain.len() as u32);
    let mut kind: SID_NAME_USE = 0;
    // SAFETY: buffers of the lengths given.
    let ok = unsafe {
        LookupAccountSidW(std::ptr::null(), owner, name.as_mut_ptr(), &mut nl, domain.as_mut_ptr(), &mut dl, &mut kind)
    } != 0;
    unsafe { LocalFree(sd) };
    if !ok {
        return String::new();
    }
    let n = String::from_utf16_lossy(&name[..nl as usize]);
    let d = String::from_utf16_lossy(&domain[..dl as usize]);
    if d.is_empty() { n } else { format!("{d}\\{n}") }
}

/// The current user's SID as text (`S-1-5-21-…`), which names their Recycle Bin folder.
#[cfg(windows)]
pub fn user_sid() -> Option<String> {
    use windows_sys::Win32::Foundation::{CloseHandle, LocalFree};
    use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows_sys::Win32::Security::{GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    static SID: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    SID.get_or_init(|| unsafe {
        let mut token = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let mut buf = vec![0u8; 256];
        let mut len = 0u32;
        let ok = GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), buf.len() as u32, &mut len) != 0;
        CloseHandle(token);
        if !ok {
            return None;
        }
        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut s: *mut u16 = std::ptr::null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut s) == 0 {
            return None;
        }
        let n = (0..).take_while(|&i| *s.add(i) != 0).count();
        let out = String::from_utf16_lossy(std::slice::from_raw_parts(s, n));
        LocalFree(s.cast());
        Some(out)
    })
    .clone()
}

/// The folders `server` shares, as Explorer lists them for `\\server`: disk shares only,
/// without the hidden admin shares (`C$`, `ADMIN$`).
#[cfg(windows)]
pub fn server_shares(server: &str) -> Result<Vec<String>, String> {
    use windows_sys::Win32::NetworkManagement::NetManagement::{NetApiBufferFree, MAX_PREFERRED_LENGTH};
    use windows_sys::Win32::Storage::FileSystem::{NetShareEnum, SHARE_INFO_1, STYPE_DISKTREE, STYPE_MASK, STYPE_SPECIAL};
    let name = wide(std::ffi::OsStr::new(&format!(r"\\{server}")));
    let mut buf: *mut u8 = std::ptr::null_mut();
    let (mut read, mut total) = (0u32, 0u32);
    // SAFETY: `name` is NUL-terminated. On success `buf` holds `read` SHARE_INFO_1 records,
    // whose strings are NUL-terminated, until NetApiBufferFree releases it.
    unsafe {
        let rc = NetShareEnum(name.as_ptr(), 1, &mut buf, MAX_PREFERRED_LENGTH, &mut read, &mut total, std::ptr::null_mut());
        if rc != 0 {
            if !buf.is_null() {
                NetApiBufferFree(buf.cast());
            }
            return Err(format!("{} (\\\\{server})", std::io::Error::from_raw_os_error(rc as i32)));
        }
        let infos = std::slice::from_raw_parts(buf as *const SHARE_INFO_1, read as usize);
        let out = infos
            .iter()
            .filter(|i| i.shi1_type & STYPE_MASK == STYPE_DISKTREE && i.shi1_type & STYPE_SPECIAL == 0)
            .map(|i| {
                let p = i.shi1_netname;
                let n = (0..).take_while(|&k| *p.add(k) != 0).count();
                String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
            })
            .collect();
        NetApiBufferFree(buf.cast());
        Ok(out)
    }
}

/// Fixed and removable drive roots, `C:\` first.
#[cfg(windows)]
pub fn drive_roots() -> Vec<std::path::PathBuf> {
    let mask = unsafe { windows_sys::Win32::Storage::FileSystem::GetLogicalDrives() };
    (0..26u8)
        .filter(|i| mask & (1 << i) != 0)
        .map(|i| std::path::PathBuf::from(format!("{}:\\", (b'A' + i) as char)))
        .collect()
}

/// The `GetDriveTypeW` kind of a drive root: 2 removable, 3 fixed, 4 network, 5 CD, 6 RAM disk.
#[cfg(windows)]
pub fn drive_type(root: &std::path::Path) -> u32 {
    let w = wide(root.as_os_str());
    unsafe { windows_sys::Win32::Storage::FileSystem::GetDriveTypeW(w.as_ptr()) }
}

/// The volume label of a drive root, if it has one.
#[cfg(windows)]
pub fn volume_label(root: &std::path::Path) -> Option<String> {
    let w = wide(root.as_os_str());
    let mut name = [0u16; 261];
    let ok = unsafe {
        windows_sys::Win32::Storage::FileSystem::GetVolumeInformationW(
            w.as_ptr(),
            name.as_mut_ptr(),
            name.len() as u32,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            0,
        )
    } != 0;
    let n = name.iter().position(|&c| c == 0).unwrap_or(0);
    (ok && n > 0).then(|| String::from_utf16_lossy(&name[..n]))
}
