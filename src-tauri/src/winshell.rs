//! Windows stand-ins for the Linux desktop integration in `openwith::linux` and
//! `fsops::terminal`: default apps through the shell association API, "Open
//! With" from Start menu shortcuts, Explorer for reveal, and Windows Terminal,
//! PowerShell or Command Prompt for terminals.

use crate::openwith::AppInfo;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::compat::wide;

/// File kinds that Windows runs instead of opening as a document.
pub const RUNS_BY_KIND: [&str; 22] = [
    "exe", "com", "bat", "cmd", "ps1", "psm1", "msi", "msix", "msixbundle", "appx", "vbs", "vbe", "js",
    "jse", "wsf", "wsh", "scr", "hta", "cpl", "msc", "reg", "lnk",
];

/// (exe name, menu name). See `open_terminal`.
pub const TERMINALS: [(&str, &str); 6] = [
    ("wt", "Windows Terminal"),
    ("pwsh", "PowerShell"),
    ("powershell", "Windows PowerShell"),
    ("cmd", "Command Prompt"),
    ("alacritty", "Alacritty"),
    ("wezterm-gui", "WezTerm"),
];

/// Executable names of editors, in preference order.
pub const EDITORS: [&str; 9] = [
    "code",
    "code-insiders",
    "cursor",
    "windsurf",
    "zed",
    "subl",
    "notepad++",
    "VSCodium",
    "notepad",
];

/// Folders that hold installed apps not on PATH.
fn app_dirs() -> Vec<PathBuf> {
    let mut v = Vec::new();
    let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
    if let Some(l) = env("LOCALAPPDATA") {
        v.push(l.join("Microsoft\\WindowsApps"));
        v.push(l.join("Programs\\Microsoft VS Code"));
        v.push(l.join("Programs\\Microsoft VS Code Insiders"));
        v.push(l.join("Programs\\cursor"));
        v.push(l.join("Programs\\Windsurf"));
        v.push(l.join("Programs\\Zed"));
        v.push(l.join("Programs\\VSCodium"));
    }
    for k in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(p) = env(k) {
            v.push(p.join("Microsoft VS Code"));
            v.push(p.join("Sublime Text"));
            v.push(p.join("Notepad++"));
            v.push(p.join("PowerShell\\7"));
            v.push(p.join("Alacritty"));
            v.push(p.join("WezTerm"));
            v.push(p.join("VSCodium"));
        }
    }
    if let Some(w) = env("SystemRoot") {
        v.push(w.join("System32"));
        v.push(w.join("System32\\WindowsPowerShell\\v1.0"));
        v.push(w.clone());
    }
    v
}

/// The full path of `exe` (without `.exe`) on PATH or in a known app folder.
pub fn find_exe(exe: &str) -> Option<PathBuf> {
    let file = format!("{exe}.exe");
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .chain(app_dirs())
        .map(|d| d.join(&file))
        .find(|p| p.is_file())
}

/// `desktop_path` on Windows: an id is an executable name.
pub fn desktop_path(id: &str) -> Option<String> {
    find_exe(id).map(|p| crate::paths::encode(&p))
}

/// A friendly name from the executable's file description, else its file name.
pub fn desktop_name(path: &str) -> Option<String> {
    let p = crate::paths::real(path);
    let stem = p.file_stem()?.to_string_lossy().to_string();
    Some(match stem.to_ascii_lowercase().as_str() {
        "code" => "Visual Studio Code".into(),
        "code - insiders" | "code-insiders" => "VS Code Insiders".into(),
        "cursor" => "Cursor".into(),
        "windsurf" => "Windsurf".into(),
        "zed" => "Zed".into(),
        "subl" | "sublime_text" => "Sublime Text".into(),
        "notepad++" => "Notepad++".into(),
        "vscodium" | "codium" => "VSCodium".into(),
        "notepad" => "Notepad".into(),
        _ => stem,
    })
}

