//! What the shell knows about an app beyond its process, for the dock:
//! - the AppUserModelID (AUMID) a window belongs to, which is how the taskbar groups windows, plus an AUMID's
//!   Start-menu name and icon;
//! - its jump list: recent files (IApplicationDocumentLists) and tasks (the links in its customDestinations file);
//! - Aero Peek (DwmpActivateLivePreview, dwmapi ordinal 113, undocumented): the other windows fade out so one shows.

use crate::gfx::Pixmap;
use crate::log;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use tiny_skia::IntSize;
use windows::core::{w, Interface, GUID, HSTRING, PCSTR, PCWSTR};
use windows::Win32::Foundation::{HWND, SIZE};
use windows::core::PROPVARIANT;
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToStringAlloc};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, IPersistStream, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::Common::IObjectArray;
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow, PROPERTYKEY};
use windows::Win32::UI::Shell::{
    ApplicationDocumentLists, IApplicationDocumentLists, IShellItem, IShellItemImageFactory, IShellLinkW, SHCreateItemInKnownFolder, SHCreateMemStream,
    IEnumShellItems, SHCreateItemFromParsingName, SHGetKnownFolderItem, SHLoadIndirectString, ShellLink, ADLT_RECENT, BHID_EnumItems, SIGDN_PARENTRELATIVEPARSING, SIIGBF_THUMBNAILONLY, FOLDERID_AppsFolder, KNOWN_FOLDER_FLAG, SIGDN_FILESYSPATH, SIGDN_NORMALDISPLAY,
    SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY,
};

/// PKEY_AppUserModel_ID.
const AUMID_KEY: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3), pid: 5 };
/// PKEY_Title: a jump-list task's label.
const TITLE_KEY: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xf29f85e0_4ff9_1068_ab91_08002b27b3d9), pid: 2 };
/// Most recent files and most tasks a jump list shows.
pub const JUMP_RECENT: usize = 5;
pub const JUMP_TASKS: usize = 6;
/// Cached lookups are dropped past this many entries (window handles come and go).
const CACHE_MAX: usize = 512;

pub fn com() { unsafe { let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); } }

