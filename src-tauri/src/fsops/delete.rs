//! Trash and permanent delete.

use super::*;

#[cfg(target_os = "macos")]
pub(super) fn trash_one(path: &str) -> Result<Option<String>, String> {
    use objc2::rc::Retained;
    use objc2_foundation::{NSFileManager, NSString, NSURL};

    guard::check(&crate::paths::real(path))?;
    let url = NSURL::fileURLWithPath(&NSString::from_str(path));
    let mut resulting: Option<Retained<NSURL>> = None;
    NSFileManager::defaultManager()
        .trashItemAtURL_resultingItemURL_error(&url, Some(&mut resulting))
        .map_err(|e| {
            // NSFeatureUnsupportedError. The volume has no Trash.
            if e.code() == 3328 {
                NO_TRASH.to_string()
            } else {
                e.localizedDescription().to_string()
            }
        })?;
    Ok(resulting.and_then(|u| u.path()).map(|p| p.to_string()))
}

/// The original path stored in a Recycle Bin `$I` record (format 1 or 2).
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn recycle_origin(record: &[u8]) -> Option<String> {
    let version = u64::from_le_bytes(record.get(..8)?.try_into().ok()?);
    let utf16: Vec<u16> = match version {
        1 => record.get(24..24 + 520)?.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect(),
        2 => {
            let n = u32::from_le_bytes(record.get(24..28)?.try_into().ok()?) as usize;
            record.get(28..28 + n * 2)?.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect()
        }
        _ => return None,
    };
    let end = utf16.iter().position(|&c| c == 0).unwrap_or(utf16.len());
    Some(String::from_utf16_lossy(&utf16[..end]))
}

/// True for a `$Recycle.Bin\<SID>` folder.
#[cfg(windows)]
fn is_recycle_bin(dir: &Path) -> bool {
    dir.parent().and_then(Path::file_name).is_some_and(|n| n.eq_ignore_ascii_case("$Recycle.Bin"))
}

/// Where the Recycle Bin item `$R<id>` came from, read from its `$I<id>` record.
#[cfg(windows)]
fn recycled_from(item: &Path) -> Option<String> {
    let id = item.file_name()?.to_str()?.strip_prefix("$R")?;
    recycle_origin(&fs::read(item.with_file_name(format!("$I{id}"))).ok()?)
}

/// A Recycle Bin listing shows each item under the name it had, as Explorer does,
/// and leaves out the `$I` records. The path stays the `$R` item, so actions act on it.
#[cfg(windows)]
pub(crate) fn name_recycled(dir: &Path, entries: &mut Vec<FileEntry>) {
    if !is_recycle_bin(dir) {
        return;
    }
    entries.retain(|e| !e.name.starts_with("$I"));
    for e in entries.iter_mut() {
        let item = crate::paths::real(&e.path);
        if let Some(name) = recycled_from(&item).as_deref().and_then(|o| Path::new(o).file_name()) {
            e.name = name.to_string_lossy().into_owned();
        }
    }
}

/// Where each Recycle Bin item came from, for Put Back of items Doftar did not trash.
/// `None` for anything else, and on other systems, whose Trash Doftar records itself.
#[tauri::command(async)]
pub fn recycle_origins(paths: Vec<String>) -> Vec<Option<String>> {
    #[cfg(windows)]
    {
        paths
        .iter()
        .map(|p| {
            let item = crate::paths::real(p);
            let bin = item.parent()?;
            if !is_recycle_bin(bin) {
                return None;
            }
            recycled_from(&item).map(|o| crate::paths::encode(Path::new(&o)))
        })
        .collect()
    }
    #[cfg(not(windows))]
    {
        vec![None; paths.len()]
    }
}

