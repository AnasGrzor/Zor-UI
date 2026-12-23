//! What the Finder lists and does on disk: folders, drives, recent files and the Trash, and copy, move, rename,
//! Trash, compress and undo. Nothing here draws.

use crate::{log, shellapp};
use std::{
    cmp::Ordering,
    collections::HashMap,
    fs, os::windows::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};
use windows::{
    core::{Interface, GUID, HSTRING, PCWSTR},
    Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetLongPathNameW, GetVolumeInformationW},
        System::Com::{CoCreateInstance, CoTaskMemFree, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ},
        UI::Shell::*,
    },
};

/// Places that are not folders. A real path can't hold a colon after more than one letter.
pub const APPS: &str = "zor:Applications";
pub const RECENTS: &str = "zor:Recents";
pub const TRASH: &str = "zor:Trash";
pub const COMPUTER: &str = "zor:Computer";
/// Opening one of these goes through the shell's app folder.
pub const APP_PREFIX: &str = r"shell:AppsFolder\";

pub fn special(p: &Path) -> bool { p.to_string_lossy().starts_with("zor:") }
pub fn is(p: &Path, place: &str) -> bool { p.as_os_str() == place }

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Item {
    pub path: PathBuf,
    /// The name as shown: a shortcut loses its extension.
    pub name: String,
    pub dir: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub created: Option<SystemTime>,
    pub hidden: bool,
    /// Where something in the Trash came from.
    pub from: Option<PathBuf>,
    /// A drive's free space.
    pub free: u64,
}

pub fn ext(p: &Path) -> String { p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default() }

fn shown_name(p: &Path) -> String {
    let full = p.file_name().unwrap_or(p.as_os_str()).to_string_lossy().into_owned();
    if matches!(ext(p).as_str(), "lnk" | "url") { p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or(full) } else { full }
}

impl Item {
    fn of(path: PathBuf, m: &fs::Metadata) -> Item {
        let a = m.file_attributes();
        Item { name: shown_name(&path), dir: a & 0x10 != 0, size: m.len(), modified: m.modified().ok(), created: m.created().ok(), hidden: a & 0x6 != 0 || path.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')), path, ..Default::default() }
    }
    pub fn read(path: &Path) -> Option<Item> { Some(Item::of(path.to_path_buf(), &fs::symlink_metadata(path).ok()?)) }
    pub fn app(&self) -> bool { self.path.to_string_lossy().starts_with(APP_PREFIX) }
    pub fn drive(&self) -> bool { self.dir && self.path.parent().is_none() }

    /// The Kind column, in macOS words where it has them.
    pub fn kind(&self) -> String {
        if self.app() { return "Application".into(); }
        if self.drive() { return "Volume".into(); }
        if self.dir { return "Folder".into(); }
        let e = ext(self.from.as_deref().unwrap_or(&self.path));
        match e.as_str() {
            "" => "Document", "lnk" => "Alias", "url" => "Web Internet Location", "exe" => "Application", "msi" => "Installer Package", "app" => "Application",
            "txt" => "Plain Text Document", "md" => "Markdown Document", "rtf" => "Rich Text Document", "pdf" => "PDF Document",
            "jpg" | "jpeg" => "JPEG Image", "png" => "PNG Image", "gif" => "GIF Image", "heic" => "HEIC Image", "webp" => "WebP Image", "svg" => "SVG Document", "bmp" => "Windows BMP Image", "tif" | "tiff" => "TIFF Image", "ico" => "Windows Icon Image",
            "mp4" => "MPEG-4 Movie", "mov" => "QuickTime Movie", "mkv" => "Matroska Video", "avi" => "AVI Movie", "webm" => "WebM Movie",
            "mp3" => "MP3 Audio", "m4a" => "Apple MPEG-4 Audio", "wav" => "Waveform Audio", "flac" => "FLAC Audio", "ogg" => "Ogg Audio",
            "zip" => "ZIP Archive", "7z" => "7-Zip Archive", "rar" => "RAR Archive", "gz" | "tgz" => "GZip Archive", "tar" => "Tar Archive", "iso" => "ISO Disk Image",
            "html" | "htm" => "HTML Text", "css" => "CSS Style Sheet", "js" => "JavaScript", "ts" => "TypeScript", "json" => "JSON Document", "rs" => "Rust Source", "py" => "Python Script", "xml" => "XML Text", "csv" => "Comma-Separated Values", "yaml" | "yml" => "YAML Document",
            "doc" | "docx" => "Microsoft Word Document", "xls" | "xlsx" => "Microsoft Excel Workbook", "ppt" | "pptx" => "Microsoft PowerPoint Presentation", "bat" | "cmd" => "Windows Batch File", "ps1" => "PowerShell Script", "dll" => "Dynamic Library", "ttf" | "otf" => "Font",
            _ => return format!("{} File", e.to_uppercase()),
        }.into()
    }
}

/// A size as macOS prints it, in powers of 1000.
pub fn size_text(n: u64) -> String {
    let v = n as f64;
    match n {
        0 => "Zero KB".into(),
        1..=999 => format!("{n} bytes"),
        1_000..=999_499 => format!("{:.0} KB", v / 1e3),
        999_500..=999_949_999 => format!("{:.1} MB", v / 1e6),
        _ if v < 999.995e9 => format!("{:.2} GB", v / 1e9),
        _ => format!("{:.2} TB", v / 1e12),
    }
}

// ------------------------------------------------------------------ listing

pub fn known(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KNOWN_FOLDER_FLAG(0), HANDLE::default()).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s.map(PathBuf::from)
    }
}