fn prop_string(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<String> {
    unsafe {
        let mut v: PROPVARIANT = store.GetValue(key).ok()?;
        let s = PropVariantToStringAlloc(&v).ok().and_then(|p| { let s = p.to_string().ok(); CoTaskMemFree(Some(p.0 as _)); s });
        let _ = PropVariantClear(&mut v);
        s.filter(|s| !s.is_empty())
    }
}

fn cached<K: std::hash::Hash + Eq + Clone, V: Clone>(map: &Mutex<Option<HashMap<K, V>>>, k: &K, make: impl FnOnce() -> V) -> V {
    if let Some(v) = map.lock().ok().and_then(|m| m.as_ref().and_then(|m| m.get(k).cloned())) { return v; }
    let v = make();
    if let Ok(mut m) = map.lock() {
        let m = m.get_or_insert_with(HashMap::new);
        if m.len() > CACHE_MAX { m.clear(); }
        m.insert(k.clone(), v.clone());
    }
    v
}

/// The AUMID a window set for itself (None: it uses the one Windows derives from its exe).
pub fn window_aumid(hwnd: isize) -> Option<String> {
    static C: Mutex<Option<HashMap<isize, Option<String>>>> = Mutex::new(None);
    if hwnd == 0 { return None; }
    cached(&C, &hwnd, || {
        com();
        let store: IPropertyStore = unsafe { SHGetPropertyStoreForWindow(HWND(hwnd as _)) }.ok()?;
        prop_string(&store, &AUMID_KEY)
    })
}

/// Whether a window of `process` with AUMID `aumid` is an app of its own on the taskbar, not one of its process's
/// windows: an installed web app (`_crx_`), a browser profile (`UserData`), or a Store app that
/// ApplicationFrameHost hosts (every one of those runs in that same process).
pub fn splits(process: &str, aumid: &str) -> bool {
    aumid.contains("_crx_") || aumid.contains("UserData") || (process.eq_ignore_ascii_case("ApplicationFrameHost") && aumid.contains('!'))
}

fn apps_item(aumid: &str) -> Option<IShellItem> {
    com();
    unsafe { SHCreateItemInKnownFolder(&FOLDERID_AppsFolder, KNOWN_FOLDER_FLAG(0), &HSTRING::from(aumid)) }.ok()
}

/// The Start-menu name of AUMID `aumid` ("YouTube", "Settings").
pub fn aumid_name(aumid: &str) -> Option<String> {
    static C: Mutex<Option<HashMap<String, Option<String>>>> = Mutex::new(None);
    cached(&C, &aumid.to_string(), || {
        let item = apps_item(aumid)?;
        let p = unsafe { item.GetDisplayName(SIGDN_NORMALDISPLAY) }.ok()?;
        let s = unsafe { p.to_string() }.ok();
        unsafe { CoTaskMemFree(Some(p.0 as _)) };
        if s.is_none() { log::line(&format!("dock: no Start-menu name for app {aumid}")); }
        s
    })
}

/// The Start-menu icon of AUMID `aumid` at `px` × `px`, premultiplied BGRA like the canvas's images.
pub fn aumid_icon(aumid: &str, px: u32) -> Option<Pixmap> {
    let icon = item_icon(&apps_item(aumid)?, px);
    if icon.is_none() { log::line(&format!("dock: no Start-menu icon for app {aumid}")); }
    icon
}

/// The icon Explorer shows for a file or shortcut, at `px` × `px`.
pub fn file_icon(path: &str, px: u32) -> Option<Pixmap> {
    com();
    let item: IShellItem = unsafe { SHCreateItemFromParsingName(&HSTRING::from(path), None) }.ok()?;
    item_icon(&item, px)
}

fn shell_icon(item: &IShellItem, px: u32) -> Option<Pixmap> {
    let f: IShellItemImageFactory = item.cast().ok()?;
    let bmp = unsafe { f.GetImage(SIZE { cx: px as i32, cy: px as i32 }, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK) }.ok()?;
    let raw = bitmap_raw(bmp);
    unsafe { let _ = windows::Win32::Graphics::Gdi::DeleteObject(bmp); }
    let (w, h, mut v) = raw?;
    premultiply(&mut v);
    Pixmap::from_vec(fit(&v, w as usize, h as usize, px as usize), IntSize::from_wh(px, px)?)
}

/// The empty space around an icon, in pixels. The faint outline Windows draws around a small icon (alpha up to 77)
/// counts as empty.
pub fn margin(icon: &Pixmap) -> u32 {
    let (w, h) = (icon.width(), icon.height());
    let edge = |i: u32| { let (x, y) = (i % w, i / w); x.min(y).min(w - 1 - x).min(h - 1 - y) };
    icon.pixels().iter().enumerate().filter(|(_, p)| p.alpha() > 128).map(|(i, _)| edge(i as u32)).min().unwrap_or(0)
}

/// The `margin` of an icon that Windows centred in a larger frame because it has no large picture. None: it fills its size.
pub fn framed(icon: &Pixmap) -> Option<u32> { Some(margin(icon)).filter(|&m| m > 0 && m >= icon.width() / 4) }

/// An icon at `px`. One that Windows framed is taken at its own size and enlarged.
fn item_icon(item: &IShellItem, px: u32) -> Option<Pixmap> {
    let icon = shell_icon(item, px)?;
    let Some(margin) = framed(&icon) else { return Some(icon) };
    // still framed at that size: the space belongs to the icon
    let Some(small) = shell_icon(item, px - 2 * margin).filter(|s| framed(s).is_none()) else { return Some(icon) };
    let mut out = Pixmap::new(px, px)?;
    let k = px as f32 / small.width() as f32;
    let paint = tiny_skia::PixmapPaint { quality: tiny_skia::FilterQuality::Bicubic, ..Default::default() };
    out.draw_pixmap(0, 0, small.as_ref(), &paint, tiny_skia::Transform::from_scale(k, k), None);
    Some(out)
}

/// The Start-menu name of the app behind an exe: Unreal games run as "Game-Win64-Shipping.exe".
fn app_of(exe: &str) -> String {
    let stem = std::path::Path::new(exe).file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
    stem.strip_suffix("-win64-shipping").unwrap_or(&stem).to_string()
}

/// A program's icon at `BIG` px. A program without a large picture takes the one of its Start-menu entry.
pub const BIG: u32 = 256;
pub fn big_icon(path: &str) -> Option<Pixmap> {
    com();
    let item: IShellItem = unsafe { SHCreateItemFromParsingName(&HSTRING::from(path), None) }.ok()?;
    if shell_icon(&item, BIG).is_some_and(|i| framed(&i).is_some()) {
        let app = app_of(path);
        let entry = installed().into_iter().find(|(name, _)| name.to_lowercase() == app);
        let icon = entry.and_then(|(_, id)| shell_icon(&apps_item(&id)?, BIG)).filter(|i| framed(i).is_none());
        log::line(&format!("icons: {path} has only a small icon, {}", if icon.is_some() { "using its Start-menu one" } else { "enlarging it" }));
        if icon.is_some() { return icon; }
    }
    item_icon(&item, BIG)
}

/// The picture Explorer shows for a file's contents (an image, a video, a PDF), at most `px` on its longer side.
/// None: Windows has none for this file.
pub fn thumbnail(path: &str, px: u32) -> Option<Pixmap> {
    com();
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
        let bmp = item.cast::<IShellItemImageFactory>().ok()?.GetImage(SIZE { cx: px as i32, cy: px as i32 }, SIIGBF_THUMBNAILONLY).ok()?;
        let raw = bitmap_raw(bmp);
        let _ = windows::Win32::Graphics::Gdi::DeleteObject(bmp);
        let (w, h, mut v) = raw?;
        // some handlers leave the alpha at zero in a solid picture
        if v.chunks(4).all(|p| p[3] == 0) { for p in v.chunks_mut(4) { p[3] = 255; } }
        premultiply(&mut v);
        Pixmap::from_vec(v, IntSize::from_wh(w as u32, h as u32)?)
    }
}