/// The Recycle Bin keeps `$R<id>` (the item) beside `$I<id>` (where it came from).
/// The newest record naming `src` on its drive tells where it landed.
#[cfg(windows)]
fn find_trashed(src: &Path, canon: Option<&Path>) -> Option<String> {
    let root = src.ancestors().last()?;
    let bin = root.join("$Recycle.Bin").join(crate::compat::user_sid()?);
    let want = |o: &str| {
        let o = Path::new(o);
        o == src || canon.is_some_and(|c| c == o || c.to_string_lossy().trim_start_matches(r"\\?\") == o.to_string_lossy())
    };
    fs::read_dir(&bin)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let id = name.strip_prefix("$I")?;
            let origin = recycle_origin(&fs::read(e.path()).ok()?)?;
            if !want(&origin) {
                return None;
            }
            let at = e.metadata().ok()?.modified().ok()?;
            Some((at, bin.join(format!("$R{id}"))))
        })
        .max_by_key(|(t, _)| *t)
        .map(|(_, t)| crate::paths::encode(&t))
}

pub(super) const NO_TRASH: &str = "its volume doesn't have a Trash";

#[cfg(not(target_os = "macos"))]
pub(super) fn trash_one(path: &str) -> Result<Option<String>, String> {
    // Decode once: a bridge string may hold private-use chars for bytes that are not UTF-8,
    // and canonicalize, trash and the trashinfo lookup all need the real path.
    let src = crate::paths::real(path);
    guard::check(&src)?;
    let canon = fs::canonicalize(&src).ok();
    trash::delete(&src).map_err(|e| e.to_string())?;
    Ok(find_trashed(&src, canon.as_deref()))
}

/// `%XX` decoding for the `Path=` line of a `.trashinfo` file.
#[cfg(target_os = "linux")]
fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(h) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(h);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The freedesktop trash records each item's origin in `info/<name>.trashinfo`.
/// The newest record naming `src` (or its canonical form) tells where it landed.
#[cfg(target_os = "linux")]
fn find_trashed(src: &Path, canon: Option<&Path>) -> Option<String> {
    let uid = unsafe { libc::getuid() };
    let mut infos = Vec::new();
    if let Ok(t) = crate::trash::user_trash() {
        infos.push(t.with_file_name("info"));
    }
    for vol in crate::trash::volume_roots() {
        infos.push(vol.join(format!(".Trash-{uid}/info")));
    }
    let matches = |info: &Path| -> Option<PathBuf> {
        let text = fs::read_to_string(info).ok()?;
        let origin = text
            .lines()
            .find_map(|l| l.strip_prefix("Path=").map(unescape))?;
        let origin = crate::paths::real(&origin);
        if !(origin == src || canon.is_some_and(|c| origin == c)) {
            return None;
        }
        let stem = info.file_name()?.to_string_lossy().strip_suffix(".trashinfo")?.to_string();
        Some(info.parent()?.parent()?.join("files").join(stem))
    };
    infos
        .iter()
        .filter_map(|d| fs::read_dir(d).ok())
        .flatten()
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if !p.extension().is_some_and(|x| x == "trashinfo") {
                return None;
            }
            let t = matches(&p)?;
            let at = e.metadata().ok()?.modified().ok()?;
            Some((at, t))
        })
        .max_by_key(|(t, _)| *t)
        .map(|(_, t)| crate::paths::encode(&t))
}

#[tauri::command]
pub async fn trash_paths(paths: Vec<String>) -> Result<OpResult, String> {
    jobs::blocking(move || trash_paths_sync(&paths)).await
}

pub(super) fn trash_paths_sync(paths: &[String]) -> OpResult {
    let mut res = OpResult::default();
    for p in paths {
        match trash_one(p) {
            Ok(Some(trashed)) => res.inverse.push(Step::moved(trashed, p.clone())),
            Ok(None) => {}
            Err(e) if e == NO_TRASH => res.no_trash.push(p.clone()),
            Err(e) => res
                .errors
                .push(format!("\"{}\": {e}", label(&(crate::paths::real(p))))),
        }
    }
    res
}

pub(super) fn remove_tree(path: &Path, job: &Job) -> std::io::Result<()> {
    if job.cancelled() {
        return Err(std::io::ErrorKind::Interrupted.into());
    }
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_dir() {
        return fs::remove_file(path);
    }
    for item in fs::read_dir(path)? {
        let item = item?;
        let p = item.path();
        job.set_current(&label(&p));
        remove_tree(&p, job)?;
    }
    fs::remove_dir(path)
}

