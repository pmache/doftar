# Doftar on Windows

A port of Doftar to Windows 10 and 11 (x64). It builds an NSIS installer
(`.exe`, per-user, no admin rights) and an `.msi` through Tauri + WebView2.
This port is a preview: it compiles and is built in CI, but it has had far
less hands-on testing than the macOS app.

## Build

1. Install [Rust](https://rustup.rs) (`rust-toolchain.toml` pins the version),
   [Node.js 22](https://nodejs.org), the
   [Visual Studio C++ Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/)
   ("Desktop development with C++") and [CMake](https://cmake.org/download/)
   (the bundled HDF5 library builds with it).
2. `npm ci`
3. `npx tauri build --bundles nsis,msi`

Installers land in `src-tauri\target\release\bundle\`. For a quick run use
`npx tauri dev`.

The GitHub Actions workflow `.github/workflows/build.yml` builds the Windows
installers and the Linux `.deb`, `.rpm` and AppImage on every push.

## How it maps to Windows

- **Paths.** The webview code works with `/`-separated paths, so the backend
  hands Windows paths over as `/C:/Users/me` and network paths as
  `//server/share` (`src-tauri/src/paths.rs`). The root `/` is **This PC**,
  which lists the drives. You can type `C:\Users` or `\\server\share` into the
  address bar; it is converted for you.
- **Recycle Bin.** Move to Recycle Bin uses the shell, the sidebar Trash shows
  your `$Recycle.Bin` folder on the system drive, and Undo reads the `$I`
  records to find and put back what was deleted. Empty Trash calls the shell,
  so Explorer's Recycle Bin icon updates.
- **Tags** are stored in an NTFS alternate data stream named `user.xdg.tags`
  (the same name Linux uses for its xattr). Explorer keeps the stream when it
  copies or moves the file on NTFS. FAT and exFAT drives can't hold tags.
- **Open / Open With.** Files open with their default app through
  `ShellExecute`. Open With lists the default app and installed code editors,
  and "Other…" lists the Start menu's apps. Programs (`.exe`, `.bat`, `.ps1`,
  `.msi`, `.lnk` and similar) ask before they run.
- **Reveal in File Explorer** opens Explorer with the item selected.
- **Open in Terminal** uses Windows Terminal, PowerShell 7, Windows PowerShell
  or Command Prompt, plus Alacritty and WezTerm when installed.
- **Archives** use the `tar.exe` (bsdtar) that ships with Windows 10 1803 and
  later: it creates `.zip` files and extracts zip, tar, 7z, rar, iso and the
  rest. Entry names that climb out of the destination are refused.
- **Eject** works for USB and optical drives through the shell's Eject verb.
- **Thumbnails** for raster images are made in-process. Video and PDF
  thumbnails use `ffmpeg` and `pdftoppm` when they are on PATH.
- **Protected locations.** Doftar refuses to move, rename or delete drive
  roots, `Windows`, `Program Files`, `ProgramData`, `Users`, other users'
  profiles and your own top-level profile folders (`src-tauri/src/guard.rs`).

## Known gaps

- File identity: stable Rust has no volume serial or file index yet, so
  `src-tauri/src/compat.rs` derives a file's id from its creation time, write
  time, size and attributes. Two distinct files with all four equal would be
  treated as one (for example by the duplicate finder's hard-link check).
- Owner shows the file's owner account; Windows has no POSIX group, so Group is
  empty and permissions show only read-only or read-write.
- Window glide animations are instant.
- Open With doesn't yet read the "Open with" list Explorer keeps per file type.
- The Rust unit tests target macOS and Linux; on Windows CI only builds.