/// Every app in the Start menu, desktop and Store alike: its name and its AUMID.
pub fn installed() -> Vec<(String, String)> {
    com();
    let mut out = vec![];
    let r = (|| -> windows::core::Result<()> { unsafe {
        let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KNOWN_FOLDER_FLAG(0), None)?;
        let all: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
        loop {
            let (mut one, mut n) = ([None], 0);
            if all.Next(&mut one, Some(&mut n)).is_err() || n == 0 { return Ok(()); }
            let Some(item) = one[0].take() else { return Ok(()) };
            let text = |kind| item.GetDisplayName(kind).ok().and_then(|p| { let s = p.to_string().ok(); CoTaskMemFree(Some(p.0 as _)); s });
            if let (Some(name), Some(id)) = (text(SIGDN_NORMALDISPLAY), text(SIGDN_PARENTRELATIVEPARSING)) { out.push((name, id)); }
        }
    } })();
    if let Err(e) = r { log::line(&format!("apps: Windows did not list the Start menu: {}", e.message())); }
    out
}

/// A 32-bit bitmap's pixels as top-down BGRA, scaled to `px` × `px`.
/// Premultiplied pixels resized to `px` x `px`, each target pixel the average of the source area it covers.
fn fit(src: &[u8], w: usize, h: usize, px: usize) -> Vec<u8> {
    if (w, h) == (px, px) { return src.to_vec(); }
    // the source pixels under target pixel `i`, each with its covered share
    let spans = |n: usize| -> Vec<Vec<(usize, f32)>> {
        let k = n as f32 / px as f32;
        (0..px).map(|i| {
            let (a, b) = (i as f32 * k, (i + 1) as f32 * k);
            (a as usize..(b.ceil() as usize).min(n)).map(|s| (s, (b.min(s as f32 + 1.0) - a.max(s as f32)) / k)).collect()
        }).collect()
    };
    let (xs, ys) = (spans(w), spans(h));
    let mut out = Vec::with_capacity(px * px * 4);
    for row in &ys {
        for col in &xs {
            let mut sum = [0.5f32; 4];
            for &(y, v) in row { for &(x, u) in col { for (c, s) in sum.iter_mut().enumerate() { *s += src[(y * w + x) * 4 + c] as f32 * u * v; } } }
            out.extend(sum.map(|s| s as u8));
        }
    }
    out
}