pub fn home() -> PathBuf { known(&FOLDERID_Profile).unwrap_or_else(|| PathBuf::from(std::env::var("USERPROFILE").unwrap_or_default())) }

pub fn read(dir: &Path) -> Result<Vec<Item>, String> {
    match dir.to_string_lossy().as_ref() {
        APPS => Ok(crate::macos::apps::list().into_iter().map(|a| Item { path: format!("{APP_PREFIX}{}", a.id).into(), name: a.name, ..Default::default() }).collect()),
        RECENTS => Ok(recents()),
        TRASH => Ok(trash()),
        COMPUTER => Ok(drives()),
        _ => fs::read_dir(dir).map(|all| all.flatten().filter_map(|e| Some(Item::of(e.path(), &e.metadata().ok()?))).collect()).map_err(|e| e.to_string()),
    }
}

fn drives() -> Vec<Item> {
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8).filter(|i| mask & (1 << i) != 0).filter_map(|i| {
        let root = format!("{}:\\", (b'A' + i) as char);
        let w = HSTRING::from(root.as_str());
        let kind = unsafe { GetDriveTypeW(&w) };
        let mut label = [0u16; 64];
        let (mut free, mut size) = (0u64, 0u64);
        // a card reader with no card has neither
        unsafe { GetVolumeInformationW(&w, Some(&mut label), None, None, None, None) }.ok()?;
        unsafe { let _ = GetDiskFreeSpaceExW(&w, None, Some(&mut size), Some(&mut free)); }
        let label = String::from_utf16_lossy(&label[..label.iter().position(|c| *c == 0).unwrap_or(0)]);
        let name = if label.is_empty() { match kind { 2 => "Removable Disk", 4 => "Network Disk", _ => "Local Disk" }.to_string() } else { label };
        Some(Item { path: root.clone().into(), name: format!("{name} ({}:)", (b'A' + i) as char), dir: true, size, free, ..Default::default() })
    }).collect()
}

/// Files opened lately, newest first, from the shortcuts Windows keeps for them.
fn recents() -> Vec<Item> {
    let Some(dir) = known(&FOLDERID_Recent) else { return vec![] };
    let Ok(all) = fs::read_dir(dir) else { return vec![] };
    let mut links: Vec<(SystemTime, PathBuf)> = all.flatten().filter(|e| ext(&e.path()) == "lnk").filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path()))).collect();
    links.sort_by_key(|l| std::cmp::Reverse(l.0));
    let mut out: Vec<Item> = vec![];
    for (_, l) in links.into_iter().take(120) {
        let Some(item) = target(&l).and_then(|t| Item::read(&t)) else { continue };
        if !item.dir && !out.iter().any(|o| o.path == item.path) { out.push(item); }
        if out.len() == 60 { break; }
    }
    out
}

/// What a shortcut points at.
pub fn target(link: &Path) -> Option<PathBuf> {
    unsafe {
        let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        l.cast::<IPersistFile>().ok()?.Load(&HSTRING::from(link.as_os_str()), STGM_READ).ok()?;
        let mut buf = [0u16; 1024];
        l.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
        let n = buf.iter().position(|c| *c == 0).filter(|n| *n > 0)?;
        Some(PathBuf::from(String::from_utf16_lossy(&buf[..n])))
    }
}

/// A Recycle Bin record ($I file): the size, the time it was thrown away and where it came from.
pub fn parse_record(b: &[u8]) -> Option<(u64, SystemTime, PathBuf)> {
    let num = |at: usize| Some(u64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?));
    let text = match num(0)? {
        1 => b.get(24..)?,
        2 => { let n = u32::from_le_bytes(b.get(24..28)?.try_into().ok()?) as usize; b.get(28..28usize.checked_add(n.checked_mul(2)?)?)? }
        _ => return None,
    };
    let wide: Vec<u16> = text.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).take_while(|c| *c != 0).collect();
    // FILETIME: 100 ns steps since 1601
    let secs = (num(16)? / 10_000_000).checked_sub(11_644_473_600)?;
    (!wide.is_empty()).then(|| (num(8).unwrap_or(0), SystemTime::UNIX_EPOCH + Duration::from_secs(secs), PathBuf::from(String::from_utf16_lossy(&wide))))
}