fn assoc(ext: &str, what: i32) -> Option<String> {
    use windows_sys::Win32::UI::Shell::{AssocQueryStringW, ASSOCF_INIT_IGNOREUNKNOWN, ASSOCF_NOTRUNCATE};
    let e = wide(OsStr::new(&format!(".{ext}")));
    let verb = wide(OsStr::new("open"));
    let mut buf = vec![0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: buffer of the length given; strings NUL-terminated.
    let hr = unsafe {
        AssocQueryStringW(
            (ASSOCF_INIT_IGNOREUNKNOWN | ASSOCF_NOTRUNCATE) as _,
            what as _,
            e.as_ptr(),
            verb.as_ptr(),
            buf.as_mut_ptr(),
            &mut len,
        )
    };
    if hr != 0 {
        return None;
    }
    let n = buf.iter().position(|&c| c == 0).unwrap_or(len as usize);
    let s = String::from_utf16_lossy(&buf[..n]);
    (!s.is_empty()).then_some(s)
}

/// The default app for the file's kind, then the installed editors for text-like files.
pub fn apps_for(path: &str) -> Vec<AppInfo> {
    use windows_sys::Win32::UI::Shell::{ASSOCSTR_EXECUTABLE, ASSOCSTR_FRIENDLYAPPNAME};
    let p = crate::paths::real(path);
    let mut apps = Vec::new();
    if let Some(ext) = p.extension().map(|e| e.to_string_lossy().to_lowercase()) {
        if let Some(exe) = assoc(&ext, ASSOCSTR_EXECUTABLE).filter(|e| Path::new(e).is_file()) {
            let name = assoc(&ext, ASSOCSTR_FRIENDLYAPPNAME)
                .unwrap_or_else(|| Path::new(&exe).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default());
            apps.push(AppInfo { name, path: crate::paths::encode(Path::new(&exe)), is_default: true });
        }
    }
    for id in EDITORS {
        if let Some(exe) = desktop_path(id) {
            if apps.iter().any(|a: &AppInfo| a.path.eq_ignore_ascii_case(&exe)) {
                continue;
            }
            let name = desktop_name(&exe).unwrap_or_else(|| id.to_string());
            apps.push(AppInfo { name, path: exe, is_default: false });
        }
    }
    apps
}

/// Start menu shortcuts, for the "open with another app" chooser.
pub fn all_apps() -> Vec<AppInfo> {
    let mut roots = Vec::new();
    if let Some(p) = std::env::var_os("ProgramData") {
        roots.push(PathBuf::from(p).join("Microsoft\\Windows\\Start Menu\\Programs"));
    }
    if let Some(p) = std::env::var_os("APPDATA") {
        roots.push(PathBuf::from(p).join("Microsoft\\Windows\\Start Menu\\Programs"));
    }
    let mut apps: Vec<AppInfo> = Vec::new();
    let mut stack = roots;
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            if !p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) {
                continue;
            }
            let name = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            let lower = name.to_lowercase();
            if lower.contains("uninstall") || lower.contains("readme") || lower.contains("help") {
                continue;
            }
            if apps.iter().any(|a| a.name == name) {
                continue;
            }
            apps.push(AppInfo { name, path: crate::paths::encode(&p), is_default: false });
        }
    }
    apps.sort_by_key(|a| a.name.to_lowercase());
    apps
}

/// True when `app` names something Windows can launch: an .exe or a Start menu shortcut.
pub fn is_app(app: &str) -> bool {
    let p = crate::paths::real(app);
    p.is_file()
        && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe") || e.eq_ignore_ascii_case("lnk"))
}

/// Quotes one argument the way `CommandLineToArgvW` reads it back.
fn quote_arg(s: &OsStr) -> String {
    let s = s.to_string_lossy();
    if !s.is_empty() && !s.contains([' ', '\t', '"']) {
        return s.into_owned();
    }
    let mut out = String::from('"');
    let mut slashes = 0;
    for c in s.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', slashes * 2 + 1));
                out.push('"');
                slashes = 0;
                continue;
            }
            _ => {}
        }
        if c != '\\' {
            out.extend(std::iter::repeat_n('\\', slashes));
            slashes = 0;
            out.push(c);
        }
    }
    out.extend(std::iter::repeat_n('\\', slashes * 2));
    out.push('"');
    out
}

fn shell_execute(file: &Path, params: Option<&str>, dir: Option<&Path>) -> Result<(), String> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let f = wide(file.as_os_str());
    let verb = wide(OsStr::new("open"));
    let p = params.map(|s| wide(OsStr::new(s)));
    let d = dir.map(|d| wide(d.as_os_str()));
    // SAFETY: every pointer is a NUL-terminated UTF-16 string or null.
    let h = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            f.as_ptr(),
            p.as_ref().map_or(std::ptr::null(), |v| v.as_ptr()),
            d.as_ref().map_or(std::ptr::null(), |v| v.as_ptr()),
            SW_SHOWNORMAL,
        )
    };
    // ShellExecute returns a value above 32 on success.
    if h as isize > 32 {
        Ok(())
    } else {
        Err(format!("\"{}\" couldn't be opened (error {})", crate::fsops::label(file), h as isize))
    }
}

pub fn open_default(path: &Path) -> Result<(), String> {
    shell_execute(path, None, path.parent())
}

pub fn open_with(app: &str, paths: &[String]) -> Result<(), String> {
    let args: Vec<String> = paths.iter().map(|p| quote_arg(crate::paths::real(p).as_os_str())).collect();
    shell_execute(&crate::paths::real(app), Some(&args.join(" ")), None)
}

/// Opens Explorer with the first item selected. Explorer selects one item per window.
pub fn reveal(paths: &[String]) -> Result<(), String> {
    let Some(first) = paths.first() else { return Ok(()) };
    let p = crate::paths::real(first);
    let mut arg = std::ffi::OsString::from("/select,");
    arg.push(p.as_os_str());
    // explorer.exe exits with 1 even when it worked, so only a failed start is an error.
    Command::new("explorer.exe").arg(arg).spawn().map(|_| ()).map_err(|e| format!("couldn't open Explorer: {e}"))
}