/// A 32-bit bitmap's width, height and pixels as top-down BGRA.
fn bitmap_raw(bmp: windows::Win32::Graphics::Gdi::HBITMAP) -> Option<(i32, i32, Vec<u8>)> {
    use windows::Win32::Graphics::Gdi::{BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetObjectW, SelectObject, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, SRCCOPY};
    unsafe {
        let mut info = BITMAP::default();
        if GetObjectW(bmp, std::mem::size_of::<BITMAP>() as i32, Some(&mut info as *mut _ as *mut _)) == 0 || info.bmBitsPixel != 32 { return None; }
        let (w, h) = (info.bmWidth, info.bmHeight.abs());
        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
        let dc = CreateCompatibleDC(None);
        let mut bits = std::ptr::null_mut();
        let Ok(dib) = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, None, 0) else { let _ = DeleteDC(dc); return None };
        let src_dc = CreateCompatibleDC(None);
        let old_src = SelectObject(src_dc, bmp);
        let old = SelectObject(dc, dib);
        let _ = BitBlt(dc, 0, 0, w, h, src_dc, 0, 0, SRCCOPY);
        let src = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize).to_vec();
        SelectObject(src_dc, old_src);
        SelectObject(dc, old);
        let _ = DeleteObject(dib);
        let _ = DeleteDC(src_dc);
        let _ = DeleteDC(dc);
        Some((w, h, src))
    }
}

/// The shell hands icons out with straight alpha or premultiplied; a colour above its alpha means straight,
/// and then every pixel is premultiplied.
fn premultiply(v: &mut [u8]) {
    if !v.chunks(4).any(|p| p[0].max(p[1]).max(p[2]) > p[3]) { return; }
    for p in v.chunks_mut(4) {
        for c in 0..3 { p[c] = (p[c] as u16 * p[3] as u16 / 255) as u8; }
    }
}

/// One entry of an app's jump list.
#[derive(Clone, Debug, PartialEq)]
pub struct Jump {
    pub task: bool,
    pub title: String,
    /// A recent file's path, or a task's program.
    pub target: String,
    pub args: String,
}

/// The AppID Windows gives an app that sets none: its exe path, with the start replaced by the known folder's GUID.
pub fn implicit_appid(exe: &str) -> String {
    let env = |k: &str| std::env::var(k).unwrap_or_default();
    let win = env("SystemRoot");
    let folders = [
        (format!(r"{win}\System32"), "{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}"),
        (env("ProgramFiles(x86)"), "{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}"),
        (env("ProgramFiles"), "{6D809377-6AF0-444B-8957-A3773F02200E}"),
        (win, "{F38BF404-1D43-42F2-9305-67DE0B28FC23}"),
    ];
    for (dir, id) in folders {
        if !dir.is_empty() && exe.len() > dir.len() && exe[..dir.len()].eq_ignore_ascii_case(&dir) && exe.as_bytes()[dir.len()] == b'\\' {
            return format!("{id}{}", &exe[dir.len()..]);
        }
    }
    exe.to_string()
}