/// The record beside a thrown-away file: $RABC.txt has $IABC.txt.
fn record_of(r: &Path) -> Option<PathBuf> { Some(r.with_file_name(format!("$I{}", r.file_name()?.to_str()?.strip_prefix("$R")?))) }

fn trash() -> Vec<Item> {
    let mask = unsafe { GetLogicalDrives() };
    let mut out = vec![];
    for i in (0..26u8).filter(|i| mask & (1 << i) != 0) {
        let Ok(users) = fs::read_dir(format!("{}:\\$Recycle.Bin", (b'A' + i) as char)) else { continue };
        for e in users.flatten().filter_map(|u| fs::read_dir(u.path()).ok()).flatten().flatten() { // other people's bins refuse
            let name = e.file_name().to_string_lossy().into_owned();
            let Some(rest) = name.strip_prefix("$I") else { continue };
            let file = e.path().with_file_name(format!("$R{rest}"));
            let (Ok(b), Ok(m)) = (fs::read(e.path()), fs::symlink_metadata(&file)) else { continue };
            let Some((size, when, from)) = parse_record(&b) else { continue };
            out.push(Item { name: shown_name(&from), from: Some(from), size, modified: Some(when), hidden: false, ..Item::of(file, &m) });
        }
    }
    out
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum By { #[default] Name, Kind, Modified, Size }

pub fn compare(a: &str, b: &str) -> Ordering { unsafe { StrCmpLogicalW(&HSTRING::from(a), &HSTRING::from(b)) }.cmp(&0) }

pub fn sort(v: &mut [Item], by: By, down: bool) {
    // shortcut: the name comparison builds two wide strings a time, fine for some thousand files. Keep the keys beside the items past 50,000.
    v.sort_by(|a, b| {
        let o = match by {
            By::Name => Ordering::Equal,
            By::Kind => a.kind().cmp(&b.kind()),
            By::Modified => a.modified.cmp(&b.modified),
            By::Size => (a.dir, a.size).cmp(&(b.dir, b.size)),
        };
        let o = if by == By::Name { compare(&a.name, &b.name) } else { o };
        (if down { o.reverse() } else { o }).then_with(|| compare(&a.name, &b.name))
    });
}

/// Folder contents by path, read off the UI thread. A folder that changes on disk is read again while it is on screen.
#[derive(Default)]
pub struct Lists { map: Mutex<HashMap<PathBuf, Slot>> }

#[derive(Default, Clone)]
pub struct Listing { pub items: Arc<Vec<Item>>, pub error: Option<String>, pub ready: bool, pub version: u64 }
#[derive(Default)]
struct Slot { got: Listing, stamp: Option<SystemTime>, busy: bool, shown: bool }

/// How often a shown folder is checked for changes.
const CHECK: Duration = Duration::from_secs(1);

impl Lists {
    /// Starts the thread that keeps shown folders fresh. It ends when the window that owns `self` goes.
    pub fn start() -> Arc<Lists> {
        let me = Arc::new(Lists::default());
        let weak = Arc::downgrade(&me);
        std::thread::spawn(move || loop {
            std::thread::sleep(CHECK);
            let Some(me) = weak.upgrade() else { return };
            let shown: Vec<(PathBuf, Option<SystemTime>)> = me.map.lock().map(|m| m.iter().filter(|(p, s)| !s.busy && !special(p) && s.shown).map(|(p, s)| (p.clone(), s.stamp)).collect()).unwrap_or_default();
            for (p, was) in shown { if stamp(&p) != was { me.load(&p); } }
        });
        me
    }

    pub fn get(self: &Arc<Self>, dir: &Path) -> Listing {
        let Ok(mut m) = self.map.lock() else { return Listing::default() };
        let first = !m.contains_key(dir);
        let s = m.entry(dir.to_path_buf()).or_default();
        s.shown = true;
        let got = s.got.clone();
        drop(m);
        if first { self.load(dir); }
        got
    }

    /// Called before a repaint: what `get` is not asked for in it is off screen and no longer checked.
    pub fn repaint(&self) { if let Ok(mut m) = self.map.lock() { m.retain(|_, s| std::mem::take(&mut s.shown) || s.busy); } }

    /// Goes up when any folder has been read.
    pub fn version(&self) -> u64 { self.map.lock().map(|m| m.values().map(|s| s.got.version).sum()).unwrap_or(0) }

    pub fn load(self: &Arc<Self>, dir: &Path) {
        { let Ok(mut m) = self.map.lock() else { return }; let s = m.entry(dir.to_path_buf()).or_default(); if std::mem::replace(&mut s.busy, true) { return; } }
        let (weak, dir) = (Arc::downgrade(self), dir.to_path_buf());
        std::thread::spawn(move || {
            shellapp::com();
            let at = stamp(&dir);
            let r = read(&dir);
            if let Err(e) = &r { log::line(&format!("finder: a folder could not be read: {e}")); }
            let Some(me) = weak.upgrade() else { return };
            if let Ok(mut m) = me.map.lock() {
                let s = m.entry(dir).or_default();
                let (items, error) = match r { Ok(v) => (v, None), Err(e) => (vec![], Some(e)) };
                (s.stamp, s.busy) = (at, false);
                s.got = Listing { items: Arc::new(items), error, ready: true, version: s.got.version + 1 };
            }
            crate::sidebar_right::data::repaint();
        });
    }

    /// Reads every known listing again (after a file operation, or when the window comes forward).
    pub fn refresh(self: &Arc<Self>, all: bool) {
        let dirs: Vec<PathBuf> = self.map.lock().map(|m| m.iter().filter(|(_, s)| all || s.shown).map(|(p, _)| p.clone()).collect()).unwrap_or_default();
        for d in dirs { self.load(&d); }
    }
}

fn stamp(p: &Path) -> Option<SystemTime> { if special(p) { None } else { fs::metadata(p).ok()?.modified().ok() } }

/// Hands `found` the files under `dir` whose name holds `q`, up to 500, a folder's own files before those deeper down.
pub fn search(dir: &Path, q: &str, hidden: bool, stop: &dyn Fn() -> bool, found: &mut dyn FnMut(Item)) {
    let q = q.to_lowercase();
    let mut n = 0;
    let mut todo = std::collections::VecDeque::from([dir.to_path_buf()]);
    while let Some(d) = todo.pop_front() {
        if stop() || n >= 500 { return; }
        for i in read(&d).unwrap_or_default() {
            if i.hidden && !hidden { continue; }
            // a junction can point back at a parent
            let link = i.dir && !special(&d) && fs::symlink_metadata(&i.path).is_ok_and(|m| m.file_attributes() & 0x400 != 0);
            if i.dir && !link { todo.push_back(i.path.clone()); }
            if i.name.to_lowercase().contains(&q) { n += 1; found(i); }
        }
    }
}

/// A folder's whole size and how many files it holds.
pub fn measure(p: &Path) -> (u64, u64) {
    let (mut bytes, mut n) = (0, 0);
    let mut todo = vec![p.to_path_buf()];
    while let Some(d) = todo.pop() {
        let Ok(all) = fs::read_dir(&d) else { continue };
        for (e, m) in all.flatten().filter_map(|e| { let m = e.metadata().ok()?; Some((e, m)) }) {
            if m.file_attributes() & 0x400 != 0 { continue; }
            if m.is_dir() { todo.push(e.path()); } else { bytes += m.len(); n += 1; }
        }
    }
    (bytes, n)
}

// ------------------------------------------------------------------ changing files

/// What undoes an operation.
#[derive(Clone, Debug, PartialEq)]
pub enum Undo {
    /// Each now at `.1` goes back to `.0`.
    Move(Vec<(PathBuf, PathBuf)>),
    /// Made by a copy or New Folder: they go to the Trash.
    Made(Vec<PathBuf>),
    /// Thrown away from these places.
    Trashed(Vec<PathBuf>),
}

/// "name", or "name 2", "name 3"... the first that is free in `dir`. `ext` is kept at the end.
pub fn free_name(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let dot = if ext.is_empty() { String::new() } else { format!(".{ext}") };
    (1..).map(|n| dir.join(if n == 1 { format!("{stem}{dot}") } else { format!("{stem} {n}{dot}") })).find(|p| fs::symlink_metadata(p).is_err()).expect("some number is free")
}

pub fn new_folder(dir: &Path) -> Result<PathBuf, String> {
    let p = free_name(dir, "untitled folder", "");
    fs::create_dir(&p).map_err(|e| e.to_string())?;
    Ok(p)
}

/// Makes a shortcut beside each item, named as macOS names an alias.
pub fn alias(paths: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    paths.iter().map(|p| {
        let lnk = free_name(p.parent().ok_or("It has no folder.")?, &format!("{} alias", shown_name(p)), "lnk");
        let go = || unsafe {
            let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            l.SetPath(&HSTRING::from(p.as_os_str()))?;
            l.cast::<IPersistFile>()?.Save(&HSTRING::from(lnk.as_os_str()), true)
        };
        go().map_err(|e: windows::core::Error| e.message())?;
        Ok(lnk)
    }).collect()
}

/// Gives a file a new name in its folder. The extension of a shortcut, which is not shown, stays.
pub fn rename(p: &Path, name: &str) -> Result<PathBuf, String> {
    let name = name.trim().trim_end_matches('.');
    if name.is_empty() || name == ".." { return Err("The name is empty.".into()); }
    if name.contains(['<', '>', ':', '"', '/', '\\', '|', '?', '*']) || name.chars().any(char::is_control) { return Err(format!("The name \u{201c}{name}\u{201d} can\u{2019}t be used. Try a name without : / \\ ? * \" < > |.")); }
    let e = ext(p);
    let to = p.with_file_name(if matches!(e.as_str(), "lnk" | "url") { format!("{name}.{e}") } else { name.to_string() });
    if to == p { return Ok(to); }
    let same = to.to_string_lossy().to_lowercase() == p.to_string_lossy().to_lowercase(); // only its case changes
    if !same && fs::symlink_metadata(&to).is_ok() { return Err(format!("The name \u{201c}{name}\u{201d} is already taken. Please choose a different name.")); }
    fs::rename(p, &to).map_err(|e| e.to_string())?;
    Ok(to)
}

/// One shell file operation. Windows shows its own progress and "replace?" windows. Ok(false): the user stopped it.
fn shell_op(func: u32, from: &[PathBuf], to: &[PathBuf], flags: FILEOPERATION_FLAGS) -> Result<bool, String> {
    let list = |v: &[PathBuf]| -> Vec<u16> { v.iter().flat_map(|p| p.as_os_str().encode_wide().chain(Some(0))).chain(Some(0)).collect() };
    let (a, b) = (list(from), list(to));
    let multi = if to.len() > 1 || (func == FO_COPY && from.len() == 1) { FOF_MULTIDESTFILES } else { FILEOPERATION_FLAGS(0) };
    let mut op = SHFILEOPSTRUCTW { wFunc: func, pFrom: PCWSTR(a.as_ptr()), pTo: if to.is_empty() { PCWSTR::null() } else { PCWSTR(b.as_ptr()) }, fFlags: (flags | multi | FOF_NOCONFIRMMKDIR).0 as u16, ..Default::default() };
    match unsafe { SHFileOperationW(&mut op) } {
        0 => Ok(!op.fAnyOperationsAborted.as_bool()),
        0x4C7 | 0x75 => Ok(false),
        r => Err(format!("Windows refused ({r:#x})")),
    }
}

/// The path without short names such as `RUNNER~1`, or the path itself when Windows can't say.
fn long(p: &Path) -> PathBuf {
    let mut b = vec![0u16; 32768];
    let n = unsafe { GetLongPathNameW(&HSTRING::from(p), Some(&mut b)) } as usize;
    if n == 0 || n > b.len() { p.to_path_buf() } else { String::from_utf16_lossy(&b[..n]).into() }
}

/// Moves files to the Recycle Bin. Windows asks first about anything the bin can't hold.
pub fn throw_away(paths: &[PathBuf]) -> Result<Option<Undo>, String> {
    let from = paths.iter().map(|p| long(p)).collect(); // the bin records long paths, and Undo looks for them there
    Ok(shell_op(FO_DELETE, paths, &[], FOF_ALLOWUNDO | FOF_WANTNUKEWARNING | FOF_NOCONFIRMATION)?.then(|| Undo::Trashed(from)))
}

/// Puts files from the Trash (their `$R` paths) back where they came from.
pub fn put_back(files: &[Item]) -> Result<Vec<PathBuf>, String> {
    let mut done = vec![];
    for i in files {
        let (Some(from), Some(record)) = (&i.from, record_of(&i.path)) else { continue };
        if fs::symlink_metadata(from).is_ok() { return Err(format!("\u{201c}{}\u{201d} can\u{2019}t be put back because an item with that name is already there.", i.name)); }
        if let Some(d) = from.parent() { fs::create_dir_all(d).map_err(|e| e.to_string())?; }
        fs::rename(&i.path, from).map_err(|e| e.to_string())?;
        if let Err(e) = fs::remove_file(record) { log::line(&format!("finder: put a file back, but its Trash record stayed: {e}")); }
        done.push(from.clone());
    }
    Ok(done)
}

/// Where each file lands in `dir`. A copy beside its original becomes "name copy". None: `dir` is inside one of them.
pub fn landing(paths: &[PathBuf], dir: &Path, moving: bool) -> Option<Vec<(PathBuf, PathBuf)>> {
    if paths.iter().any(|p| dir.starts_with(p)) { return None; }
    Some(paths.iter().filter_map(|p| {
        let name = p.file_name()?;
        if p.parent() != Some(dir) { return Some((p.clone(), dir.join(name))); }
        if moving { return None; } // it is there already
        let folder = p.is_dir();
        let (stem, e) = if folder { (name.to_string_lossy().into_owned(), String::new()) } else { (p.file_stem()?.to_string_lossy().into_owned(), p.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default()) };
        Some((p.clone(), free_name(dir, &format!("{stem} copy"), &e)))
    }).collect())
}

/// Copies or moves files into `dir`.
pub fn transfer(paths: &[PathBuf], dir: &Path, moving: bool) -> Result<Option<Undo>, String> {
    let pairs = landing(paths, dir, moving).ok_or("A folder can\u{2019}t be put inside itself.")?;
    if pairs.is_empty() { return Ok(None); }
    let taken: Vec<PathBuf> = pairs.iter().filter(|p| fs::symlink_metadata(&p.1).is_ok()).map(|p| p.1.clone()).collect();
    let (from, to): (Vec<_>, Vec<_>) = pairs.iter().cloned().unzip();
    let whole = shell_op(if moving { FO_MOVE } else { FO_COPY }, &from, &to, FOF_ALLOWUNDO | FOF_MULTIDESTFILES)?;
    // what was replaced can't be undone from here, so it is left out; so is what the user skipped
    let done: Vec<_> = pairs.into_iter().filter(|p| !taken.contains(&p.1) && fs::symlink_metadata(&p.1).is_ok() && (!moving || fs::symlink_metadata(&p.0).is_err())).collect();
    if !whole { log::line(&format!("finder: {} of {} item(s) went through, the rest were stopped or skipped", done.len(), from.len())); }
    Ok((!done.is_empty()).then(|| if moving { Undo::Move(done) } else { Undo::Made(done.into_iter().map(|p| p.1).collect()) }))
}

pub fn undo(u: &Undo) -> Result<(), String> {
    match u {
        Undo::Made(v) => throw_away(v).map(|_| ()),
        Undo::Trashed(v) => {
            let mut all = trash();
            all.sort_by_key(|i| std::cmp::Reverse(i.modified)); // the same name may have been thrown away before
            let back: Vec<Item> = v.iter().filter_map(|p| all.iter().find(|i| i.from.as_ref() == Some(p)).cloned()).collect();
            if back.is_empty() { return Err("The items are no longer in the Trash.".into()); }
            put_back(&back).map(|_| ())
        }
        Undo::Move(v) => {
            if let Some((a, _)) = v.iter().find(|(a, b)| fs::symlink_metadata(a).is_ok() && a.to_string_lossy().to_lowercase() != b.to_string_lossy().to_lowercase()) { return Err(format!("An item is already at {}.", a.display())); }
            let (to, from): (Vec<_>, Vec<_>) = v.iter().cloned().unzip();
            shell_op(FO_MOVE, &from, &to, FOF_ALLOWUNDO | FOF_MULTIDESTFILES).map(|_| ())
        }
    }
}

fn tar(args: &[&std::ffi::OsStr], dir: &Path) -> Result<(), String> {
    let exe = PathBuf::from(std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into())).join(r"System32\tar.exe");
    let out = crate::bridge::common::hidden(exe).args(args).current_dir(dir).output().map_err(|e| e.to_string())?;
    if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).lines().next().unwrap_or("tar failed").to_string()) }
}

