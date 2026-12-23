//! App icons in the macOS shape and file previews, loaded off the UI thread for the Apps panel and the Finder.

use crate::{dock, gfx::{Gfx, Pixmap}, shellapp};
use std::{
    collections::HashMap,
    rc::Rc,
    sync::{atomic::{AtomicU64, Ordering}, mpsc},
    time::{Duration, Instant},
};

/// Goes up when a picture, a folder or a search arrives, so a view that paints only on a change knows.
pub static CHANGES: AtomicU64 = AtomicU64::new(0);
/// Pictures kept before the oldest view of them is dropped.
const KEEP: usize = 600;
/// Pictures arriving close together repaint once.
const BATCH: Duration = Duration::from_millis(80);

pub fn changed() { CHANGES.fetch_add(1, Ordering::Relaxed); crate::sidebar_right::data::repaint(); }

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Want {
    /// An app by its AUMID.
    App(String),
    /// The icon of a program or a shortcut.
    Icon(String),
    /// What a file holds.
    Thumb(String),
}

enum Got { None, Thumb(Pixmap), Icon(Pixmap, Option<Pixmap>) }

fn load(w: &Want, px: u32) -> Got {
    let icon = |get: &dyn Fn(u32) -> Option<Pixmap>| {
        let (full, small) = dock::art_px(px);
        let Some(img) = get(full) else { return Got::None };
        let inner = if dock::fills_square(&img) { None } else { get(small) };
        Got::Icon(img, inner)
    };
    match w {
        Want::App(id) => icon(&|px| shellapp::aumid_icon(id, px)),
        Want::Icon(p) => icon(&|px| shellapp::file_icon(p, px)),
        Want::Thumb(p) => shellapp::thumbnail(p, px).map_or(Got::None, Got::Thumb),
    }
}

/// The drawn icon that stands for a Windows app, as in the Dock.
fn built_in(w: &Want) -> Option<&'static str> {
    let Want::App(id) = w else { return None };
    let id = id.to_lowercase();
    [("microsoft.windows.explorer", "explorer"), ("microsoft.windowscalculator", "calc"), ("windows.immersivecontrolpanel", "systemsettings"), ("microsoft.windowsnotepad", "notepad")]
        .into_iter().find(|(key, _)| id.starts_with(key)).map(|(_, name)| name)
}

pub struct Pics { map: HashMap<(Want, u32), Option<Option<Rc<Pixmap>>>>, ask: mpsc::Sender<(Want, u32)>, got: mpsc::Receiver<(Want, u32, Got)> }

impl Default for Pics {
    fn default() -> Pics {
        let (ask, asked) = mpsc::channel::<(Want, u32)>();
        let (send, got) = mpsc::channel();
        std::thread::spawn(move || {
            let mut told = Instant::now();
            while let Ok(first) = asked.recv() {
                let mut next = Some(first);
                while let Some((w, px)) = next {
                    let g = load(&w, px);
                    if send.send((w, px, g)).is_err() { return; } // the view is gone
                    if told.elapsed() > BATCH { told = Instant::now(); changed(); }
                    next = asked.try_recv().ok();
                }
                changed();
            }
        });
        Pics { map: HashMap::new(), ask, got }
    }
}

impl Pics {
    /// Takes what has arrived. Call once per paint.
    pub fn drain(&mut self, g: &Gfx) {
        for (w, px, got) in self.got.try_iter() {
            let img = match got {
                Got::None => built_in(&w).and_then(|n| dock::app_tile(g, Some(n), None, None, px)),
                Got::Thumb(p) => Some(p),
                Got::Icon(full, inner) => dock::app_tile(g, built_in(&w), Some(&full), inner.as_ref(), px),
            };
            self.map.insert((w, px), Some(img.map(Rc::new)));
        }
    }

    /// The picture at `px`. None: not there yet. Some(None): there is none.
    pub fn get(&mut self, w: Want, px: u32) -> Option<Option<Rc<Pixmap>>> {
        let k = (w, px);
        if let Some(v) = self.map.get(&k) { return v.clone(); }
        if self.map.len() >= KEEP { self.map.retain(|_, v| v.is_none()); }
        let _ = self.ask.send(k.clone());
        self.map.insert(k, None);
        None
    }

    /// Forgets the pictures of a file that changed.
    pub fn forget(&mut self) { self.map.retain(|k, v| v.is_none() || !matches!(k.0, Want::Thumb(_))); }
}