/// Jump lists already read, by AppID, and when: reading one takes a moment, so the dock reads it when the pointer
/// rests on the icon (`prefetch`) and the right-click menu takes it from here.
static JUMPS: Mutex<Option<HashMap<String, (std::time::Instant, Vec<Jump>)>>> = Mutex::new(None);
/// A jump list read this recently is used as is.
const JUMP_FRESH: std::time::Duration = std::time::Duration::from_secs(30);

fn fresh(appid: &str) -> Option<Vec<Jump>> {
    JUMPS.lock().ok()?.as_ref()?.get(appid).filter(|e| e.0.elapsed() < JUMP_FRESH).map(|e| e.1.clone())
}

fn store(appid: &str, v: Vec<Jump>) {
    if let Ok(mut m) = JUMPS.lock() { m.get_or_insert_with(HashMap::new).insert(appid.to_string(), (std::time::Instant::now(), v)); }
}

/// Reads the jump list on a thread of its own unless a fresh one is kept.
pub fn prefetch(appid: &str, exe: Option<&str>) {
    if fresh(appid).is_some() { return; }
    store(appid, vec![]); // marks it as being read, so one hover starts one read; replaced when it is done
    let (a, e) = (appid.to_string(), exe.map(String::from));
    std::thread::spawn(move || { let v = jump_list(&a, e.as_deref()); store(&a, v); });
}

/// The jump list for the menu: the kept one if fresh, else read now.
pub fn jump_list_now(appid: &str, exe: Option<&str>) -> Vec<Jump> {
    if let Some(v) = fresh(appid).filter(|v| !v.is_empty()) { return v; }
    let v = jump_list(appid, exe);
    store(appid, v.clone());
    v
}

/// An app's jump list: its recent files (by `appid`) and its tasks (links in a customDestinations file that start `exe`).
pub fn jump_list(appid: &str, exe: Option<&str>) -> Vec<Jump> {
    com();
    let t0 = std::time::Instant::now();
    let mut out = recent(appid);
    let n_recent = out.len();
    if let Some(exe) = exe { out.extend(tasks(exe)); }
    log::line(&format!("dock: jump list for {appid}: {n_recent} recent, {} tasks ({} ms)", out.len() - n_recent, t0.elapsed().as_millis()));
    out
}

fn recent(appid: &str) -> Vec<Jump> {
    let run = || -> windows::core::Result<Vec<Jump>> {
        let lists: IApplicationDocumentLists = unsafe { CoCreateInstance(&ApplicationDocumentLists, None, CLSCTX_INPROC_SERVER) }?;
        unsafe { lists.SetAppID(&HSTRING::from(appid)) }?;
        let arr: IObjectArray = unsafe { lists.GetList(ADLT_RECENT, JUMP_RECENT as u32) }?;
        let mut v = vec![];
        for i in 0..unsafe { arr.GetCount() }? {
            let Ok(item) = (unsafe { arr.GetAt::<IShellItem>(i) }) else { continue };
            let name = |k| unsafe { item.GetDisplayName(k).ok().and_then(|p| { let s = p.to_string().ok(); CoTaskMemFree(Some(p.0 as _)); s }) };
            if let (Some(title), Some(target)) = (name(SIGDN_NORMALDISPLAY), name(SIGDN_FILESYSPATH)) { v.push(Jump { task: false, title, target, args: String::new() }); }
        }
        Ok(v)
    };
    run().unwrap_or_else(|e| { log::line(&format!("dock: no recent files for {appid} ({})", e.message())); vec![] })
}

/// The LNK header: size 0x4C, then CLSID_ShellLink.
const LNK: [u8; 20] = [0x4C, 0, 0, 0, 0x01, 0x14, 0x02, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];

/// Where links start in a customDestinations file.
pub fn link_offsets(data: &[u8]) -> Vec<usize> {
    data.windows(LNK.len()).enumerate().filter(|(_, w)| *w == LNK).map(|(i, _)| i).collect()
}