/// "name.zip" beside one item, "Archive.zip" beside several.
pub fn compress(paths: &[PathBuf]) -> Result<PathBuf, String> {
    let dir = paths.first().and_then(|p| p.parent()).ok_or("There is nothing to compress.")?;
    let stem = if let [one] = paths { shown_name(one) } else { "Archive".into() };
    let zip = free_name(dir, &stem, "zip");
    // "./" keeps a name that starts with "-" or "@" from being read as an option
    let names: Vec<std::ffi::OsString> = paths.iter().filter_map(|p| { let mut s = std::ffi::OsString::from("./"); s.push(p.file_name()?); Some(s) }).collect();
    let mut args: Vec<&std::ffi::OsStr> = vec!["-a".as_ref(), "-cf".as_ref(), zip.as_os_str()];
    args.extend(names.iter().map(|n| n.as_os_str()));
    tar(&args, dir).inspect_err(|_| { let _ = fs::remove_file(&zip); })?;
    Ok(zip)
}

/// Unpacks an archive into a new folder beside it.
pub fn extract(zip: &Path) -> Result<PathBuf, String> {
    let dir = zip.parent().ok_or("The archive has no folder.")?;
    let to = free_name(dir, &zip.file_stem().unwrap_or_default().to_string_lossy(), "");
    fs::create_dir(&to).map_err(|e| e.to_string())?;
    tar(&["-xf".as_ref(), zip.as_os_str()], &to).inspect_err(|_| { let _ = fs::remove_dir(&to); })?; // only when nothing came out
    Ok(to)
}