/// The terminal `app` names: a menu name, an exe id, or a path to an .exe.
fn resolve_terminal(app: &str) -> (String, PathBuf) {
    for (id, name) in TERMINALS {
        if app == name || app.eq_ignore_ascii_case(id) {
            return (id.to_string(), find_exe(id).unwrap_or_else(|| PathBuf::from(format!("{id}.exe"))));
        }
    }
    let p = crate::paths::real(app);
    if p.is_file() {
        let id = p.file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
        return (id, p);
    }
    // "Terminal" (the macOS default name) and anything unknown: the best one installed.
    for id in ["wt", "pwsh", "powershell"] {
        if let Some(p) = find_exe(id) {
            return (id.to_string(), p);
        }
    }
    ("cmd".into(), PathBuf::from("cmd.exe"))
}

fn spawn_console(exe: &Path, args: &[std::ffi::OsString], dir: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
    Command::new(exe)
        .args(args)
        .current_dir(dir)
        .creation_flags(CREATE_NEW_CONSOLE)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("couldn't start {}: {e}", exe.display()))
}

pub fn open_terminal(dir: &Path, app: &str) -> Result<(), String> {
    crate::openwith::check_terminal(app)?;
    let (id, exe) = resolve_terminal(app);
    let args: Vec<std::ffi::OsString> = match id.as_str() {
        "wt" => vec!["-d".into(), dir.as_os_str().to_owned()],
        "alacritty" => vec!["--working-directory".into(), dir.as_os_str().to_owned()],
        "wezterm-gui" => vec!["start".into(), "--cwd".into(), dir.as_os_str().to_owned()],
        _ => Vec::new(),
    };
    spawn_console(&exe, &args, dir)
}

/// Runs `command` in a new window of `app` in `dir`, leaving the shell open.
pub fn run(dir: &Path, command: &str, app: &str) -> Result<(), String> {
    crate::openwith::check_terminal(app)?;
    let (id, exe) = resolve_terminal(app);
    let shell = find_exe("pwsh").or_else(|| find_exe("powershell")).unwrap_or_else(|| PathBuf::from("powershell.exe"));
    let ps = |cmd: &str| -> Vec<std::ffi::OsString> {
        vec!["-NoExit".into(), "-Command".into(), cmd.into()]
    };
    let args: Vec<std::ffi::OsString> = match id.as_str() {
        "wt" => {
            let mut a: Vec<std::ffi::OsString> = vec!["-d".into(), dir.as_os_str().to_owned(), shell.as_os_str().to_owned()];
            a.extend(ps(command));
            a
        }
        "pwsh" | "powershell" => ps(command),
        "cmd" => vec!["/K".into(), command.into()],
        "alacritty" => {
            let mut a: Vec<std::ffi::OsString> =
                vec!["--working-directory".into(), dir.as_os_str().to_owned(), "-e".into(), shell.as_os_str().to_owned()];
            a.extend(ps(command));
            a
        }
        "wezterm-gui" => {
            let mut a: Vec<std::ffi::OsString> =
                vec!["start".into(), "--cwd".into(), dir.as_os_str().to_owned(), "--".into(), shell.as_os_str().to_owned()];
            a.extend(ps(command));
            a
        }
        other => return Err(format!("{other} can't run a command; it opened in the folder instead")),
    };
    spawn_console(&exe, &args, dir)
}

/// Ejects a drive the way Explorer's Eject command does. The shell matches the
/// canonical verb "eject", which works in every Windows language; the menu text
/// ("Eject", "Wysuń", "Auswerfen") does not.
pub fn eject_drive(root: &Path) -> Result<(), String> {
    use windows_sys::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE};
    use windows_sys::Win32::UI::Shell::{
        ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_INVOKEIDLIST, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW,
    };
    // The shell wants the drive root, "E:\".
    let mut drive = root.as_os_str().to_owned();
    if !drive.to_string_lossy().ends_with('\\') {
        drive.push("\\");
    }
    let file = wide(&drive);
    let verb = wide(OsStr::new("eject"));
    // SAFETY: COM is set up for this thread and released below when this call set it up.
    // The struct is zeroed, then filled with NUL-terminated UTF-16 strings that outlive the call.
    unsafe {
        let com = CoInitializeEx(std::ptr::null(), (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32);
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_INVOKEIDLIST | SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        let ok = ShellExecuteExW(&mut info) != 0;
        let err = std::io::Error::last_os_error();
        if com >= 0 {
            CoUninitialize();
        }
        if ok {
            Ok(())
        } else {
            Err(format!("couldn't eject {}: {err}", drive.to_string_lossy()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_like_the_c_runtime() {
        assert_eq!(quote_arg(OsStr::new("plain")), "plain");
        assert_eq!(quote_arg(OsStr::new(r"C:\a b\")), r#""C:\a b\\""#);
        assert_eq!(quote_arg(OsStr::new(r#"say "hi""#)), r#""say \"hi\"""#);
    }
}