fn tasks(exe: &str) -> Vec<Jump> {
    let dir = std::path::PathBuf::from(std::env::var("APPDATA").unwrap_or_default()).join(r"Microsoft\Windows\Recent\CustomDestinations");
    let Ok(files) = std::fs::read_dir(&dir) else { return vec![] };
    let mut out: Vec<Jump> = vec![];
    // only files that name the exe somewhere (ASCII or UTF-16) can hold its tasks; the rest are skipped unread by COM
    let base = exe.rsplit('\\').next().unwrap_or(exe).to_ascii_lowercase();
    let wide: Vec<u8> = base.bytes().flat_map(|b| [b, 0]).collect();
    for f in files.flatten() {
        let Ok(data) = std::fs::read(f.path()) else { continue };
        let lower = data.to_ascii_lowercase();
        if !has(&lower, base.as_bytes()) && !has(&lower, &wide) { continue; }
        for at in link_offsets(&data) {
            let Some(j) = load_link(&data[at..]) else { continue };
            if !j.target.eq_ignore_ascii_case(exe) || j.title.is_empty() || out.iter().any(|o| o.title == j.title) { continue; }
            out.push(j);
            if out.len() >= JUMP_TASKS { return out; }
        }
    }
    out
}

fn has(hay: &[u8], needle: &[u8]) -> bool { !needle.is_empty() && hay.windows(needle.len()).any(|w| w == needle) }

fn load_link(bytes: &[u8]) -> Option<Jump> {
    unsafe {
        let stream = SHCreateMemStream(Some(bytes))?;
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistStream>().ok()?.Load(&stream).ok()?;
        let mut buf = [0u16; 1024];
        link.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
        let target = wstr(&buf);
        let mut abuf = [0u16; 2048];
        let _ = link.GetArguments(&mut abuf);
        let mut title = link.cast::<IPropertyStore>().ok().and_then(|s| prop_string(&s, &TITLE_KEY)).unwrap_or_default();
        if title.is_empty() { let mut d = [0u16; 512]; let _ = link.GetDescription(&mut d); title = wstr(&d); }
        if title.starts_with('@') { // "@file.dll,-123" or "ms-resource:": the shell resolves it
            let mut out = [0u16; 512];
            if SHLoadIndirectString(&HSTRING::from(title.as_str()), &mut out, None).is_ok() { title = wstr(&out); }
        }
        Some(Jump { task: true, title, target, args: wstr(&abuf) })
    }
}

fn wstr(b: &[u16]) -> String { String::from_utf16_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]) }

/// Opens a jump-list entry: a task runs its program; a recent file opens with `exe` (the app it belongs to), else its default app.
pub fn run_jump(j: &Jump, exe: Option<&str>) -> bool {
    let (file, args) = match (j.task, exe) {
        (true, _) => (j.target.clone(), j.args.clone()),
        (false, Some(e)) if !e.starts_with("shell:") => (e.to_string(), format!("\"{}\"", j.target)),
        (false, _) => (j.target.clone(), String::new()),
    };
    let (f, a) = (HSTRING::from(file.as_str()), HSTRING::from(args.as_str()));
    let r = unsafe { windows::Win32::UI::Shell::ShellExecuteW(HWND::default(), w!("open"), &f, if args.is_empty() { PCWSTR::null() } else { PCWSTR(a.as_ptr()) }, PCWSTR::null(), windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL) };
    r.0 as isize > 32
}

/// Keeps `hwnd` on screen during Aero Peek (DWMWA_EXCLUDED_FROM_PEEK), as the taskbar and its thumbnails stay.
pub fn keep_in_peek(hwnd: isize) {
    use windows::Win32::{Foundation::BOOL, Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_EXCLUDED_FROM_PEEK}};
    if let Err(e) = unsafe { DwmSetWindowAttribute(HWND(hwnd as _), DWMWA_EXCLUDED_FROM_PEEK, &BOOL(1) as *const BOOL as *const _, 4) } {
        log::line(&format!("peek: window 0x{hwnd:x} can't be kept out of Aero Peek ({}); it fades with the rest", e.message()));
    }
}