// ------------------------------------------------------------------ the clipboard

const CF_HDROP: u32 = 15;

fn effect_format() -> u32 { unsafe { windows::Win32::System::DataExchange::RegisterClipboardFormatW(windows::core::w!("Preferred DropEffect")) } }

/// Puts files on the clipboard the way Explorer does, so either can paste them.
pub fn copy(paths: &[PathBuf], cut: bool) -> bool {
    use windows::Win32::System::{DataExchange::*, Memory::*};
    let mut head = vec![0u8; 20]; // DROPFILES: where the list starts, then "wide characters"
    head[0] = 20;
    head[16] = 1;
    head.extend(paths.iter().flat_map(|p| p.as_os_str().encode_wide().chain(Some(0))).chain(Some(0)).flat_map(u16::to_le_bytes));
    let effect: u32 = if cut { 2 } else { 5 };
    unsafe {
        if OpenClipboard(None).is_err() { return false; }
        let _ = EmptyClipboard();
        let put = |format: u32, bytes: &[u8]| -> bool {
            let Ok(g) = GlobalAlloc(GMEM_MOVEABLE, bytes.len()) else { return false };
            let p = GlobalLock(g) as *mut u8;
            if p.is_null() { return false; }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
            let _ = GlobalUnlock(g);
            SetClipboardData(format, HANDLE(g.0)).is_ok()
        };
        let ok = put(CF_HDROP, &head) && put(effect_format(), &effect.to_le_bytes());
        let _ = CloseClipboard();
        ok
    }
}

