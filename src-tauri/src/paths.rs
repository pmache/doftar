//! Filenames on Linux are bytes, but everything crossing the webview bridge is
//! a UTF-8 string. A name that is not UTF-8 would arrive as a lossy `�` and
//! every operation on it would fail with ENOENT. Each non-UTF-8 byte maps to a
//! private-use char (U+E000..U+E0FF) when a path goes out, and back to the same
//! byte when a path comes in. UTF-8 paths pass through unchanged.

//!
//! On Windows the bridge speaks POSIX-shaped paths so the webview code can keep
//! treating "/" as the separator and a leading "/" as "absolute": `C:\a\b` goes
//! out as `/C:/a/b`, a UNC path `\\srv\share\x` as `//srv/share/x`, and the bare
//! root `/` stands for "This PC" (the list of drives).

use std::ffi::{OsStr, OsString};
#[cfg(unix)]
use crate::compat::OsStrExt;
use std::path::{Path, PathBuf};

#[cfg_attr(windows, allow(dead_code))]
const BASE: u32 = 0xE000;
#[cfg_attr(windows, allow(dead_code))]
const TOP: u32 = BASE + 256;

/// The path as a bridge string. Identity when it is already UTF-8.
#[cfg(windows)]
pub fn encode(p: &Path) -> String {
    win::encode(p)
}

#[cfg(unix)]
pub fn encode(p: &Path) -> String {
    let b = p.as_os_str().as_bytes();
    if let Ok(s) = std::str::from_utf8(b) {
        return s.to_string();
    }
    let mut s = String::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match std::str::from_utf8(&b[i..]) {
            Ok(rest) => {
                s.push_str(rest);
                break;
            }
            Err(e) => {
                let v = e.valid_up_to();
                if v > 0 {
                    // SAFE: valid_up_to bytes are valid UTF-8.
                    s.push_str(unsafe { std::str::from_utf8_unchecked(&b[i..i + v]) });
                    i += v;
                }
                let l = e.error_len().unwrap_or(1).min(b.len() - i);
                for &x in &b[i..i + l] {
                    // U+E000 + u8 is always a valid char.
                    s.push(char::from_u32(BASE + x as u32).unwrap());
                }
                i += l;
            }
        }
    }
    s
}

#[cfg(windows)]
fn decode(s: &str) -> PathBuf {
    win::decode(s)
}

#[cfg(unix)]
fn decode(s: &str) -> PathBuf {
    // macOS file names are always UTF-8, so a private-use char there is a real one.
    if cfg!(target_os = "macos") || !s.chars().any(|c| (BASE..TOP).contains(&(c as u32))) {
        return PathBuf::from(s);
    }
    let mut b = Vec::with_capacity(s.len());
    let mut buf = [0u8; 4];
    for c in s.chars() {
        let u = c as u32;
        if (BASE..TOP).contains(&u) {
            b.push((u - BASE) as u8);
        } else {
            b.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
        }
    }
    PathBuf::from(OsStr::from_bytes(&b))
}

/// What `real` accepts: everything `Path::new` accepts, plus owned strings.
pub trait Real {
    fn into_path(self) -> PathBuf;
}
impl Real for &str {
    fn into_path(self) -> PathBuf {
        decode(self)
    }
}
impl Real for &&str {
    fn into_path(self) -> PathBuf {
        decode(self)
    }
}
impl Real for String {
    fn into_path(self) -> PathBuf {
        decode(&self)
    }
}
impl Real for &String {
    fn into_path(self) -> PathBuf {
        decode(self)
    }
}
impl Real for &Path {
    fn into_path(self) -> PathBuf {
        self.to_path_buf()
    }
}
impl Real for PathBuf {
    fn into_path(self) -> PathBuf {
        self
    }
}
impl Real for &PathBuf {
    fn into_path(self) -> PathBuf {
        self.clone()
    }
}
impl Real for &OsStr {
    fn into_path(self) -> PathBuf {
        PathBuf::from(self)
    }
}
impl Real for &OsString {
    fn into_path(self) -> PathBuf {
        PathBuf::from(self)
    }
}
impl Real for &&String {
    fn into_path(self) -> PathBuf {
        decode(self)
    }
}
impl Real for OsString {
    fn into_path(self) -> PathBuf {
        PathBuf::from(self)
    }
}

/// `Path::new` that undoes `encode` for paths arriving from the webview.
/// Harmless for any string without private-use chars.
pub fn real<T: Real>(arg: T) -> PathBuf {
    arg.into_path()
}

/// The bridge form of Windows paths. Pure string work, so it is tested on every OS.
#[cfg_attr(not(windows), allow(dead_code))]
pub mod win {
    use std::path::{Path, PathBuf};

    /// `C:\a\b` → `/C:/a/b`, `\\srv\share\x` → `//srv/share/x`. Verbatim prefixes go.
    pub fn encode_str(native: &str) -> String {
        let mut s = native;
        if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
            return format!("//{}", rest.replace('\\', "/"));
        }
        if let Some(rest) = s.strip_prefix(r"\\?\") {
            s = rest;
        }
        if let Some(rest) = s.strip_prefix(r"\\") {
            return format!("//{}", rest.replace('\\', "/"));
        }
        let b = s.as_bytes();
        if b.len() >= 2 && b[1] == b':' && b[0].is_ascii_alphabetic() {
            let drive = (b[0] as char).to_ascii_uppercase();
            let rest = s[2..].replace('\\', "/");
            let rest = rest.trim_end_matches('/');
            return format!("/{drive}:{rest}");
        }
        s.replace('\\', "/")
    }

    /// The inverse of `encode_str`. Native Windows strings pass through.
    pub fn decode_str(s: &str) -> String {
        if let Some(rest) = s.strip_prefix("//") {
            return format!(r"\\{}", rest.replace('/', "\\"));
        }
        let b = s.as_bytes();
        if b.len() >= 3 && b[0] == b'/' && b[2] == b':' && b[1].is_ascii_alphabetic() {
            let drive = (b[1] as char).to_ascii_uppercase();
            let rest = s[3..].replace('/', "\\");
            return if rest.is_empty() { format!("{drive}:\\") } else { format!("{drive}:{rest}") };
        }
        if b.len() >= 2 && b[1] == b':' {
            return s.replace('/', "\\");
        }
        s.to_string()
    }

    pub fn encode(p: &Path) -> String {
        encode_str(&p.to_string_lossy())
    }

    pub fn decode(s: &str) -> PathBuf {
        PathBuf::from(decode_str(s))
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn round_trips() {
            for (native, bridge) in [
                (r"C:\", "/C:"),
                (r"C:\Users\a b\x.txt", "/C:/Users/a b/x.txt"),
                (r"\\srv\share\dir", "//srv/share/dir"),
                (r"D:\ünï\Ω", "/D:/ünï/Ω"),
            ] {
                assert_eq!(encode_str(native), bridge);
                assert_eq!(decode_str(bridge), native);
            }
            assert_eq!(encode_str(r"\\?\C:\x"), "/C:/x");
            assert_eq!(encode_str(r"\\?\UNC\srv\s"), "//srv/s");
            assert_eq!(decode_str("/"), "/");
            assert_eq!(decode_str(r"C:\x"), r"C:\x");
            assert_eq!(decode_str("c:/x/y"), r"c:\x\y");
        }
    }
}