type LivePreview = unsafe extern "system" fn(u32, HWND, HWND, u32, usize) -> i32;

/// Aero Peek: with `on`, every window but `hwnd` (and `keep`, the preview showing it) fades out; off brings them back.
/// Returns false when Windows has no such function or refused.
pub fn live_preview(on: bool, hwnd: isize, keep: isize) -> bool {
    static F: OnceLock<Option<LivePreview>> = OnceLock::new();
    let f = F.get_or_init(|| unsafe {
        let lib = windows::Win32::System::LibraryLoader::LoadLibraryW(w!("dwmapi.dll")).ok()?;
        let p = windows::Win32::System::LibraryLoader::GetProcAddress(lib, PCSTR(113usize as *const u8))?;
        Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, LivePreview>(p))
    });
    let Some(f) = f else { log::line("peek: Windows has no live preview function (dwmapi #113); no Aero Peek"); return false };
    let hr = unsafe { f(on as u32, HWND(hwnd as _), HWND(keep as _), 1, 0) };
    if hr < 0 { log::line(&format!("peek: Windows refused Aero Peek (0x{:08x})", hr as u32)); }
    hr >= 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_apps_profiles_and_store_apps_get_their_own_slot() {
        assert!(splits("msedge", "MSEdge._crx_abcdef"));
        assert!(splits("chrome", "Chrome.UserData.Profile 1"));
        assert!(splits("ApplicationFrameHost", "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel"));
        assert!(!splits("msedge", "MSEdge"), "a browser's own windows stay together");
        assert!(!splits("WindowsTerminal", "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App"), "a Store app in its own process keeps its process slot");
    }

    #[test]
    fn an_app_without_an_appid_gets_its_exe_path_under_a_known_folder() {
        let pf = std::env::var("ProgramFiles").unwrap_or_default();
        if pf.is_empty() { return; }
        assert_eq!(implicit_appid(&format!(r"{pf}\Vendor\app.exe")), r"{6D809377-6AF0-444B-8957-A3773F02200E}\Vendor\app.exe");
        assert_eq!(implicit_appid(r"D:\Tools\x.exe"), r"D:\Tools\x.exe");
    }

    #[test]
    fn links_are_found_by_their_header() {
        let mut d = vec![1, 2, 3];
        d.extend(LNK);
        d.extend([9; 10]);
        d.extend(LNK);
        assert_eq!(link_offsets(&d), vec![3, 3 + 20 + 10]);
    }

    #[test]
    fn straight_alpha_is_premultiplied_once() {
        let mut straight = vec![255, 255, 255, 128];
        premultiply(&mut straight);
        assert_eq!(straight, [128, 128, 128, 128]);
        let mut done = vec![100, 50, 20, 128];
        premultiply(&mut done);
        assert_eq!(done, [100, 50, 20, 128], "already premultiplied stays");
    }

    #[test]
    fn a_small_icon_in_a_faint_frame_is_found() {
        let mut img = Pixmap::new(256, 256).unwrap();
        let mut rect = |x: f32, side: f32, alpha: u8| {
            let mut p = tiny_skia::Paint::default();
            p.set_color_rgba8(255, 70, 84, alpha);
            img.fill_rect(tiny_skia::Rect::from_xywh(x, x, side, side).unwrap(), &p, Default::default(), None);
        };
        rect(0.0, 256.0, 77); // the outline Windows draws around it
        rect(106.0, 44.0, 255);
        assert_eq!(framed(&img), Some(106));
        img.fill(tiny_skia::Color::WHITE);
        assert_eq!(framed(&img), None);
    }

    #[test]
    fn an_unreal_game_goes_by_its_start_menu_name() {
        assert_eq!(app_of(r"C:\Riot Games\VALORANT\live\ShooterGame\Binaries\Win64\VALORANT-Win64-Shipping.exe"), "valorant");
        assert_eq!(app_of(r"C:\Tools\Notes.exe"), "notes");
    }
}