#[tauri::command]
pub async fn delete_permanently(
    paths: Vec<String>,
    ids: Option<Vec<Option<String>>>,
    job_id: u64,
    on_progress: Channel<Progress>,
) -> Result<OpResult, String> {
    jobs::blocking(move || {
        let job = jobs::begin(job_id, on_progress);
        delete_permanently_sync(&paths, ids.as_deref(), &job)
    })
    .await
}

/// A `.git` holds history that nothing else has. It may only go to the Trash.
/// A `.git` already in a Trash may be deleted.
pub(super) fn keeps_history(path: &Path) -> Result<(), String> {
    let in_trash = path.components().any(|c| {
        let s = c.as_os_str().to_str();
        matches!(s, Some(".Trash" | ".Trashes"))
            // A drive's freedesktop Trash is .Trash-<uid>. On macOS that name is an ordinary folder.
            || (cfg!(not(target_os = "macos")) && s.is_some_and(|s| s.starts_with(".Trash-")))
    });
    #[cfg(not(target_os = "macos"))]
    let in_trash = in_trash || crate::trash::user_trash().ok().is_some_and(|t| path.starts_with(t));
    if !in_trash && label(path).eq_ignore_ascii_case(".git") {
        return Err("a repository's .git can't be deleted permanently; move it to the Trash instead".into());
    }
    Ok(())
}

/// `ids` are the `item_ids` of `paths` at confirmation. Keep an item that was replaced since.
pub(super) fn delete_permanently_sync(paths: &[String], ids: Option<&[Option<String>]>, job: &JobGuard) -> OpResult {
    job.set_items_total(paths.len());
    let mut res = OpResult::default();
    for (i, p) in paths.iter().enumerate() {
        if job.cancelled() {
            res.cancelled = true;
            break;
        }
        let path = crate::paths::real(p);
        job.set_current(&label(&(path)));
        let id = ids.and_then(|ids| ids.get(i)).cloned().flatten();
        // Remove a locked item as Empty Trash does.
        match same_item(p, &id)
            .and_then(|()| guard::check(&(path)))
            .and_then(|()| keeps_history(&(path)))
            .map_err(std::io::Error::other)
            .and_then(|()| crate::trash::retry_unlocked(&(path), || remove_tree(&(path), job)))
        {
            Ok(()) => {}
            Err(_) if job.cancelled() => {
                res.cancelled = true;
                break;
            }
            Err(e) => res.errors.push(format!("\"{}\": {e}", label(&(path)))),
        }
        job.item_done();
    }
    res
}


#[cfg(test)]
mod tests {
    use super::keeps_history;

    #[test]
    fn reads_the_origin_from_a_recycle_bin_record() {
        let path = r"C:\Users\a\note.txt";
        let utf16: Vec<u16> = path.encode_utf16().chain([0]).collect();
        let mut v2 = Vec::new();
        v2.extend(2u64.to_le_bytes());
        v2.extend(1234u64.to_le_bytes());
        v2.extend(0u64.to_le_bytes());
        v2.extend((utf16.len() as u32).to_le_bytes());
        v2.extend(utf16.iter().flat_map(|c| c.to_le_bytes()));
        assert_eq!(super::recycle_origin(&v2).as_deref(), Some(path));
        let mut v1 = v2[..24].to_vec();
        v1[0] = 1;
        let mut fixed = vec![0u8; 520];
        for (i, c) in utf16.iter().enumerate() {
            fixed[i * 2..i * 2 + 2].copy_from_slice(&c.to_le_bytes());
        }
        v1.extend(fixed);
        assert_eq!(super::recycle_origin(&v1).as_deref(), Some(path));
        assert_eq!(super::recycle_origin(b"short"), None);
    }
    use std::path::Path;

    #[test]
    fn git_may_go_only_from_a_trash() {
        assert!(keeps_history(Path::new("/Users/a/repo/.git")).is_err());
        assert!(keeps_history(Path::new("/Users/a/.Trash/repo/.git")).is_ok());
        assert!(keeps_history(Path::new("/Volumes/X/.Trashes/501/repo/.git")).is_ok());
        // .Trash-<uid> is a Trash only on Linux.
        let drive_trash = keeps_history(Path::new("/Volumes/X/.Trash-1000/files/repo/.git"));
        assert_eq!(drive_trash.is_ok(), cfg!(not(target_os = "macos")));
    }
}