pub fn can_paste() -> bool { crate::util::clipboard_has(CF_HDROP) }

/// The files on the clipboard, and whether they were cut.
pub fn pasted() -> Option<(Vec<PathBuf>, bool)> {
    use windows::Win32::System::{DataExchange::*, Memory::*};
    unsafe {
        OpenClipboard(None).ok()?;
        let got = GetClipboardData(CF_HDROP).ok().map(|h| {
            let drop = HDROP(h.0);
            let paths: Vec<PathBuf> = (0..DragQueryFileW(drop, u32::MAX, None)).map(|i| {
                let mut buf = vec![0u16; DragQueryFileW(drop, i, None) as usize + 1];
                let n = DragQueryFileW(drop, i, Some(&mut buf)) as usize;
                PathBuf::from(<std::ffi::OsString as std::os::windows::ffi::OsStringExt>::from_wide(&buf[..n]))
            }).collect();
            let cut = GetClipboardData(effect_format()).ok().is_some_and(|h| {
                let p = GlobalLock(windows::Win32::Foundation::HGLOBAL(h.0)) as *const u32;
                let cut = !p.is_null() && *p & 2 != 0 && *p & 1 == 0;
                let _ = GlobalUnlock(windows::Win32::Foundation::HGLOBAL(h.0));
                cut
            });
            (paths, cut)
        });
        let _ = CloseClipboard();
        got.filter(|g| !g.0.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn room(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("zorui-finder-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn an_alias_is_a_shortcut_to_its_item() {
        crate::shellapp::com();
        let dir = std::env::temp_dir().join(format!("zorui-alias-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("notes.txt");
        fs::write(&file, "x").unwrap();
        let made = alias(std::slice::from_ref(&file)).unwrap();
        assert_eq!(made, [dir.join("notes.txt alias.lnk")]);
        assert_eq!(target(&made[0]).and_then(|t| t.file_name().map(Into::into)), Some(std::ffi::OsString::from("notes.txt")));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn sizes_and_kinds_read_like_macos() {
        assert_eq!([0, 12, 4_096, 1_530_000, 2_340_000_000].map(size_text), ["Zero KB", "12 bytes", "4 KB", "1.5 MB", "2.34 GB"]);
        let k = |p: &str, dir| Item { path: p.into(), dir, ..Default::default() }.kind();
        assert_eq!([k(r"C:\a\b.PNG", false), k(r"C:\a", true), k(r"C:\", true), k(r"C:\x.zzz", false), k(r"shell:AppsFolder\X!App", false)], ["PNG Image", "Folder", "Volume", "ZZZ File", "Application"]);
    }

    #[test]
    fn names_sort_by_number_and_sizes_keep_folders_apart() {
        let i = |n: &str, size, dir| Item { name: n.into(), size, dir, path: n.into(), ..Default::default() };
        let mut v = vec![i("file 10", 5, false), i("File 2", 9, false), i("docs", 0, true)];
        sort(&mut v, By::Name, false);
        assert_eq!(v.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["docs", "File 2", "file 10"]);
        sort(&mut v, By::Size, false);
        assert_eq!(v.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["file 10", "File 2", "docs"]);
    }

    #[test]
    fn trash_records_give_the_old_place_and_bad_ones_are_skipped() {
        let mut b = 2u64.to_le_bytes().to_vec();
        b.extend(77u64.to_le_bytes());
        b.extend(((11_644_473_600u64 + 1000) * 10_000_000).to_le_bytes());
        let path: Vec<u16> = "C:\\a\\b.txt\0".encode_utf16().collect();
        b.extend((path.len() as u32).to_le_bytes());
        b.extend(path.iter().flat_map(|c| c.to_le_bytes()));
        assert_eq!(parse_record(&b), Some((77, SystemTime::UNIX_EPOCH + Duration::from_secs(1000), PathBuf::from(r"C:\a\b.txt"))));
        for n in [0, 8, 27, 30] { assert_eq!(parse_record(&b[..n]), None, "{n} bytes"); }
        b[24..28].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(parse_record(&b), None, "a length past the end");
    }

    #[test]
    fn rename_refuses_taken_and_illegal_names_and_keeps_a_shortcuts_extension() {
        let d = room("rename");
        fs::write(d.join("a.txt"), "1").unwrap();
        fs::write(d.join("b.txt"), "2").unwrap();
        fs::write(d.join("App.lnk"), "3").unwrap();
        for bad in ["b.txt", "", "  ", "x/y", r"..\up", "a:b", ".."] { assert!(rename(&d.join("a.txt"), bad).is_err(), "{bad}"); }
        assert_eq!(fs::read_to_string(d.join("b.txt")).unwrap(), "2");
        assert_eq!(rename(&d.join("a.txt"), "A.txt").unwrap(), d.join("A.txt"), "case only");
        assert_eq!(rename(&d.join("App.lnk"), "Tool").unwrap(), d.join("Tool.lnk"));
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn copies_beside_the_original_get_a_new_name_and_a_folder_cannot_go_into_itself() {
        let d = room("landing");
        fs::create_dir(d.join("dir")).unwrap();
        fs::write(d.join("a.txt"), "1").unwrap();
        fs::write(d.join("a copy.txt"), "1").unwrap();
        let a = [d.join("a.txt")];
        assert_eq!(landing(&a, &d, false).unwrap()[0].1, d.join("a copy 2.txt"));
        assert_eq!(landing(&a, &d, true), Some(vec![]), "a move to where it is does nothing");
        assert_eq!(landing(&[d.join("dir")], &d.join("dir"), true), None);
        assert_eq!(landing(&[d.join("dir")], &d.join(r"dir\deeper"), false), None);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn copy_move_and_undo_work_on_real_files() {
        let d = room("ops");
        let to = new_folder(&d).unwrap();
        assert_eq!(new_folder(&d).unwrap(), d.join("untitled folder 2"));
        fs::write(d.join("a.txt"), "1").unwrap();
        fs::write(d.join("b.txt"), "2").unwrap();
        let both = [d.join("a.txt"), d.join("b.txt")];
        assert_eq!(transfer(&both, &to, false).unwrap(), Some(Undo::Made(vec![to.join("a.txt"), to.join("b.txt")])));
        assert!(both.iter().all(|p| p.exists()));
        let one = transfer(&both[..1], &d.join("untitled folder 2"), true).unwrap().unwrap();
        assert!(!both[0].exists() && d.join(r"untitled folder 2\a.txt").exists());
        undo(&one).unwrap();
        assert!(both[0].exists());
        let copy = transfer(&both[..1], &d, false).unwrap();
        assert_eq!(copy, Some(Undo::Made(vec![d.join("a copy.txt")])), "a single copy is a file, not a folder of that name");
        assert!(d.join("a copy.txt").is_file());
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn archives_round_trip() {
        let d = room("zip");
        fs::write(d.join("-odd name.txt"), "hello").unwrap();
        let zip = compress(&[d.join("-odd name.txt")]).unwrap();
        assert_eq!(zip, d.join("-odd name.txt.zip"));
        let out = extract(&zip).unwrap();
        assert_eq!(fs::read_to_string(out.join("-odd name.txt")).unwrap(), "hello");
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn the_trash_takes_a_file_and_undo_brings_it_back() {
        let d = room("trash");
        let f = d.join("zorui trash test.txt");
        fs::write(&f, "keep me").unwrap();
        let from = long(&f); // CI's temp folder has a short name in its path
        let u = throw_away(std::slice::from_ref(&f)).unwrap().unwrap();
        assert!(!f.exists());
        assert!(trash().iter().any(|i| i.from.as_ref() == Some(&from) && i.name == "zorui trash test.txt"));
        undo(&u).unwrap();
        assert_eq!(fs::read_to_string(&f).unwrap(), "keep me");
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn search_finds_deeper_files_and_skips_hidden_ones() {
        let d = room("search");
        fs::create_dir_all(d.join(r"x\y")).unwrap();
        for p in ["Report.txt", r"x\y\report 2.txt", r"x\.report", "other.txt"] { fs::write(d.join(p), "").unwrap(); }
        let mut names: Vec<String> = vec![];
        search(&d, "REPORT", false, &|| false, &mut |i| names.push(i.name));
        assert_eq!(names, ["Report.txt", "report 2.txt"]);
        search(&d, "report", true, &|| true, &mut |i| panic!("a new search stops the old one, found {}", i.name));
        fs::remove_dir_all(d).unwrap();
    }
}
