import { convertFileSrc } from "@tauri-apps/api/core";

/** WebKitGTK names Linux in the user agent; the macOS build says Macintosh. */
export const ON_LINUX =
  /\bLinux\b/.test(navigator.userAgent) && !/\bAndroid\b/.test(navigator.userAgent);

/** WebView2 names Windows NT in the user agent. */
export const ON_WINDOWS = /\bWindows NT\b/.test(navigator.userAgent);

/**
 * Linux or Windows: Ctrl shortcuts, no Quick Look, Share or AppKit. Most of the UI
 * that differs from macOS differs the same way on both, so it keys off this.
 */
export const NOT_MAC = ON_LINUX || ON_WINDOWS;

/** The system file manager, as menus name it. */
export const FILE_MANAGER = ON_WINDOWS ? "File Explorer" : ON_LINUX ? "File Manager" : "Finder";

/** Where installed apps live: the Apps page and Go → Applications. */
export const APPS_DIR = ON_WINDOWS
  ? "/C:/ProgramData/Microsoft/Windows/Start Menu/Programs"
  : ON_LINUX
    ? "/usr/share/applications"
    : "/Applications";

/**
 * Paths on an external or network drive: /Volumes on macOS, /media, /run/media and /mnt
 * on Linux, and on Windows any drive but C: plus network (UNC) paths.
 */
export const EXTERNAL_PATH = ON_WINDOWS
  ? /^(\/(?![cC]:)[A-Za-z]:(\/|$)|\/\/[^/]+\/[^/]+)/
  : /^\/(Volumes\/|(media\/[^/]+|run\/media\/[^/]+\/[^/]+|mnt)\/[^/]+)/;

/**
 * A path as the system spells it, for URLs the webview loads (asset:, media:).
 * The backend hands Windows paths over as `/C:/a/b` and `//srv/share/x`;
 * WebView2's protocol handlers want `C:\a\b` and `\\srv\share\x`.
 */
export function nativePath(path: string): string {
  if (!ON_WINDOWS) return path;
  if (/^\/[A-Za-z]:(\/|$)/.test(path)) {
    const rest = path.slice(3).replace(/\//g, "\\");
    return `${path[1].toUpperCase()}:${rest || "\\"}`;
  }
  if (path.startsWith("//")) return `\\\\${path.slice(2).replace(/\//g, "\\")}`;
  return path;
}

/** Keys that Linux names differently from the ⌘ glyph rule below. */
const LINUX_EXCEPTIONS: [string, string][] = [
  ["⌃⌘N", "Ctrl+Alt+Shift+N"],
  ["⌘+", "Ctrl+="],
];

/** A macOS key label in Linux form: ⌘ and ⌃ are Ctrl, ⌥ is Alt, ⇧ is Shift, ⌫ is Backspace. */
export function linuxKeys(mac: string): string {
  let out = mac;
  for (const [from, to] of LINUX_EXCEPTIONS) out = out.split(from).join(to);
  return out
    .replace(/([⌃⌥⇧⌘]+)(?: \+ )?/g, (_, m: string) =>
      [/[⌘⌃]/.test(m) && "Ctrl", m.includes("⌥") && "Alt", m.includes("⇧") && "Shift"].filter(Boolean).join("+") + "+"
    )
    .replace(/⌫/g, "Backspace");
}

/** A key label written the macOS way, shown in this system's form. */
export const keys = (mac: string): string => (NOT_MAC ? linuxKeys(mac) : mac);

/** An aria-keyshortcuts value written with Meta, in this system's form. */
export const ariaKeys = (mac: string): string => (NOT_MAC ? mac.replace(/\bMeta\b/g, "Control") : mac);

/** One of two texts: the macOS one, or the Linux one (also used on Windows). */
export const os = <T,>(mac: T, linux: T): T => (NOT_MAC ? linux : mac);

/**
 * A path the user typed, in the backend's form. On Windows `C:\\x`, `c:/x` and `C:`
 * become `/C:/x` and `/C:`, and `\\\\srv\\share` becomes `//srv/share`. Elsewhere unchanged.
 */
export function bridgePath(typed: string): string {
  if (!ON_WINDOWS) return typed;
  const m = /^([A-Za-z]):([\\/].*)?$/.exec(typed);
  if (m) return `/${m[1].toUpperCase()}:${(m[2] ?? "").replace(/\\/g, "/").replace(/\/+$/, "")}`;
  if (typed.startsWith("\\\\")) return `//${typed.slice(2).replace(/\\/g, "/")}`;
  return typed.replace(/\\/g, "/");
}

/** `convertFileSrc` for a path from the backend, in the form the system's webview loads. */
export const fileSrc = (path: string, protocol?: string): string => convertFileSrc(nativePath(path), protocol);
